use std::collections::HashMap;
use std::time::Duration;

use serde::Deserialize;
use skill_types::{Audit, Registry, Result, Risk, SkillError, SkillRef, SkillSummary};

use crate::Endpoints;
use crate::http::{
    HttpClient, MAX_AUDIT_BYTES, MAX_JSON_BYTES, MAX_TOTAL_BYTES, encode_path, git_blob_sha1,
    normalize_root_skill_md, percent_decode, percent_encode, split_owner_repo,
    validate_github_owner, validate_github_repo, validate_public_host, validate_single_slug,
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

/// The git hashes of the files that skills.sh has of a skill. Its ratings are about those files.
pub(crate) struct SkillCopy(HashMap<String, String>);

impl SkillCopy {
    pub(crate) fn of(download: &DownloadResponse) -> Self {
        let mut files: Vec<_> = download
            .files
            .iter()
            .map(|file| (file.path.clone(), git_blob_sha1(file.contents.as_bytes())))
            .collect();
        normalize_root_skill_md(&mut files, |file| &file.0, |file, path| file.0 = path);
        Self(files.into_iter().collect())
    }

    /// Whether these are the files that were rated, given as paths with their git hashes.
    /// skills.sh leaves out pictures and the like, so those may be new.
    pub(crate) fn matches<'a>(&self, files: impl Iterator<Item = (&'a str, &'a str)>) -> bool {
        let mut same = 0;
        for (path, hash) in files {
            match self.0.get(path) {
                Some(known) if known == hash => same += 1,
                None if is_media(path) => {}
                _ => return false,
            }
        }
        same > 0 && same == self.0.len()
    }

    pub(crate) fn skill_md(&self) -> Option<&str> {
        self.0.get("SKILL.md").map(String::as_str)
    }
}

fn is_media(path: &str) -> bool {
    const MEDIA: [&str; 20] = [
        "avif", "bmp", "eot", "gif", "ico", "jpeg", "jpg", "mov", "mp3", "mp4", "ogg", "otf",
        "png", "svg", "ttf", "wav", "webm", "webp", "woff", "woff2",
    ];
    path.rsplit_once('.')
        .is_some_and(|(_, end)| MEDIA.contains(&end.to_ascii_lowercase().as_str()))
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

/// What skills.sh says about one skill.
pub(crate) struct Rated {
    pub owner: String,
    pub repo: String,
    pub name: String,
    pub audits: Vec<Audit>,
}

/// The ratings for every one of `names` that has any.
///
/// The audit service sometimes answers that it has nothing about a skill while skills.sh shows its
/// ratings, even critical ones. So a name without an answer only counts as unrated when its page
/// on skills.sh says so, too.
pub(crate) async fn ratings(
    http: &HttpClient,
    endpoints: &Endpoints,
    owner: &str,
    repo: &str,
    names: &[String],
) -> Result<Vec<Rated>> {
    let mut known = audits_from_service(http, &endpoints.audit, owner, repo, names).await?;
    let mut all = Vec::new();
    for name in names {
        if let Some(audits) = known.remove(name).filter(|audits| !audits.is_empty()) {
            all.push(Rated {
                owner: owner.to_owned(),
                repo: repo.to_owned(),
                name: name.clone(),
                audits,
            });
            continue;
        }
        let Some(mut page) = ratings_page(http, &endpoints.skills_sh, owner, repo, name).await?
        else {
            continue;
        };
        // The service is strict about capitals and the page is not, so ask again in its words.
        if (page.owner.as_str(), page.repo.as_str(), &page.name) != (owner, repo, name) {
            let names = [page.name.clone()];
            let again =
                audits_from_service(http, &endpoints.audit, &page.owner, &page.repo, &names);
            page.audits.extend(again.await?.into_values().flatten());
        }
        all.push(page);
    }
    Ok(all)
}

/// What a skill's page on skills.sh says. `None` when skills.sh does not list it. Anything that
/// does not look as expected is an error, because "could not read it" is not "nobody rated it".
async fn ratings_page(
    http: &HttpClient,
    skills_sh_base: &str,
    owner: &str,
    repo: &str,
    name: &str,
) -> Result<Option<Rated>> {
    let unreadable = || SkillError::Other("Could not read the safety ratings.".into());
    let base = skills_sh_base.trim_end_matches('/');
    let path = format!("/{owner}/{repo}/{}", percent_encode(name));
    // skills.sh calls a name with letters like 公 a mistake: it has no pages for those.
    let Some(page) = http
        .get_page(&format!("{base}{path}"), MAX_JSON_BYTES)
        .await?
    else {
        return Ok(None);
    };
    let page = String::from_utf8_lossy(&page);

    // This is above everything that a skill's author can write on the page.
    let address = between(&page, "rel=\"canonical\" href=\"", "\"").ok_or_else(unreadable)?;
    let is_this_skill = address
        .split_once("://")
        .and_then(|(_, rest)| rest.find('/').map(|at| &rest[at..]))
        .is_some_and(|there| is_same_path(there, &path));
    if !is_this_skill {
        return Err(unreadable());
    }

    // The cards come last. A heading in the skill's own text ends with another tag.
    let Some((_, cards)) = page.rsplit_once("Security Audits</div>") else {
        let title = between(&page, "<h1", "</h1>").unwrap_or_default();
        return if title.contains("available in this repository") {
            Ok(None)
        } else {
            Err(unreadable())
        };
    };
    let (cards, _) = cards.split_once("</main>").ok_or_else(unreadable)?;

    let mut audits = Vec::new();
    let mut own_path = None;
    for card in cards.split("href=\"").skip(1) {
        let (link, card) = card.split_once('"').ok_or_else(unreadable)?;
        let (skill, provider) = link.split_once("/security/").ok_or_else(unreadable)?;
        if !is_same_path(skill, &path) {
            return Err(unreadable());
        }
        let badge = card
            .split_once("</a>")
            .and_then(|(card, _)| last_text(card));
        let risk = match badge {
            Some("Pass") => Risk::Low,
            Some("Warn" | "Fail") => {
                let details = http
                    .get_bytes(&format!("{base}{link}"), MAX_JSON_BYTES)
                    .await?;
                match risk_on_page(&String::from_utf8_lossy(&details)) {
                    // Both words cover more than one level, and not every provider tells which.
                    Risk::Unknown => Risk::Critical,
                    exact => exact,
                }
            }
            _ => return Err(unreadable()),
        };
        audits.push(Audit {
            provider: provider_name(provider).to_owned(),
            risk,
        });
        own_path = Some(skill);
    }
    let (owner, repo) = own_path
        .and_then(|path| path.strip_prefix('/')?.rsplit_once('/'))
        .and_then(|(source, _)| split_owner_repo(source))
        .ok_or_else(unreadable)?;
    let own_name = own_path.and_then(|path| path.rsplit('/').next());
    // Only the capitals can differ, and only plain names have any that matter.
    let name = own_name
        .filter(|own| own.eq_ignore_ascii_case(name))
        .unwrap_or(name);
    Ok(Some(Rated {
        owner: owner.to_owned(),
        repo: repo.to_owned(),
        name: name.to_owned(),
        audits,
    }))
}

/// The page writes some characters in another way than we do: `(` for `%28` and `&amp;` for `&`.
fn is_same_path(on_page: &str, ours: &str) -> bool {
    let mut on_page = on_page.to_owned();
    for (entity, text) in [
        ("&#x27;", "'"),
        ("&#39;", "'"),
        ("&quot;", "\""),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&amp;", "&"),
    ] {
        on_page = on_page.replace(entity, text);
    }
    percent_decode(&on_page).eq_ignore_ascii_case(&percent_decode(ours))
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(start)?;
    Some(rest.split_once(end)?.0)
}

/// `<dt>Risk Level</dt><dd>CRITICAL</dd>`
fn risk_on_page(page: &str) -> Risk {
    let level =
        between(page, "Risk Level</dt>", "</dd>").and_then(|value| value.rsplit('>').next());
    parse_risk(level)
}

/// The text of the last element in `html` that has any.
fn last_text(html: &str) -> Option<&str> {
    html.rsplit('>')
        .filter_map(|part| part.split('<').next())
        .map(str::trim)
        .find(|text| !text.is_empty())
}

fn provider_name(id: &str) -> &str {
    match id {
        "ath" | "agent-trust-hub" => "Agent Trust Hub",
        "socket" => "Socket",
        "snyk" => "Snyk",
        other => other,
    }
}

/// One rating per provider, the worst one, with the well-known providers first.
pub(crate) fn worst(audits: Vec<Audit>) -> Vec<Audit> {
    let place = |provider: &str| {
        ["Agent Trust Hub", "Socket", "Snyk"]
            .iter()
            .position(|known| *known == provider)
            .unwrap_or(usize::MAX)
    };
    let mut worst: Vec<Audit> = Vec::new();
    for audit in audits {
        match worst.iter_mut().find(|a| a.provider == audit.provider) {
            Some(same) => same.risk = same.risk.max(audit.risk),
            None => worst.push(audit),
        }
    }
    worst.sort_by(|a, b| {
        place(&a.provider)
            .cmp(&place(&b.provider))
            .then_with(|| a.provider.cmp(&b.provider))
    });
    worst
}

/// What the audit service has for each of `names`.
pub(crate) async fn audits_from_service(
    http: &HttpClient,
    audit_base: &str,
    owner: &str,
    repo: &str,
    names: &[String],
) -> Result<HashMap<String, Vec<Audit>>> {
    let look_up = async {
        validate_github_owner(owner)?;
        validate_github_repo(repo)?;
        let skills: Vec<_> = names.iter().map(|name| percent_encode(name)).collect();
        let url = format!(
            "{}/audit?source={}&skills={}",
            audit_base.trim_end_matches('/'),
            percent_encode(&format!("{owner}/{repo}")),
            skills.join(",")
        );
        let found: HashMap<String, HashMap<String, AuditEntry>> =
            http.get_json(&url, MAX_AUDIT_BYTES).await?;
        let audits = found.into_iter().map(|(name, providers)| {
            let audits = providers.into_iter().map(|(id, entry)| Audit {
                provider: provider_name(&id).to_owned(),
                risk: parse_risk(entry.risk.as_deref()),
            });
            (name, worst(audits.collect()))
        });
        Ok(audits.collect())
    };
    tokio::time::timeout(Duration::from_secs(5), look_up)
        .await
        .map_err(|_| SkillError::Offline("The audit check timed out.".into()))?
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
