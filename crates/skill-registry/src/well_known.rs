use reqwest::Url;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use skill_types::{FileInfo, PackageFile, Result, SkillError, SkillPackage};

use crate::archive;
use crate::http::{
    Endpoints, HttpClient, JSON_TIMEOUT, MAX_FILE_BYTES, MAX_JSON_BYTES, MAX_TOTAL_BYTES,
    bytes_to_hex_lower, check_limits, download_files, encode_path, normalize_root_skill_md,
    percent_encode, validate_outbound_url, validate_public_host, validate_rel_path,
    validate_single_slug,
};

const WELL_KNOWN_PATHS: &[&str] = &["/.well-known/agent-skills", "/.well-known/skills"];
const DOWNLOAD_CONCURRENCY: usize = 8;
const MAX_PAGE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Deserialize)]
struct IndexResponse {
    skills: Vec<IndexSkill>,
}

#[derive(Debug, Deserialize)]
struct IndexSkill {
    name: String,
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    digest: Option<String>,
}

impl IndexSkill {
    fn has_content(&self) -> bool {
        !self.files.is_empty() || self.url.as_deref().is_some_and(|u| !u.trim().is_empty())
    }
}

struct LocatedSkill {
    index_url: String,
    folder_url: String,
    skill: IndexSkill,
}

fn origin(host: &str, allow_insecure_hosts: bool) -> Result<String> {
    if allow_insecure_hosts {
        Ok(format!("http://{host}"))
    } else {
        validate_public_host(host)?;
        Ok(format!("https://{host}"))
    }
}

async fn find_skill(
    http: &HttpClient,
    endpoints: &Endpoints,
    host: &str,
    slug: &str,
) -> Result<LocatedSkill> {
    let base = origin(host, endpoints.allow_insecure_hosts)?;
    let missing = match find_skill_under(http, &base, slug).await {
        Err(err @ SkillError::NotFound(_)) => err,
        found_or_failed => return found_or_failed,
    };
    match listed_address(http, endpoints, host, slug).await {
        Some(address) => find_skill_under(http, &address, slug).await,
        None => Err(missing),
    }
}

/// Some sites keep an index below a path that only the skill's page on skills.sh
/// mentions, in its `npx skills add <address>` command.
async fn listed_address(
    http: &HttpClient,
    endpoints: &Endpoints,
    host: &str,
    slug: &str,
) -> Option<String> {
    let page_url = format!(
        "{}/site/{}/{}",
        endpoints.skills_sh.trim_end_matches('/'),
        percent_encode(host),
        percent_encode(slug)
    );
    let page = http.get_bytes(&page_url, MAX_PAGE_BYTES).await.ok()?;
    let page = String::from_utf8_lossy(&page);
    let (_, command) = page.split_once("npx skills add ")?;
    let address = command
        .split(|c: char| c.is_whitespace() || matches!(c, '<' | '"' | '\\' | '&'))
        .next()?;
    let url = Url::parse(address).ok()?;
    let same_site = address
        .split_once("://")
        .is_some_and(|(_, rest)| rest.split('/').next() == Some(host));
    if !same_site || url.path() == "/" {
        return None;
    }
    if !endpoints.allow_insecure_hosts {
        validate_outbound_url(&url).ok()?;
    }
    Some(address.trim_end_matches('/').to_owned())
}

async fn find_skill_under(http: &HttpClient, base: &str, slug: &str) -> Result<LocatedSkill> {
    let mut saw_empty = false;
    let mut last_other_err: Option<SkillError> = None;

    for prefix in WELL_KNOWN_PATHS {
        let folder_url = format!("{base}{prefix}");
        let index_url = format!("{folder_url}/index.json");
        let bytes = match http
            .get_bytes_well_known_with_timeout(&index_url, MAX_JSON_BYTES, JSON_TIMEOUT)
            .await
        {
            Ok(bytes) => bytes,
            Err(
                err @ (SkillError::Offline(_) | SkillError::RateLimited(_) | SkillError::Unsafe(_)),
            ) => {
                return Err(err);
            }
            Err(SkillError::NotFound(_)) => continue,
            Err(err) => {
                last_other_err = Some(err);
                continue;
            }
        };

        let Ok(index) = serde_json::from_slice::<IndexResponse>(&bytes) else {
            continue;
        };
        if let Some(skill) = index.skills.into_iter().find(|s| s.name == slug) {
            if skill.has_content() {
                return Ok(LocatedSkill {
                    index_url,
                    folder_url,
                    skill,
                });
            }
            saw_empty = true;
        }
    }

    if let Some(err) = last_other_err {
        return Err(err);
    }
    if saw_empty {
        return Err(SkillError::NotFound(
            "This skill does not list any files.".into(),
        ));
    }
    Err(SkillError::NotFound(
        "This site does not publish that skill.".into(),
    ))
}

fn resolve_skill_url(index_url: &str, raw_url: &str, allow_insecure_hosts: bool) -> Result<String> {
    let base = Url::parse(index_url)
        .map_err(|_| SkillError::Unsafe("The skill index address is not valid.".into()))?;
    let resolved = base
        .join(raw_url)
        .map_err(|_| SkillError::Unsafe("The skill address is not valid.".into()))?;
    if !allow_insecure_hosts {
        validate_outbound_url(&resolved)?;
    }
    Ok(resolved.to_string())
}

fn verify_digest(bytes: &[u8], expected: &str) -> Result<()> {
    let Some(hex_expected) = expected.strip_prefix("sha256:") else {
        return Err(SkillError::Unsafe(
            "The skill uses an unsupported digest format.".into(),
        ));
    };
    if hex_expected.len() != 64 || !hex_expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(SkillError::Unsafe("The skill digest is not valid.".into()));
    }
    let actual_hex = bytes_to_hex_lower(&Sha256::digest(bytes));
    if !actual_hex.eq_ignore_ascii_case(hex_expected) {
        return Err(SkillError::Unsafe(
            "The downloaded skill did not match its expected digest.".into(),
        ));
    }
    Ok(())
}

pub(crate) async fn describe(
    http: &HttpClient,
    endpoints: &Endpoints,
    host: &str,
    slug: &str,
) -> Result<Option<String>> {
    validate_single_slug(slug)?;
    let located = find_skill(http, endpoints, host, slug).await?;
    let skill = located.skill;
    if let Some(desc) = skill.description.filter(|d| !d.trim().is_empty()) {
        return Ok(Some(desc.trim().to_owned()));
    }
    if skill.kind.as_deref() == Some("skill-md")
        && let Some(raw_url) = skill.url.as_deref()
    {
        let url = resolve_skill_url(&located.index_url, raw_url, endpoints.allow_insecure_hosts)?;
        let bytes = http.retry_get_bytes(&url, MAX_FILE_BYTES, true).await?;
        let text = String::from_utf8(bytes)
            .map_err(|_| SkillError::Other("SKILL.md is not valid UTF-8.".into()))?;
        return Ok(skill_types::split_frontmatter(&text).0.description);
    }
    if let Some(file) = skill
        .files
        .iter()
        .find(|f| f.eq_ignore_ascii_case("SKILL.md"))
    {
        validate_rel_path(file)?;
        let url = format!(
            "{}/{}/{}",
            located.folder_url,
            percent_encode(slug),
            encode_path(file)
        );
        let bytes = http.retry_get_bytes(&url, MAX_FILE_BYTES, true).await?;
        let text = String::from_utf8(bytes)
            .map_err(|_| SkillError::Other("SKILL.md is not valid UTF-8.".into()))?;
        return Ok(skill_types::split_frontmatter(&text).0.description);
    }
    Ok(None)
}

pub(crate) enum WellKnownDetail {
    Listed {
        md: Option<String>,
        files: Vec<FileInfo>,
        complete: bool,
    },
    Downloaded(SkillPackage),
}

fn find_root_skill_md(files: &[String]) -> Option<&str> {
    files
        .iter()
        .find(|f| f.as_str() == "SKILL.md")
        .or_else(|| {
            files
                .iter()
                .find(|f| !f.contains('/') && f.eq_ignore_ascii_case("SKILL.md"))
        })
        .map(String::as_str)
}

async fn fetch_from_url(
    http: &HttpClient,
    endpoints: &Endpoints,
    index_url: &str,
    skill: &IndexSkill,
    raw_url: &str,
) -> Result<SkillPackage> {
    let url = resolve_skill_url(index_url, raw_url, endpoints.allow_insecure_hosts)?;
    match skill.kind.as_deref() {
        Some("skill-md") => {
            let bytes = http.retry_get_bytes(&url, MAX_FILE_BYTES, true).await?;
            if let Some(expected) = skill.digest.as_deref() {
                verify_digest(&bytes, expected)?;
            }
            Ok(SkillPackage {
                files: vec![PackageFile {
                    path: "SKILL.md".into(),
                    bytes,
                    executable: false,
                }],
                complete: true,
            })
        }
        Some("archive") => {
            let bytes = http.retry_get_bytes(&url, MAX_TOTAL_BYTES, true).await?;
            if let Some(expected) = skill.digest.as_deref() {
                verify_digest(&bytes, expected)?;
            }
            archive::extract_archive(&bytes, |_| false)
        }
        _ => Err(SkillError::Other(
            "This skill uses an unsupported entry format.".into(),
        )),
    }
}

pub(crate) async fn detail(
    http: &HttpClient,
    endpoints: &Endpoints,
    host: &str,
    slug: &str,
) -> Result<WellKnownDetail> {
    validate_single_slug(slug)?;
    let located = find_skill(http, endpoints, host, slug).await?;
    let skill = located.skill;

    if let Some(raw_url) = skill.url.as_deref().filter(|u| !u.trim().is_empty()) {
        let pkg = fetch_from_url(http, endpoints, &located.index_url, &skill, raw_url).await?;
        return Ok(WellKnownDetail::Downloaded(pkg));
    }

    if skill.files.is_empty() {
        return Err(SkillError::NotFound(
            "This skill does not list any files.".into(),
        ));
    }

    for path in &skill.files {
        validate_rel_path(path)?;
    }
    check_limits(skill.files.len(), std::iter::empty())?;

    let md = match find_root_skill_md(&skill.files) {
        Some(file) => {
            let url = format!(
                "{}/{}/{}",
                located.folder_url,
                percent_encode(slug),
                encode_path(file)
            );
            let bytes = http.retry_get_bytes(&url, MAX_FILE_BYTES, true).await?;
            Some(
                String::from_utf8(bytes)
                    .map_err(|_| SkillError::Other("SKILL.md is not valid UTF-8.".into()))?,
            )
        }
        None => None,
    };

    let mut files: Vec<FileInfo> = skill
        .files
        .into_iter()
        .map(|path| FileInfo {
            path,
            size: None,
            executable: false,
        })
        .collect();
    normalize_root_skill_md(&mut files, |f| f.path.as_str(), |f, p| f.path = p);

    Ok(WellKnownDetail::Listed {
        md,
        files,
        complete: true,
    })
}

pub(crate) async fn fetch(
    http: &HttpClient,
    endpoints: &Endpoints,
    host: &str,
    slug: &str,
) -> Result<SkillPackage> {
    validate_single_slug(slug)?;
    let located = find_skill(http, endpoints, host, slug).await?;
    let skill = located.skill;

    if let Some(raw_url) = skill.url.as_deref().filter(|u| !u.trim().is_empty()) {
        return fetch_from_url(http, endpoints, &located.index_url, &skill, raw_url).await;
    }

    if skill.files.is_empty() {
        return Err(SkillError::NotFound(
            "This skill does not list any files.".into(),
        ));
    }

    for path in &skill.files {
        validate_rel_path(path)?;
    }
    check_limits(skill.files.len(), std::iter::empty())?;

    let encoded_slug = percent_encode(slug);
    let requests: Vec<(usize, String, String, bool)> = skill
        .files
        .into_iter()
        .enumerate()
        .map(|(idx, path)| {
            let url = format!(
                "{}/{encoded_slug}/{}",
                located.folder_url,
                encode_path(&path)
            );
            (idx, path, url, false)
        })
        .collect();

    let mut files = download_files(
        http,
        requests,
        true,
        DOWNLOAD_CONCURRENCY,
        MAX_FILE_BYTES,
        MAX_TOTAL_BYTES,
    )
    .await?;
    normalize_root_skill_md(&mut files, |f| f.path.as_str(), |f, p| f.path = p);
    Ok(SkillPackage {
        files,
        complete: true,
    })
}
