use std::collections::HashMap;
use std::future::Future;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use futures::stream::{self, StreamExt};
use reqwest::redirect::Policy;
use reqwest::{Client, Response, StatusCode, Url};
use serde::de::DeserializeOwned;
use sha1::{Digest, Sha1};
use skill_types::{PackageFile, Result, SkillError};
use tokio::sync::watch;

pub const USER_AGENT: &str = "download-any-skill/0.1";
pub const MAX_FILES: usize = 2_000;
pub const MAX_FILE_BYTES: u64 = 25 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: u64 = 60 * 1024 * 1024;
pub const MAX_JSON_BYTES: u64 = 25 * 1024 * 1024;
pub const MAX_AUDIT_BYTES: u64 = 2 * 1024 * 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) const JSON_TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) const TREE_TIMEOUT: Duration = Duration::from_secs(60);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone)]
pub(crate) struct Endpoints {
    pub skills_sh: String,
    pub audit: String,
    pub claw_hub: String,
    pub github_api: String,
    pub github_raw: String,
    pub git_clone_base: String,
    /// Only enabled in tests pointing well-known fetches at a local wiremock server.
    pub allow_insecure_hosts: bool,
    pub disable_git: bool,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            skills_sh: "https://www.skills.sh".into(),
            audit: "https://add-skill.vercel.sh".into(),
            claw_hub: "https://clawhub.ai".into(),
            github_api: "https://api.github.com".into(),
            github_raw: "https://raw.githubusercontent.com".into(),
            git_clone_base: "https://github.com".into(),
            allow_insecure_hosts: false,
            disable_git: false,
        }
    }
}

#[derive(Clone)]
pub(crate) struct HttpClient {
    client: Client,
    well_known: Client,
}

impl HttpClient {
    pub(crate) fn new(allow_insecure_hosts: bool) -> Self {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .build()
            .expect("failed to build HTTP client");

        let policy = if allow_insecure_hosts {
            Policy::limited(5)
        } else {
            Policy::custom(|attempt| {
                if attempt.previous().len() >= 5 {
                    return attempt.error("too many redirects");
                }
                match validate_outbound_url(attempt.url()) {
                    Ok(()) => attempt.follow(),
                    Err(err) => attempt.error(err.to_string()),
                }
            })
        };

        let well_known = Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .redirect(policy)
            .build()
            .expect("failed to build well-known HTTP client with redirect policy");

        Self { client, well_known }
    }

    /// Where `url` leads after redirects. The page itself is not read.
    pub(crate) async fn final_url(&self, url: &str) -> Result<Url> {
        let response = send_checked(&self.client, url, JSON_TIMEOUT).await?;
        Ok(response.url().clone())
    }

    pub(crate) async fn get_bytes(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>> {
        self.get_bytes_with(&self.client, url, max_bytes, DOWNLOAD_TIMEOUT)
            .await
    }

    /// `None` when there is no such page, or when the server takes the address for a mistake.
    /// Any other trouble stays an error.
    pub(crate) async fn get_page(&self, url: &str, max_bytes: u64) -> Result<Option<Vec<u8>>> {
        let response = send(&self.client, url, DOWNLOAD_TIMEOUT).await?;
        if matches!(
            response.status(),
            StatusCode::NOT_FOUND | StatusCode::BAD_REQUEST
        ) {
            return Ok(None);
        }
        read_bytes_limited(check_status(response)?, max_bytes, None)
            .await
            .map(Some)
    }

    pub(crate) async fn get_json<T: DeserializeOwned>(
        &self,
        url: &str,
        max_bytes: u64,
    ) -> Result<T> {
        self.get_json_with_timeout(url, max_bytes, JSON_TIMEOUT)
            .await
    }

    pub(crate) async fn get_json_with_timeout<T: DeserializeOwned>(
        &self,
        url: &str,
        max_bytes: u64,
        timeout: Duration,
    ) -> Result<T> {
        let bytes = self
            .get_bytes_with(&self.client, url, max_bytes, timeout)
            .await?;
        serde_json::from_slice(&bytes)
            .map_err(|_| SkillError::Other("The registry returned an unexpected response.".into()))
    }

    pub(crate) async fn get_bytes_well_known_with_timeout(
        &self,
        url: &str,
        max_bytes: u64,
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        self.get_bytes_with(&self.well_known, url, max_bytes, timeout)
            .await
    }

    async fn get_bytes_with(
        &self,
        client: &Client,
        url: &str,
        max_bytes: u64,
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        let response = send_checked(client, url, timeout).await?;
        read_bytes_limited(response, max_bytes, None).await
    }

    pub(crate) async fn retry_get_bytes(
        &self,
        url: &str,
        max_bytes: u64,
        well_known: bool,
    ) -> Result<Vec<u8>> {
        self.retry_get_bytes_with_budget(url, max_bytes, well_known, None)
            .await
    }

    async fn retry_get_bytes_with_budget(
        &self,
        url: &str,
        max_bytes: u64,
        well_known: bool,
        budget: Option<&ByteBudget>,
    ) -> Result<Vec<u8>> {
        let client = if well_known {
            &self.well_known
        } else {
            &self.client
        };
        let delays = [Duration::from_millis(150), Duration::from_millis(400)];
        let mut attempt = 0;
        loop {
            let res = async {
                let response = send_checked(client, url, DOWNLOAD_TIMEOUT).await?;
                read_bytes_limited(response, max_bytes, budget).await
            }
            .await;
            match res {
                Ok(bytes) => return Ok(bytes),
                Err(err @ (SkillError::NotFound(_) | SkillError::Unsafe(_))) => return Err(err),
                Err(_) if attempt < delays.len() => {
                    tokio::time::sleep(delays[attempt]).await;
                    attempt += 1;
                }
                Err(err) => return Err(err),
            }
        }
    }
}

#[derive(Clone)]
struct ByteBudget {
    used: Arc<AtomicU64>,
    limit: u64,
}

impl ByteBudget {
    fn new(limit: u64) -> Self {
        Self {
            used: Arc::new(AtomicU64::new(0)),
            limit,
        }
    }
}

struct BudgetReservation<'a> {
    budget: &'a ByteBudget,
    bytes: u64,
    committed: bool,
}

impl<'a> BudgetReservation<'a> {
    fn new(budget: &'a ByteBudget) -> Self {
        Self {
            budget,
            bytes: 0,
            committed: false,
        }
    }

    fn reserve(&mut self, len: u64) -> Result<()> {
        let prev = self.budget.used.fetch_add(len, Ordering::SeqCst);
        self.bytes = self.bytes.saturating_add(len);
        if prev.saturating_add(len) > self.budget.limit {
            return Err(SkillError::Unsafe(
                "This skill exceeds the 60 MB total size limit.".into(),
            ));
        }
        Ok(())
    }

    fn commit(&mut self) {
        self.committed = true;
    }
}

impl Drop for BudgetReservation<'_> {
    fn drop(&mut self) {
        if !self.committed && self.bytes > 0 {
            self.budget.used.fetch_sub(self.bytes, Ordering::SeqCst);
        }
    }
}

pub(crate) async fn download_files(
    http: &HttpClient,
    requests: Vec<(usize, String, String, bool)>,
    well_known: bool,
    concurrency: usize,
    max_file_bytes: u64,
    max_total_bytes: u64,
) -> Result<Vec<PackageFile>> {
    let budget = ByteBudget::new(max_total_bytes);
    let mut ordered: Vec<(usize, PackageFile)> = Vec::with_capacity(requests.len());
    let mut downloads = stream::iter(requests.into_iter().map(|(idx, rel, url, executable)| {
        let http = http.clone();
        let budget = budget.clone();
        async move {
            let res = http
                .retry_get_bytes_with_budget(&url, max_file_bytes, well_known, Some(&budget))
                .await
                .map(|bytes| PackageFile {
                    path: rel,
                    bytes,
                    executable,
                });
            (idx, res)
        }
    }))
    .buffer_unordered(concurrency);

    while let Some((idx, res)) = downloads.next().await {
        ordered.push((idx, res?));
    }
    ordered.sort_by_key(|(idx, _)| *idx);
    Ok(ordered.into_iter().map(|(_, f)| f).collect())
}

async fn send_checked(client: &Client, url: &str, timeout: Duration) -> Result<Response> {
    check_status(send(client, url, timeout).await?)
}

async fn send(client: &Client, url: &str, timeout: Duration) -> Result<Response> {
    let request = client.get(url).timeout(timeout);
    request.send().await.map_err(map_request_error)
}

fn check_status(response: Response) -> Result<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    Err(map_status(
        status,
        response.headers().get("x-ratelimit-remaining"),
    ))
}

fn map_request_error(err: reqwest::Error) -> SkillError {
    if err.is_timeout() || err.is_connect() {
        SkillError::Offline("Could not reach the registry. Check your internet connection.".into())
    } else if err.is_redirect() {
        SkillError::Unsafe("The registry redirected to an unsafe address.".into())
    } else {
        SkillError::Other("Could not load data from the registry.".into())
    }
}

fn map_status(status: StatusCode, remaining: Option<&reqwest::header::HeaderValue>) -> SkillError {
    if status == StatusCode::TOO_MANY_REQUESTS
        || (status == StatusCode::FORBIDDEN
            && remaining.and_then(|v| v.to_str().ok()).map(str::trim) == Some("0"))
    {
        return SkillError::RateLimited(
            "The registry is limiting requests right now. Try again in a bit.".into(),
        );
    }
    if status == StatusCode::NOT_FOUND {
        return SkillError::NotFound("That skill could not be found.".into());
    }
    SkillError::Other("The registry returned an unexpected error.".into())
}

async fn read_bytes_limited(
    mut response: Response,
    max_bytes: u64,
    budget: Option<&ByteBudget>,
) -> Result<Vec<u8>> {
    if let Some(len) = response.content_length()
        && len > max_bytes
    {
        return Err(SkillError::Unsafe(
            "A file from the registry exceeds the size limit.".into(),
        ));
    }

    let mut reservation = budget.map(BudgetReservation::new);
    let mut out = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(map_request_error)? {
        let next_len = (out.len() as u64).saturating_add(chunk.len() as u64);
        if next_len > max_bytes {
            return Err(SkillError::Unsafe(
                "A file from the registry exceeds the size limit.".into(),
            ));
        }
        if let Some(res) = reservation.as_mut() {
            res.reserve(chunk.len() as u64)?;
        }
        out.extend_from_slice(&chunk);
    }
    if let Some(res) = reservation.as_mut() {
        res.commit();
    }
    Ok(out)
}

pub(crate) fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(hex_upper(byte >> 4));
            out.push(hex_upper(byte & 0x0f));
        }
    }
    out
}

pub(crate) fn percent_decode(input: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut rest = input.as_bytes();
    while let [first, tail @ ..] = rest {
        let code = hex_byte(tail).filter(|_| *first == b'%');
        out.push(code.unwrap_or(*first));
        rest = if code.is_some() { &tail[2..] } else { tail };
    }
    out
}

/// The byte that two hexadecimal digits stand for.
fn hex_byte(digits: &[u8]) -> Option<u8> {
    let digit = |at: usize| char::from(*digits.get(at)?).to_digit(16);
    u8::try_from(digit(0)? * 16 + digit(1)?).ok()
}

pub(crate) fn encode_path(path: &str) -> String {
    path.split('/')
        .map(percent_encode)
        .collect::<Vec<_>>()
        .join("/")
}

fn hex_upper(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        10..=15 => (b'A' + (n - 10)) as char,
        _ => '0',
    }
}

pub(crate) fn bytes_to_hex_lower(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        hex.push(hex_lower(byte >> 4));
        hex.push(hex_lower(byte & 0x0f));
    }
    hex
}

pub(crate) fn git_blob_sha1(bytes: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(format!("blob {}\0", bytes.len()).as_bytes());
    hasher.update(bytes);
    bytes_to_hex_lower(&hasher.finalize())
}

fn hex_lower(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        10..=15 => (b'a' + (n - 10)) as char,
        _ => '0',
    }
}

pub(crate) fn validate_github_owner(owner: &str) -> Result<()> {
    let ok = !owner.is_empty()
        && owner.len() <= 100
        && !owner.starts_with('-')
        && !owner.ends_with('-')
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(SkillError::Unsafe(
            "That GitHub owner name is not valid.".into(),
        ))
    }
}

pub(crate) fn validate_github_repo(repo: &str) -> Result<()> {
    let ok = !repo.is_empty()
        && repo.len() <= 100
        && repo != "."
        && repo != ".."
        && repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if ok {
        Ok(())
    } else {
        Err(SkillError::Unsafe(
            "That GitHub repository name is not valid.".into(),
        ))
    }
}

pub(crate) fn split_owner_repo(source: &str) -> Option<(&str, &str)> {
    let (owner, repo) = source.split_once('/')?;
    if repo.contains('/') {
        return None;
    }
    validate_github_owner(owner).ok()?;
    validate_github_repo(repo).ok()?;
    Some((owner, repo))
}

pub(crate) fn validate_git_ref(git_ref: &str) -> Result<()> {
    let ok = !git_ref.is_empty()
        && !git_ref.starts_with('-')
        && !git_ref.contains("..")
        && !git_ref.chars().any(|c| {
            c.is_control()
                || c == ' '
                || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\' | '#')
        });
    if ok {
        Ok(())
    } else {
        Err(SkillError::Unsafe(
            "That GitHub branch or tag name is not valid.".into(),
        ))
    }
}

pub(crate) fn parse_github_source(source: &str) -> Result<(&str, &str, Option<&str>)> {
    let (repo_part, git_ref) = match source.split_once('#') {
        Some((repo_part, git_ref)) => {
            validate_git_ref(git_ref)?;
            (repo_part, Some(git_ref))
        }
        None => (source, None),
    };
    let (owner, repo) = split_owner_repo(repo_part)
        .ok_or_else(|| SkillError::Unsafe("That GitHub repository is not valid.".into()))?;
    Ok((owner, repo, git_ref))
}

pub(crate) fn validate_outbound_url(url: &Url) -> Result<()> {
    if url.scheme() != "https" {
        return Err(SkillError::Unsafe("The address must use https.".into()));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(SkillError::Unsafe(
            "The address must not contain credentials.".into(),
        ));
    }
    if let Some(port) = url.port()
        && port != 443
    {
        return Err(SkillError::Unsafe(
            "The address must use the default https port.".into(),
        ));
    }
    match url.host_str() {
        Some(host) => validate_public_host(host),
        None => Err(SkillError::Unsafe(
            "The address is missing a host name.".into(),
        )),
    }
}

pub(crate) fn validate_public_host(host: &str) -> Result<()> {
    let err = || SkillError::Unsafe("That host name is not a public web address.".into());
    if host.is_empty() || host.len() > 253 {
        return Err(err());
    }
    if host.bytes().any(|b| {
        b.is_ascii_control()
            || b.is_ascii_whitespace()
            || matches!(b, b'/' | b'\\' | b'@' | b':' | b'?' | b'#' | b'[' | b']')
    }) {
        return Err(err());
    }
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") {
        return Err(err());
    }
    if lower.parse::<IpAddr>().is_ok() {
        return Err(err());
    }
    if !lower.contains('.') {
        return Err(err());
    }
    for label in lower.split('.') {
        let valid = !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !valid {
            return Err(err());
        }
    }
    Ok(())
}

pub(crate) fn validate_single_slug(slug: &str) -> Result<()> {
    let ok = !slug.is_empty()
        && slug != "."
        && slug != ".."
        && !slug.contains(['/', '\\', '\0', '?', '#']);
    if ok {
        Ok(())
    } else {
        Err(SkillError::Unsafe(
            "That skill identifier is not valid.".into(),
        ))
    }
}

pub(crate) fn validate_rel_path(path: &str) -> Result<()> {
    let err = || SkillError::Unsafe("The skill contains an unsafe file path.".into());
    if path.is_empty() || path.starts_with('/') || path.contains(['\\', '\0', '?', '#']) {
        return Err(err());
    }
    for seg in path.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg == ".git" {
            return Err(err());
        }
    }
    Ok(())
}

pub(crate) fn validate_github_folder_path(path: &str) -> Result<()> {
    if path == "." {
        Ok(())
    } else {
        validate_rel_path(path)
    }
}

pub(crate) fn normalize_skill_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut in_dash = false;
    for ch in name.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '_') {
            out.push(ch);
            in_dash = false;
        } else if !in_dash {
            out.push('-');
            in_dash = true;
        }
    }
    out
}

pub(crate) fn check_limits(count: usize, file_sizes: impl Iterator<Item = u64>) -> Result<()> {
    if count > MAX_FILES {
        return Err(SkillError::Unsafe(format!(
            "This skill has more than {MAX_FILES} files."
        )));
    }
    let mut total: u64 = 0;
    for size in file_sizes {
        if size > MAX_FILE_BYTES {
            return Err(SkillError::Unsafe(
                "A file in this skill exceeds the 25 MB limit.".into(),
            ));
        }
        total = total.saturating_add(size);
        if total > MAX_TOTAL_BYTES {
            return Err(SkillError::Unsafe(
                "This skill exceeds the 60 MB total size limit.".into(),
            ));
        }
    }
    Ok(())
}

pub(crate) fn is_skill_md_path(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.eq_ignore_ascii_case("SKILL.md")
}

pub(crate) fn normalize_root_skill_md<T>(
    items: &mut [T],
    get_path: impl Fn(&T) -> &str,
    set_path: impl Fn(&mut T, String),
) {
    if items.iter().any(|item| get_path(item) == "SKILL.md") {
        return;
    }
    let mut matches = items.iter().enumerate().filter(|(_, item)| {
        let p = get_path(item);
        !p.contains('/') && p.eq_ignore_ascii_case("SKILL.md")
    });
    if let (Some((idx, _)), None) = (matches.next(), matches.next()) {
        set_path(&mut items[idx], "SKILL.md".into());
    }
}

/// Deduplicates concurrent async calls for the same key.
#[derive(Clone)]
pub(crate) struct SingleFlight<K, V> {
    inflight: Arc<Mutex<HashMap<K, watch::Receiver<Option<V>>>>>,
}

impl<K, V> Default for SingleFlight<K, V> {
    fn default() -> Self {
        Self {
            inflight: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

impl<K, V> SingleFlight<K, V>
where
    K: Eq + std::hash::Hash + Clone + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    pub(crate) async fn run<'a, F, Fut>(&'a self, key: K, work: F) -> V
    where
        F: FnOnce() -> Fut + Send + 'a,
        Fut: Future<Output = V> + Send + 'a,
    {
        let existing = {
            let guard = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(&key).cloned()
        };
        if let Some(mut rx) = existing {
            loop {
                if let Some(value) = rx.borrow().clone() {
                    return value;
                }
                if rx.changed().await.is_err() {
                    break;
                }
            }
            // Leader was cancelled before sending; re-run independently.
            return Box::pin(self.run_inner(key, work)).await;
        }
        self.run_inner(key, work).await
    }

    fn run_inner<'a, F, Fut>(&'a self, key: K, work: F) -> BoxFuture<'a, V>
    where
        F: FnOnce() -> Fut + Send + 'a,
        Fut: Future<Output = V> + Send + 'a,
    {
        Box::pin(async move {
            let (tx, rx) = watch::channel(None);
            {
                let mut guard = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
                guard.insert(key.clone(), rx);
            }
            let _cleanup = FlightGuard {
                inflight: Arc::clone(&self.inflight),
                key,
            };
            let value = work().await;
            let _ = tx.send(Some(value.clone()));
            value
        })
    }
}

struct FlightGuard<K, V>
where
    K: Eq + std::hash::Hash,
{
    inflight: Arc<Mutex<HashMap<K, watch::Receiver<Option<V>>>>>,
    key: K,
}

impl<K, V> Drop for FlightGuard<K, V>
where
    K: Eq + std::hash::Hash,
{
    fn drop(&mut self) {
        let mut guard = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(&self.key);
    }
}
