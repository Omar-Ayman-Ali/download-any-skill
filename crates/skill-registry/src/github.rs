use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::stream::{self, StreamExt};
use serde::Deserialize;
use skill_types::{Registry, Result, SkillError, SkillPackage, SkillRef, SkillSummary};
use tokio::process::Command;

use crate::http::{
    Endpoints, HttpClient, MAX_FILE_BYTES, MAX_JSON_BYTES, MAX_TOTAL_BYTES, SingleFlight,
    TREE_TIMEOUT, check_limits, download_files, encode_path, is_skill_md_path,
    normalize_root_skill_md, normalize_skill_name, percent_encode, split_owner_repo,
    validate_git_ref, validate_github_folder_path, validate_github_owner, validate_github_repo,
};

use crate::skills_sh::SkillCopy;

pub(crate) const TREE_TTL: Duration = Duration::from_secs(10 * 60);
const GIT_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_SKILL_MD_SCAN: usize = 300;
const DOWNLOAD_CONCURRENCY: usize = 16;

pub(crate) struct FolderFile {
    pub rel_path: String,
    pub repo_path: String,
    pub sha: String,
    pub size: Option<u64>,
    pub executable: bool,
}

pub(crate) struct FolderSelection {
    pub files: Vec<FolderFile>,
    pub complete: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedGithubQuery {
    pub owner: String,
    pub repo: String,
    pub git_ref: Option<String>,
    pub subpath: Option<String>,
    pub is_url: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct RepoTree {
    pub sha: String,
    pub entries: Vec<TreeEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct TreeEntry {
    pub path: String,
    pub mode: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub sha: String,
    #[serde(default)]
    pub size: Option<u64>,
}

#[derive(Deserialize)]
struct ApiTreeResponse {
    sha: String,
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    tree: Vec<TreeEntry>,
}

#[derive(Clone, Default)]
pub(crate) struct TreeCache {
    entries: Arc<Mutex<HashMap<String, (Instant, RepoTree)>>>,
    flight: SingleFlight<String, Result<RepoTree>>,
}

impl TreeCache {
    pub(crate) async fn get_or_fetch(
        &self,
        http: &HttpClient,
        endpoints: &Endpoints,
        owner: &str,
        repo: &str,
        git_ref: &str,
    ) -> Result<RepoTree> {
        let key = format!("{owner}/{repo}@{git_ref}");
        if let Some(tree) = self.get_fresh(&key) {
            return Ok(tree);
        }
        let cache = self.clone();
        let http = http.clone();
        let endpoints = endpoints.clone();
        let owner = owner.to_owned();
        let repo = repo.to_owned();
        let git_ref = git_ref.to_owned();
        self.flight
            .run(key.clone(), move || async move {
                if let Some(tree) = cache.get_fresh(&key) {
                    return Ok(tree);
                }
                let tree =
                    fetch_tree_with_fallback(&http, &endpoints, &owner, &repo, &git_ref).await?;
                let mut guard = cache.entries.lock().unwrap_or_else(|e| e.into_inner());
                guard.insert(key, (Instant::now(), tree.clone()));
                Ok(tree)
            })
            .await
    }

    fn get_fresh(&self, key: &str) -> Option<RepoTree> {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let (when, tree) = guard.get(key)?;
        if when.elapsed() < TREE_TTL {
            Some(tree.clone())
        } else {
            guard.remove(key);
            None
        }
    }
}

pub(crate) fn parse_github_query(raw: &str) -> Option<ParsedGithubQuery> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    // URL form: optional scheme + optional www. + github.com/owner/repo[/tree|blob/ref/path]
    let after_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"));
    let is_url = after_scheme.is_some()
        || trimmed.starts_with("github.com/")
        || trimmed.starts_with("www.github.com/");

    if is_url {
        let without_scheme = after_scheme.unwrap_or(trimmed);
        let without_www = without_scheme
            .strip_prefix("www.")
            .unwrap_or(without_scheme);
        let rest = without_www.strip_prefix("github.com/")?;
        let rest = rest
            .split(['?', '#'])
            .next()
            .unwrap_or(rest)
            .trim_matches('/');
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() < 2 || parts.iter().any(|s| s.is_empty()) {
            return None;
        }
        let owner = parts[0];
        let repo = parts[1].strip_suffix(".git").unwrap_or(parts[1]);
        validate_github_owner(owner).ok()?;
        validate_github_repo(repo).ok()?;

        let (git_ref, subpath) = match parts.get(2).copied() {
            None => (None, None),
            Some("tree") => {
                let git_ref = match parts.get(3) {
                    Some(r) => {
                        validate_git_ref(r).ok()?;
                        Some((*r).to_owned())
                    }
                    None => None,
                };
                let subpath = if parts.len() > 4 {
                    let path = parts[4..].join("/");
                    validate_github_folder_path(&path).ok()?;
                    Some(path)
                } else {
                    None
                };
                (git_ref, subpath)
            }
            Some("blob") => {
                let git_ref = match parts.get(3) {
                    Some(r) => {
                        validate_git_ref(r).ok()?;
                        Some((*r).to_owned())
                    }
                    None => None,
                };
                let subpath = if parts.len() > 5 {
                    let path = parts[4..parts.len() - 1].join("/");
                    validate_github_folder_path(&path).ok()?;
                    Some(path)
                } else if parts.len() == 5 {
                    Some(".".into())
                } else {
                    None
                };
                (git_ref, subpath)
            }
            _ => return None,
        };

        return Some(ParsedGithubQuery {
            owner: owner.to_owned(),
            repo: repo.to_owned(),
            git_ref,
            subpath,
            is_url: true,
        });
    }

    // Bare owner/repo form.
    let (owner, repo) = split_owner_repo(trimmed)?;
    Some(ParsedGithubQuery {
        owner: owner.to_owned(),
        repo: repo.to_owned(),
        git_ref: None,
        subpath: None,
        is_url: false,
    })
}

pub(crate) fn skill_url(owner: &str, repo: &str, git_ref: Option<&str>, folder: &str) -> String {
    let encoded_owner = percent_encode(owner);
    let encoded_repo = percent_encode(repo);
    match (git_ref, folder) {
        (Some(r), ".") => format!(
            "https://github.com/{encoded_owner}/{encoded_repo}/tree/{}",
            encode_path(r)
        ),
        (Some(r), folder) => format!(
            "https://github.com/{encoded_owner}/{encoded_repo}/tree/{}/{}",
            encode_path(r),
            encode_path(folder)
        ),
        (None, ".") => format!("https://github.com/{encoded_owner}/{encoded_repo}"),
        (None, folder) => format!(
            "https://github.com/{encoded_owner}/{encoded_repo}/tree/HEAD/{}",
            encode_path(folder)
        ),
    }
}

async fn fetch_tree_with_fallback(
    http: &HttpClient,
    endpoints: &Endpoints,
    owner: &str,
    repo: &str,
    git_ref: &str,
) -> Result<RepoTree> {
    validate_github_owner(owner)?;
    validate_github_repo(repo)?;
    if git_ref != "HEAD" {
        validate_git_ref(git_ref)?;
    }
    let url = format!(
        "{}/repos/{}/{}/git/trees/{}?recursive=1",
        endpoints.github_api.trim_end_matches('/'),
        percent_encode(owner),
        percent_encode(repo),
        encode_path(git_ref)
    );

    match http
        .get_json_with_timeout::<ApiTreeResponse>(&url, MAX_JSON_BYTES, TREE_TIMEOUT)
        .await
    {
        Ok(api) if !api.truncated => Ok(RepoTree {
            sha: api.sha,
            entries: api.tree,
        }),
        Ok(_api) => {
            if endpoints.disable_git {
                return Err(SkillError::Other(
                    "This repository is too large to list without git.".into(),
                ));
            }
            git_clone_tree(endpoints, owner, repo, git_ref)
                .await
                .map_err(|_| {
                    SkillError::Other("This repository is too large to list without git.".into())
                })
        }
        Err(SkillError::RateLimited(_)) => {
            if !endpoints.disable_git
                && let Ok(tree) = git_clone_tree(endpoints, owner, repo, git_ref).await
            {
                return Ok(tree);
            }
            Err(SkillError::RateLimited(
                "GitHub is limiting requests right now. Try again in a bit.".into(),
            ))
        }
        Err(err) => Err(err),
    }
}

fn git_command(allow_insecure_hosts: bool) -> Command {
    let mut cmd = Command::new("git");
    cmd.kill_on_drop(true)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LFS_SKIP_SMUDGE", "1");
    if !allow_insecure_hosts {
        cmd.args(["-c", "protocol.file.allow=never"]);
    }
    // Without this Windows opens a terminal window for every call.
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    cmd
}

async fn git_clone_tree(
    endpoints: &Endpoints,
    owner: &str,
    repo: &str,
    git_ref: &str,
) -> Result<RepoTree> {
    validate_github_owner(owner)?;
    validate_github_repo(repo)?;
    if git_ref != "HEAD" {
        validate_git_ref(git_ref)?;
    }
    let temp = tempfile::tempdir()
        .map_err(|_| SkillError::Other("Could not prepare a temporary folder for git.".into()))?;
    let dest = temp.path().join("repo");
    let clone_url = format!(
        "{}/{}/{}.git",
        endpoints.git_clone_base.trim_end_matches('/'),
        percent_encode(owner),
        percent_encode(repo)
    );

    let mut args: Vec<String> = vec![
        "-c".into(),
        "core.hooksPath=/dev/null".into(),
        "-c".into(),
        "http.userAgent=download-any-skill/0.1".into(),
        "clone".into(),
        "--depth".into(),
        "1".into(),
        "--filter=blob:none".into(),
        "--no-checkout".into(),
    ];
    if git_ref != "HEAD" {
        args.push(format!("--branch={git_ref}"));
    }
    args.push("--".into());

    let clone = tokio::time::timeout(
        GIT_TIMEOUT,
        git_command(endpoints.allow_insecure_hosts)
            .args(&args)
            .arg(&clone_url)
            .arg(&dest)
            .output(),
    )
    .await
    .map_err(|_| SkillError::Offline("Git timed out while reading the repository.".into()))?
    .map_err(|_| SkillError::Other("Git is not available on this computer.".into()))?;

    if !clone.status.success() {
        return Err(SkillError::Other(
            "Git could not read this repository.".into(),
        ));
    }

    let rev = tokio::time::timeout(
        GIT_TIMEOUT,
        git_command(endpoints.allow_insecure_hosts)
            .args(["-C"])
            .arg(&dest)
            .args(["rev-parse", "HEAD"])
            .output(),
    )
    .await
    .map_err(|_| SkillError::Offline("Git timed out while reading the repository.".into()))?
    .map_err(|_| SkillError::Other("Git is not available on this computer.".into()))?;

    if !rev.status.success() {
        return Err(SkillError::Other(
            "Git could not determine the repository version.".into(),
        ));
    }
    let sha = String::from_utf8_lossy(&rev.stdout).trim().to_owned();

    let ls = tokio::time::timeout(
        GIT_TIMEOUT,
        git_command(endpoints.allow_insecure_hosts)
            .args(["-C"])
            .arg(&dest)
            .args(["ls-tree", "-r", "-z", "HEAD"])
            .output(),
    )
    .await
    .map_err(|_| SkillError::Offline("Git timed out while listing repository files.".into()))?
    .map_err(|_| SkillError::Other("Git is not available on this computer.".into()))?;

    if !ls.status.success() {
        return Err(SkillError::Other(
            "Git could not list the repository files.".into(),
        ));
    }

    Ok(RepoTree {
        sha,
        entries: parse_ls_tree_z(&ls.stdout),
    })
}

pub(crate) fn parse_ls_tree_z(bytes: &[u8]) -> Vec<TreeEntry> {
    let mut entries = Vec::new();
    for record in bytes.split(|&b| b == 0) {
        if record.is_empty() {
            continue;
        }
        let Ok(line) = std::str::from_utf8(record) else {
            continue;
        };
        let Some((meta, path)) = line.split_once('\t') else {
            continue;
        };
        let mut fields = meta.split_whitespace();
        let (Some(mode), Some(kind), Some(sha)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        entries.push(TreeEntry {
            path: path.to_owned(),
            mode: mode.to_owned(),
            kind: kind.to_owned(),
            sha: sha.to_owned(),
            size: None,
        });
    }
    entries
}

pub(crate) async fn list_skills_in_repo(
    http: &HttpClient,
    endpoints: &Endpoints,
    trees: &TreeCache,
    parsed: &ParsedGithubQuery,
) -> Result<Vec<SkillSummary>> {
    let git_ref = parsed.git_ref.as_deref().unwrap_or("HEAD");
    let tree = trees
        .get_or_fetch(http, endpoints, &parsed.owner, &parsed.repo, git_ref)
        .await?;

    let source = match parsed.git_ref.as_deref() {
        Some(r) => format!("{}/{}#{r}", parsed.owner, parsed.repo),
        None => format!("{}/{}", parsed.owner, parsed.repo),
    };
    let prefix = parsed
        .subpath
        .as_deref()
        .filter(|s| *s != ".")
        .map(|s| format!("{s}/"));

    let mut folders: Vec<String> = tree
        .entries
        .iter()
        .filter(|e| e.kind == "blob" && is_skill_md_path(&e.path))
        .filter(|e| !is_ignored_root_path(&e.path))
        .filter_map(|e| {
            let folder = parent_folder(&e.path);
            if let Some(sub) = parsed.subpath.as_deref() {
                if sub == "." {
                    if folder != "." {
                        return None;
                    }
                } else if folder != sub && !prefix.as_deref().is_some_and(|p| e.path.starts_with(p))
                {
                    return None;
                }
            }
            Some(folder.to_owned())
        })
        .collect();

    folders.sort();
    folders.dedup();

    Ok(folders
        .into_iter()
        .map(|folder| {
            let name = if folder == "." {
                parsed.repo.clone()
            } else {
                folder.rsplit('/').next().unwrap_or(&folder).to_owned()
            };
            let url = skill_url(
                &parsed.owner,
                &parsed.repo,
                parsed.git_ref.as_deref(),
                &folder,
            );
            SkillSummary {
                skill: SkillRef {
                    registry: Registry::Github,
                    source: source.clone(),
                    slug: folder,
                },
                name,
                description: None,
                installs: None,
                official: false,
                flagged: false,
                url,
            }
        })
        .collect())
}

/// What a renamed or moved repository is called now. `None` when the name is still right.
pub(crate) async fn current_name(
    http: &HttpClient,
    endpoints: &Endpoints,
    owner: &str,
    repo: &str,
) -> Result<Option<(String, String)>> {
    let base = endpoints.git_clone_base.trim_end_matches('/');
    let url = match http.final_url(&format!("{base}/{owner}/{repo}")).await {
        Ok(url) => url,
        // The page is gone or private. The files came from somewhere else, so the name stays.
        Err(SkillError::NotFound(_)) => return Ok(None),
        Err(err) => return Err(err),
    };
    let now = url.path().trim_matches('/').to_owned();
    let Some((new_owner, new_repo)) = split_owner_repo(&now) else {
        return Ok(None);
    };
    let same = new_owner.eq_ignore_ascii_case(owner) && new_repo.eq_ignore_ascii_case(repo);
    Ok((!same).then(|| (new_owner.to_owned(), new_repo.to_owned())))
}

pub(crate) async fn find_skill_folder(
    http: &HttpClient,
    endpoints: &Endpoints,
    tree: &RepoTree,
    owner: &str,
    repo: &str,
    slug: &str,
    copy: Option<&SkillCopy>,
) -> Result<String> {
    let skill_mds: Vec<&TreeEntry> = tree
        .entries
        .iter()
        .filter(|e| e.kind == "blob" && is_skill_md_path(&e.path) && !is_ignored_root_path(&e.path))
        .collect();

    // (a) The folder with the SKILL.md that skills.sh has. Best is one where every file is the
    // same, because only that one is rated.
    if let Some((copy, wanted_sha)) = copy.and_then(|copy| Some((copy, copy.skill_md()?))) {
        let mut matches: Vec<String> = skill_mds
            .iter()
            .filter(|e| e.sha == wanted_sha)
            .map(|e| parent_folder(&e.path).to_owned())
            .collect();
        matches.sort_by_key(|folder| {
            let exact = folder_name(folder) == slug;
            (!exact, folder.len(), folder.clone())
        });
        let is_rated = |folder: &&String| {
            select_folder_entries(tree, folder).is_ok_and(|found| {
                let files = found.files.iter();
                copy.matches(files.map(|file| (file.rel_path.as_str(), file.sha.as_str())))
            })
        };
        const MAX_COMPARED: usize = 50;
        let rated = matches.iter().take(MAX_COMPARED).find(is_rated);
        if let Some(folder) = rated.or(matches.first()) {
            return Ok(folder.clone());
        }
    }

    // (b) Folder whose basename equals slug (preferring exact case, then shortest path).
    let mut exact_matches: Vec<String> = skill_mds
        .iter()
        .map(|e| parent_folder(&e.path))
        .filter(|folder| folder_name(folder) == slug)
        .map(str::to_owned)
        .collect();
    if !exact_matches.is_empty() {
        exact_matches.sort_by_key(|f| (f.len(), f.clone()));
        return Ok(exact_matches.remove(0));
    }

    let mut ci_matches: Vec<String> = skill_mds
        .iter()
        .map(|e| parent_folder(&e.path))
        .filter(|folder| folder_name(folder).eq_ignore_ascii_case(slug))
        .map(str::to_owned)
        .collect();
    if !ci_matches.is_empty() {
        ci_matches.sort_by_key(|f| (f.len(), f.clone()));
        return Ok(ci_matches.remove(0));
    }

    // (c) Read up to 300 SKILL.md files (16 at a time) and compare normalized frontmatter name.
    let wanted_name = normalize_skill_name(slug);
    let to_scan: Vec<(String, String)> = skill_mds
        .into_iter()
        .take(MAX_SKILL_MD_SCAN)
        .map(|entry| {
            (
                raw_url(&endpoints.github_raw, owner, repo, &tree.sha, &entry.path),
                entry.path.clone(),
            )
        })
        .collect();
    let results: Vec<Option<String>> = stream::iter(to_scan.into_iter().map(|(url, path)| {
        let http = http.clone();
        let wanted_name = wanted_name.clone();
        async move {
            let bytes = http.get_bytes(&url, 2 * 1024 * 1024).await.ok()?;
            let text = String::from_utf8(bytes).ok()?;
            let (front, _) = skill_types::split_frontmatter(&text);
            let name = front.name?;
            if normalize_skill_name(&name) == wanted_name {
                Some(parent_folder(&path).to_owned())
            } else {
                None
            }
        }
    }))
    .buffer_unordered(16)
    .collect()
    .await;

    let mut found: Vec<String> = results.into_iter().flatten().collect();
    found.sort_by_key(|f| (f.len(), f.clone()));
    found
        .into_iter()
        .next()
        .ok_or_else(|| SkillError::NotFound("Could not find that skill in the repository.".into()))
}

pub(crate) fn select_folder_entries(tree: &RepoTree, folder: &str) -> Result<FolderSelection> {
    validate_github_folder_path(folder)?;
    let prefix = (folder != ".").then(|| format!("{folder}/"));

    let mut files: Vec<FolderFile> = Vec::new();
    let mut complete = true;

    for entry in &tree.entries {
        let rel = if let Some(ref p) = prefix {
            let Some(stripped) = entry.path.strip_prefix(p.as_str()) else {
                continue;
            };
            stripped
        } else {
            if is_ignored_root_path(&entry.path) {
                continue;
            }
            entry.path.as_str()
        };

        if rel.is_empty() {
            continue;
        }
        if entry.mode == "120000" || entry.mode == "160000" {
            complete = false;
            continue;
        }
        if entry.kind != "blob" {
            continue;
        }
        files.push(FolderFile {
            rel_path: rel.to_owned(),
            repo_path: entry.path.clone(),
            sha: entry.sha.clone(),
            size: entry.size,
            executable: entry.mode == "100755",
        });
    }

    if files.is_empty() {
        return Err(SkillError::NotFound(
            "Could not find that skill folder in the repository.".into(),
        ));
    }

    normalize_root_skill_md(&mut files, |f| f.rel_path.as_str(), |f, p| f.rel_path = p);
    check_limits(files.len(), files.iter().filter_map(|f| f.size))?;

    Ok(FolderSelection { files, complete })
}

pub(crate) async fn download_folder(
    http: &HttpClient,
    endpoints: &Endpoints,
    tree: &RepoTree,
    owner: &str,
    repo: &str,
    folder: &str,
) -> Result<SkillPackage> {
    let selection = select_folder_entries(tree, folder)?;
    let requests: Vec<(usize, String, String, bool)> = selection
        .files
        .into_iter()
        .enumerate()
        .map(|(idx, f)| {
            let url = raw_url(&endpoints.github_raw, owner, repo, &tree.sha, &f.repo_path);
            (idx, f.rel_path, url, f.executable)
        })
        .collect();

    let files = download_files(
        http,
        requests,
        false,
        DOWNLOAD_CONCURRENCY,
        MAX_FILE_BYTES,
        MAX_TOTAL_BYTES,
    )
    .await?;

    Ok(SkillPackage {
        files,
        complete: selection.complete,
    })
}

pub(crate) async fn fetch_raw_text(
    http: &HttpClient,
    endpoints: &Endpoints,
    owner: &str,
    repo: &str,
    sha: &str,
    repo_path: &str,
) -> Result<String> {
    let url = raw_url(&endpoints.github_raw, owner, repo, sha, repo_path);
    let bytes = http.retry_get_bytes(&url, MAX_FILE_BYTES, false).await?;
    String::from_utf8(bytes).map_err(|_| SkillError::Other("SKILL.md is not valid UTF-8.".into()))
}

pub(crate) async fn fetch_skill_md(
    http: &HttpClient,
    endpoints: &Endpoints,
    trees: &TreeCache,
    owner: &str,
    repo: &str,
    git_ref: &str,
    folder: &str,
) -> Result<String> {
    validate_github_owner(owner)?;
    validate_github_repo(repo)?;
    if git_ref != "HEAD" {
        validate_git_ref(git_ref)?;
    }
    validate_github_folder_path(folder)?;
    let tree = trees
        .get_or_fetch(http, endpoints, owner, repo, git_ref)
        .await?;
    let prefix = (folder != ".").then(|| format!("{folder}/"));
    let mut direct_matches = tree.entries.iter().filter(|e| {
        if e.kind != "blob" {
            return false;
        }
        let rel = match prefix.as_deref() {
            Some(p) => match e.path.strip_prefix(p) {
                Some(r) => r,
                None => return false,
            },
            None => e.path.as_str(),
        };
        !rel.contains('/') && rel.eq_ignore_ascii_case("SKILL.md")
    });
    let mut first: Option<&TreeEntry> = None;
    let mut exact: Option<&TreeEntry> = None;
    for entry in &mut direct_matches {
        let name = entry.path.rsplit('/').next().unwrap_or(&entry.path);
        if name == "SKILL.md" {
            exact = Some(entry);
            break;
        }
        if first.is_none() {
            first = Some(entry);
        }
    }
    let entry = exact.or(first).ok_or_else(|| {
        SkillError::NotFound("This skill does not contain a SKILL.md file.".into())
    })?;
    fetch_raw_text(http, endpoints, owner, repo, &tree.sha, &entry.path).await
}

fn raw_url(raw_base: &str, owner: &str, repo: &str, sha: &str, path: &str) -> String {
    format!(
        "{}/{}/{}/{}/{}",
        raw_base.trim_end_matches('/'),
        percent_encode(owner),
        percent_encode(repo),
        encode_path(sha),
        encode_path(path)
    )
}

fn parent_folder(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some((dir, _)) => dir,
        None => ".",
    }
}

fn folder_name(folder: &str) -> &str {
    if folder == "." {
        ""
    } else {
        folder.rsplit('/').next().unwrap_or(folder)
    }
}

fn is_ignored_root_path(path: &str) -> bool {
    let top = path.split('/').next().unwrap_or(path);
    matches!(top, ".git" | ".github")
}
