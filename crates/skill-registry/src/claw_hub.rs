use std::time::Duration;

use serde::Deserialize;
use skill_types::{
    Audit, Registry, Result, Risk, SkillError, SkillPackage, SkillRef, SkillSummary,
};

use crate::archive;
use crate::http::{
    HttpClient, MAX_JSON_BYTES, MAX_TOTAL_BYTES, percent_encode, split_owner_repo,
    validate_single_slug,
};
use crate::skills_sh;

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(default)]
    results: Vec<SearchHit>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchHit {
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    owner_handle: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    canonical_url: Option<String>,
    #[serde(default)]
    downloads: Option<u64>,
    #[serde(default)]
    official: Option<bool>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    trust: Option<Trust>,
    #[serde(default)]
    native: Option<NativeHit>,
    /// Set when ClawHub only lists a skill that lives on skills.sh.
    #[serde(default)]
    source_identity: Option<SourceIdentity>,
}

#[derive(Deserialize)]
struct SourceIdentity {
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    repo: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Trust {
    #[serde(default)]
    claw_hub_verdict: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeHit {
    #[serde(default)]
    owner_handle: Option<String>,
    #[serde(default)]
    skill: Option<NativeSkill>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeSkill {
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    is_suspicious: Option<bool>,
    #[serde(default)]
    is_malware_blocked: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
struct DetailResponse {
    skill: DetailSkill,
    #[serde(default)]
    moderation: Option<Moderation>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DetailSkill {
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    is_suspicious: Option<bool>,
    #[serde(default)]
    is_malware_blocked: Option<bool>,
    #[serde(default)]
    stats: Option<DetailStats>,
}

#[derive(Debug, Clone, Deserialize)]
struct DetailStats {
    #[serde(default)]
    downloads: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Moderation {
    #[serde(default)]
    is_suspicious: Option<bool>,
    #[serde(default)]
    is_malware_blocked: Option<bool>,
    #[serde(default)]
    verdict: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ClawHubMeta {
    pub display_name: Option<String>,
    pub summary: Option<String>,
    pub skill_md: Option<String>,
    pub downloads: Option<u64>,
    pub flagged: bool,
}

fn is_flagged_verdict(verdict: Option<&str>) -> bool {
    verdict.is_some_and(|v| {
        v.eq_ignore_ascii_case("suspicious") || v.eq_ignore_ascii_case("malicious")
    })
}

pub(crate) fn skill_url(owner: &str, slug: &str) -> String {
    if owner.is_empty() {
        format!("https://clawhub.ai/skills/{}", percent_encode(slug))
    } else {
        format!(
            "https://clawhub.ai/{}/skills/{}",
            percent_encode(owner),
            percent_encode(slug)
        )
    }
}

pub(crate) async fn search(
    http: &HttpClient,
    base: &str,
    query: &str,
) -> Result<Vec<SkillSummary>> {
    let url = format!(
        "{}/api/v1/search?q={}&limit=50",
        base.trim_end_matches('/'),
        percent_encode(query)
    );
    let data: SearchResponse = http.get_json(&url, MAX_JSON_BYTES).await?;
    let mut out = Vec::with_capacity(data.results.len());
    for hit in data.results {
        let native_skill = hit.native.as_ref().and_then(|n| n.skill.as_ref());
        let slug = hit
            .slug
            .or_else(|| native_skill.and_then(|s| s.slug.clone()))
            .filter(|s| validate_single_slug(s).is_ok());
        let Some(slug) = slug else {
            continue;
        };
        let owner = hit
            .owner_handle
            .or_else(|| hit.native.as_ref().and_then(|n| n.owner_handle.clone()))
            .or_else(|| {
                hit.canonical_url.as_deref().and_then(|c| {
                    let trimmed = c.strip_prefix('/')?;
                    let (owner, rest) = trimmed.split_once('/')?;
                    rest.starts_with("skills/").then(|| owner.to_owned())
                })
            })
            .unwrap_or_default();
        if !owner.is_empty() && validate_single_slug(&owner).is_err() {
            continue;
        }
        let name = hit
            .display_name
            .or_else(|| native_skill.and_then(|s| s.display_name.clone()))
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| slug.clone());
        let description = hit
            .summary
            .or_else(|| native_skill.and_then(|s| s.summary.clone()))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let flagged = native_skill.is_some_and(|s| {
            s.is_suspicious.unwrap_or(false) || s.is_malware_blocked.unwrap_or(false)
        }) || hit
            .trust
            .as_ref()
            .is_some_and(|t| is_flagged_verdict(t.claw_hub_verdict.as_deref()));
        // ClawHub cannot serve these, and skills.sh has their ratings.
        if hit
            .canonical_url
            .as_deref()
            .is_some_and(|url| url.starts_with("/skills-sh/"))
        {
            let Some(SourceIdentity {
                owner: Some(owner),
                repo: Some(repo),
            }) = hit.source_identity
            else {
                continue;
            };
            let source = format!("{owner}/{repo}");
            if split_owner_repo(&source).is_none() {
                continue;
            }
            out.push(SkillSummary {
                url: skills_sh::skill_url(&source, &slug),
                skill: SkillRef {
                    registry: Registry::SkillsSh,
                    source,
                    slug,
                },
                name,
                description,
                installs: hit.downloads,
                official: hit.official.unwrap_or(false),
                flagged,
            });
            continue;
        }
        let url = hit
            .canonical_url
            .filter(|u| u.starts_with('/'))
            .map(|u| format!("https://clawhub.ai{u}"))
            .unwrap_or_else(|| skill_url(&owner, &slug));

        out.push(SkillSummary {
            skill: SkillRef {
                registry: Registry::ClawHub,
                source: owner,
                slug,
            },
            name,
            description,
            installs: hit.downloads,
            official: hit.official.unwrap_or(false),
            flagged,
            url,
        });
    }
    Ok(out)
}

pub(crate) async fn detail(
    http: &HttpClient,
    base: &str,
    owner: &str,
    slug: &str,
) -> Result<ClawHubMeta> {
    validate_single_slug(slug)?;
    let url = if owner.is_empty() {
        format!(
            "{}/api/v1/skills/{}",
            base.trim_end_matches('/'),
            percent_encode(slug)
        )
    } else {
        validate_single_slug(owner)?;
        format!(
            "{}/api/v1/skills/{}?owner={}",
            base.trim_end_matches('/'),
            percent_encode(slug),
            percent_encode(owner)
        )
    };
    let data: DetailResponse = http.get_json(&url, MAX_JSON_BYTES).await?;
    let flagged = data.skill.is_suspicious.unwrap_or(false)
        || data.skill.is_malware_blocked.unwrap_or(false)
        || data.moderation.as_ref().is_some_and(|m| {
            m.is_suspicious.unwrap_or(false)
                || m.is_malware_blocked.unwrap_or(false)
                || is_flagged_verdict(m.verdict.as_deref())
        });
    Ok(ClawHubMeta {
        display_name: data.skill.display_name.filter(|s| !s.trim().is_empty()),
        summary: data
            .skill
            .summary
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
        skill_md: data.skill.description,
        downloads: data.skill.stats.and_then(|s| s.downloads),
        flagged,
    })
}

pub(crate) fn audits_from_meta(meta: &ClawHubMeta) -> Vec<Audit> {
    if meta.flagged {
        vec![Audit {
            provider: "ClawHub".into(),
            risk: Risk::Critical,
        }]
    } else {
        Vec::new()
    }
}

pub(crate) async fn audits(
    http: &HttpClient,
    base: &str,
    owner: &str,
    slug: &str,
) -> Result<Vec<Audit>> {
    match tokio::time::timeout(Duration::from_secs(5), detail(http, base, owner, slug)).await {
        Ok(res) => res.map(|meta| audits_from_meta(&meta)),
        Err(_) => Err(SkillError::Offline("The audit check timed out.".into())),
    }
}

pub(crate) async fn fetch(
    http: &HttpClient,
    base: &str,
    owner: &str,
    slug: &str,
) -> Result<SkillPackage> {
    validate_single_slug(slug)?;
    let url = if owner.is_empty() {
        format!(
            "{}/api/v1/download?slug={}",
            base.trim_end_matches('/'),
            percent_encode(slug)
        )
    } else {
        validate_single_slug(owner)?;
        format!(
            "{}/api/v1/download?slug={}&owner={}",
            base.trim_end_matches('/'),
            percent_encode(slug),
            percent_encode(owner)
        )
    };
    let bytes = http.get_bytes(&url, MAX_TOTAL_BYTES).await?;
    extract_zip(&bytes)
}

pub(crate) fn extract_zip(zip_bytes: &[u8]) -> Result<SkillPackage> {
    archive::extract_zip(zip_bytes, is_clawhub_metadata)
}

fn is_clawhub_metadata(path: &str) -> bool {
    matches!(path, "_meta.json" | "skill-card.md")
}
