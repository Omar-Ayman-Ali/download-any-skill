use std::collections::HashMap;
use std::time::Duration;

use serde::Deserialize;
use skill_types::{Audit, Registry, Result, Risk, SkillError, SkillRef, SkillSummary};

use crate::Endpoints;
use crate::http::{
    HttpClient, MAX_AUDIT_BYTES, MAX_JSON_BYTES, MAX_TOTAL_BYTES, encode_path, percent_encode,
    split_owner_repo, validate_github_owner, validate_github_repo, validate_public_host,
    validate_single_slug,
};

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(default)]
    skills: Vec<SearchItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchItem {
    source: String,
    skill_id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    installs: Option<u64>,
}

#[derive(Deserialize)]
struct PopularResponse {
    #[serde(default)]
    skills: Vec<PopularItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PopularItem {
    source: String,
    skill_id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    installs: Option<u64>,
    #[serde(default)]
    is_official: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct DownloadResponse {
    #[serde(default)]
    pub files: Vec<DownloadFile>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct DownloadFile {
    pub path: String,
    pub contents: String,
}

#[derive(Deserialize)]
struct AuditEntry {
    risk: Option<String>,
}

pub(crate) fn is_valid_source(source: &str) -> bool {
    if source.contains('/') {
        split_owner_repo(source).is_some()
    } else {
        validate_public_host(source).is_ok()
    }
}

pub(crate) fn skill_url(source: &str, slug: &str) -> String {
    if let Some((owner, repo)) = split_owner_repo(source) {
        format!(
            "https://skills.sh/{}/{}/{}",
            percent_encode(owner),
            percent_encode(repo),
            percent_encode(slug)
        )
    } else {
        format!(
            "https://skills.sh/site/{}/{}",
            percent_encode(source),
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
        "{}/api/search?q={}&limit=200",
        base.trim_end_matches('/'),
        percent_encode(query)
    );
    let data: SearchResponse = http.get_json(&url, MAX_JSON_BYTES).await?;
    Ok(data
        .skills
        .into_iter()
        .filter(|item| {
            is_valid_source(&item.source) && validate_single_slug(&item.skill_id).is_ok()
        })
        .map(|item| {
            let url = skill_url(&item.source, &item.skill_id);
            let name = item
                .name
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| item.skill_id.clone());
            SkillSummary {
                skill: SkillRef {
                    registry: Registry::SkillsSh,
                    source: item.source,
                    slug: item.skill_id,
                },
                name,
                description: None,
                installs: item.installs,
                official: false,
                flagged: false,
                url,
            }
        })
        .collect())
}

pub(crate) async fn popular(http: &HttpClient, base: &str, page: u32) -> Result<Vec<SkillSummary>> {
    let url = format!("{}/api/skills/all-time/{page}", base.trim_end_matches('/'));
    let data: PopularResponse = http.get_json(&url, MAX_JSON_BYTES).await?;
    Ok(data
        .skills
        .into_iter()
        .filter(|item| {
            is_valid_source(&item.source) && validate_single_slug(&item.skill_id).is_ok()
        })
        .map(|item| {
            let url = skill_url(&item.source, &item.skill_id);
            let name = item
                .name
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| item.skill_id.clone());
            SkillSummary {
                skill: SkillRef {
                    registry: Registry::SkillsSh,
                    source: item.source,
                    slug: item.skill_id,
                },
                name,
                description: None,
                installs: item.installs,
                official: item.is_official.unwrap_or(false),
                flagged: false,
                url,
            }
        })
        .collect())
}

pub(crate) async fn download(
    http: &HttpClient,
    base: &str,
    owner: &str,
    repo: &str,
    slug: &str,
) -> Result<DownloadResponse> {
    validate_github_owner(owner)?;
    validate_github_repo(repo)?;
    validate_single_slug(slug)?;
    let url = format!(
        "{}/api/download/{}/{}/{}",
        base.trim_end_matches('/'),
        percent_encode(owner),
        percent_encode(repo),
        encode_path(slug)
    );
    http.get_json(&url, MAX_TOTAL_BYTES).await
}

pub(crate) fn find_skill_md(files: &[DownloadFile]) -> Option<&DownloadFile> {
    files.iter().find(|f| f.path == "SKILL.md").or_else(|| {
        files
            .iter()
            .find(|f| f.path.eq_ignore_ascii_case("SKILL.md"))
    })
}

/// The audit service sometimes answers that it has nothing about a skill while skills.sh shows its
/// ratings, even critical ones. So an empty answer only counts when the skill's page agrees.
pub(crate) async fn audits_for_names(
    http: &HttpClient,
    endpoints: &Endpoints,
    owner: &str,
    repo: &str,
    names: &[String],
) -> Result<Vec<Audit>> {
    let found = audits_from_service(http, &endpoints.audit, owner, repo, names).await?;
    if !found.is_empty() {
        return Ok(found);
    }
    for name in names {
        let fut = audits_from_pages(http, &endpoints.skills_sh, owner, repo, name);
        let found = tokio::time::timeout(Duration::from_secs(10), fut)
            .await
            .map_err(|_| SkillError::Offline("The audit check timed out.".into()))??;
        if !found.is_empty() {
            return Ok(found);
        }
    }
    Ok(Vec::new())
}

async fn audits_from_pages(
    http: &HttpClient,
    skills_sh_base: &str,
    owner: &str,
    repo: &str,
    name: &str,
) -> Result<Vec<Audit>> {
    let path = format!("/{owner}/{repo}/{}", encode_path(name));
    let base = skills_sh_base.trim_end_matches('/');
    let page = match http
        .get_bytes(&format!("{base}{path}"), MAX_JSON_BYTES)
        .await
    {
        Ok(page) => page,
        // skills.sh does not list this skill, so nobody rated it there.
        Err(SkillError::NotFound(_)) => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let page = String::from_utf8_lossy(&page);
    let mut audits = Vec::new();
    for (id, provider) in [
        ("agent-trust-hub", "Agent Trust Hub"),
        ("socket", "Socket"),
        ("snyk", "Snyk"),
    ] {
        // The page may spell the skill's name its own way, so take the link from there.
        let Some((before, rest)) = page.split_once(&format!("/security/{id}\"")) else {
            continue;
        };
        let start = before.rsplit('"').next().unwrap_or_default();
        if !start.starts_with('/') {
            return Err(SkillError::Other(format!(
                "Could not read the rating by {provider}."
            )));
        }
        let link = format!("{start}/security/{id}");
        let badge = rest
            .split_once("</a>")
            .and_then(|(card, _)| last_text(card));
        let risk = match badge {
            Some("Pass") => Risk::Low,
            Some(badge @ ("Warn" | "Fail")) => {
                // Both cover more than one level. Without the exact one, expect the worse.
                let details = http
                    .get_bytes(&format!("{base}{link}"), MAX_JSON_BYTES)
                    .await?;
                match risk_on_page(&String::from_utf8_lossy(&details)) {
                    Risk::Unknown if badge == "Warn" => Risk::High,
                    Risk::Unknown => Risk::Critical,
                    exact => exact,
                }
            }
            _ => {
                return Err(SkillError::Other(format!(
                    "Could not read the rating by {provider}."
                )));
            }
        };
        audits.push(Audit {
            provider: provider.into(),
            risk,
        });
    }
    Ok(audits)
}

/// `<dt>Risk Level</dt><dd>CRITICAL</dd>`
fn risk_on_page(page: &str) -> Risk {
    let level = page
        .split_once("Risk Level</dt>")
        .and_then(|(_, rest)| rest.split_once("</dd>"))
        .and_then(|(value, _)| value.rsplit('>').next());
    parse_risk(level)
}

/// The text of the last element in `html` that has any.
fn last_text(html: &str) -> Option<&str> {
    html.rsplit('>')
        .filter_map(|part| part.split('<').next())
        .map(str::trim)
        .find(|text| !text.is_empty())
}

pub(crate) async fn audits_from_service(
    http: &HttpClient,
    audit_base: &str,
    owner: &str,
    repo: &str,
    names: &[String],
) -> Result<Vec<Audit>> {
    let mut unique: Vec<&str> = Vec::new();
    for name in names {
        if !name.is_empty() && !name.contains('\0') && !unique.contains(&name.as_str()) {
            unique.push(name.as_str());
        }
    }
    if unique.is_empty() {
        return Ok(Vec::new());
    }

    let fut = async {
        validate_github_owner(owner)?;
        validate_github_repo(repo)?;
        let source = format!("{}/{}", owner, repo);
        let skills_param = unique
            .iter()
            .map(|n| percent_encode(n))
            .collect::<Vec<_>>()
            .join(",");
        let url = format!(
            "{}/audit?source={}&skills={}",
            audit_base.trim_end_matches('/'),
            percent_encode(&source),
            skills_param
        );
        let map: HashMap<String, HashMap<String, AuditEntry>> =
            http.get_json(&url, MAX_AUDIT_BYTES).await?;
        Ok::<_, SkillError>(parse_audit_map(map, &unique))
    };

    tokio::time::timeout(Duration::from_secs(5), fut)
        .await
        .map_err(|_| SkillError::Offline("The audit check timed out.".into()))?
}

fn parse_audit_map(
    map: HashMap<String, HashMap<String, AuditEntry>>,
    names: &[&str],
) -> Vec<Audit> {
    let mut merged: HashMap<String, (u8, Risk)> = HashMap::new();
    let mut matched_any = false;

    let mut merge_providers = |providers: HashMap<String, AuditEntry>| {
        for (key, entry) in providers {
            let (order, provider) = match key.as_str() {
                "ath" => (0, "Agent Trust Hub".to_owned()),
                "socket" => (1, "Socket".to_owned()),
                "snyk" => (2, "Snyk".to_owned()),
                other => (3, other.to_owned()),
            };
            let risk = parse_risk(entry.risk.as_deref());
            merged
                .entry(provider)
                .and_modify(|(_, existing)| {
                    if risk > *existing {
                        *existing = risk;
                    }
                })
                .or_insert((order, risk));
        }
    };

    let mut fallback: Option<HashMap<String, AuditEntry>> = None;
    for (skill_name, providers) in map {
        if names.contains(&skill_name.as_str()) {
            matched_any = true;
            merge_providers(providers);
        } else if fallback.is_none() {
            fallback = Some(providers);
        }
    }
    if !matched_any
        && names.len() == 1
        && let Some(providers) = fallback
    {
        merge_providers(providers);
    }

    let mut out: Vec<(u8, Audit)> = merged
        .into_iter()
        .map(|(provider, (order, risk))| (order, Audit { provider, risk }))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.provider.cmp(&b.1.provider)));
    out.into_iter().map(|(_, audit)| audit).collect()
}

pub(crate) fn parse_risk(raw: Option<&str>) -> Risk {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("safe") => Risk::Safe,
        Some("low") => Risk::Low,
        Some("medium") => Risk::Medium,
        Some("high") => Risk::High,
        Some("critical") => Risk::Critical,
        _ => Risk::Unknown,
    }
}
