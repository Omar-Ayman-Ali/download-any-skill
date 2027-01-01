//! Talks to skill registries. Never touches the user's disk.

mod archive;
mod claw_hub;
mod github;
mod http;
mod skills_sh;
mod well_known;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet, VecDeque};
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::future::{Either, select};
use skill_types::{
    Audit, FileInfo, Registry, RegistryFailure, Result, Risk, SearchResults, SkillDetail,
    SkillError, SkillPackage, SkillRef, SkillSummary, split_frontmatter,
};
use tokio::sync::Semaphore;

use crate::http::{
    Endpoints, HttpClient, SingleFlight, check_limits, git_blob_sha1, is_skill_md_path,
    normalize_root_skill_md, normalize_skill_name, parse_github_source, split_owner_repo,
    validate_github_folder_path,
};
use crate::skills_sh::SkillCopy;

const MAX_DESCRIBE_CACHE: usize = 512;
const MAX_DESCRIBE_CONCURRENCY: usize = 8;
const MAX_SUMMARY_CACHE: usize = 2_000;
const MAX_COPY_CACHE: usize = 64;
const MAX_PACKAGE_CACHE_COUNT: usize = 8;
const MAX_PACKAGE_CACHE_BYTES: usize = 100 * 1024 * 1024;

#[derive(Clone, Copy, Default)]
struct SummaryMeta {
    installs: Option<u64>,
    official: bool,
    from_popular: bool,
}

/// What others found out about the safety of a skill.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ratings {
    /// The worst rating by each provider. Empty when nobody has rated the skill.
    pub audits: Vec<Audit>,
    /// They may be about other files than these, such as an older version or another skill that
    /// has the same name.
    pub outdated: bool,
}

/// The files of a skill, without what is in them.
struct Contents {
    skill_md: Option<String>,
    files: Vec<FileInfo>,
    /// The git hash of every file, in the same order. Empty where no directory rates such skills.
    hashes: Vec<String>,
    complete: bool,
}

impl Contents {
    fn of(package: &SkillPackage) -> Self {
        let info = |file: &skill_types::PackageFile| FileInfo {
            path: file.path.clone(),
            size: Some(file.bytes.len() as u64),
            executable: file.executable,
        };
        let files = package.files.iter();
        Self {
            skill_md: find_package_skill_md(package).map(str::to_owned),
            files: files.clone().map(info).collect(),
            hashes: files.map(|file| git_blob_sha1(&file.bytes)).collect(),
            complete: package.complete,
        }
    }

    fn in_folder(folder: github::FolderSelection, skill_md: Option<String>) -> Self {
        let (files, hashes) = folder
            .files
            .into_iter()
            .map(|file| {
                let info = FileInfo {
                    path: file.rel_path,
                    size: file.size,
                    executable: file.executable,
                };
                (info, file.sha)
            })
            .unzip();
        Self {
            skill_md,
            files,
            hashes,
            complete: folder.complete,
        }
    }

    fn are_those_of(&self, copy: &SkillCopy) -> bool {
        let paths = self.files.iter().map(|file| file.path.as_str());
        copy.matches(paths.zip(self.hashes.iter().map(String::as_str)))
    }
}

#[derive(Clone)]
pub struct RegistryClient {
    inner: Arc<Inner>,
}

type CopyCache = BoundedCache<[String; 3], (Instant, Arc<SkillCopy>)>;

struct Inner {
    http: HttpClient,
    endpoints: Endpoints,
    trees: github::TreeCache,
    describe_cache: Mutex<BoundedCache<SkillRef, Option<String>>>,
    summary_cache: Mutex<BoundedCache<SkillRef, SummaryMeta>>,
    describe_flight: SingleFlight<SkillRef, Result<Option<String>>>,
    describe_sem: Arc<Semaphore>,
    package_cache: Mutex<PackageCache>,
    /// What skills.sh has of the skills that were downloaded last, by owner, repository and name,
    /// and when it was asked.
    copies: Mutex<CopyCache>,
    /// Source and name of every skill that a search result warned about. ClawHub does that for
    /// skills from skills.sh, too, and says it nowhere else. So nothing is ever taken out.
    flagged: Mutex<HashSet<[String; 2]>>,
}

struct BoundedCache<K, V> {
    map: HashMap<K, V>,
    order: VecDeque<K>,
    limit: usize,
}

impl<K: Eq + std::hash::Hash + Clone, V: Clone> BoundedCache<K, V> {
    fn new(limit: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            limit,
        }
    }

    fn get(&mut self, key: &K) -> Option<V> {
        let value = self.map.get(key)?.clone();
        self.touch(key);
        Some(value)
    }

    fn insert(&mut self, key: K, value: V) {
        if self.map.contains_key(&key) {
            self.map.insert(key.clone(), value);
            self.touch(&key);
            return;
        }
        while self.order.len() >= self.limit {
            if let Some(old) = self.order.pop_front() {
                self.map.remove(&old);
            }
        }
        self.order.push_back(key.clone());
        self.map.insert(key, value);
    }

    fn touch(&mut self, key: &K) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            let item = self.order.remove(pos);
            if let Some(k) = item {
                self.order.push_back(k);
            }
        }
    }
}

/// Ratings are always asked for anew. So what they are compared with must not be old: an author
/// could replace bad files with good ones, and the new ratings would then count for the bad ones.
fn is_fresh(since: Instant, now: Instant) -> bool {
    now.duration_since(since) < github::TREE_TTL
}

struct PackageCache {
    map: HashMap<SkillRef, CachedPackage>,
    order: VecDeque<SkillRef>,
    total_bytes: usize,
}

struct CachedPackage {
    since: Instant,
    size: usize,
    package: SkillPackage,
}

impl PackageCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            total_bytes: 0,
        }
    }

    fn get(&mut self, key: &SkillRef, now: Instant) -> Option<SkillPackage> {
        let known = self.map.get(key)?;
        if !is_fresh(known.since, now) {
            return None;
        }
        let pkg = known.package.clone();
        if let Some(pos) = self.order.iter().position(|k| k == key)
            && let Some(item) = self.order.remove(pos)
        {
            self.order.push_back(item);
        }
        Some(pkg)
    }

    fn insert(&mut self, key: SkillRef, pkg: SkillPackage, now: Instant) {
        if !pkg.complete {
            return;
        }
        let size: usize = pkg.files.iter().map(|f| f.bytes.len()).sum();
        if size > MAX_PACKAGE_CACHE_BYTES {
            return;
        }
        if let Some(old) = self.map.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.size);
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
        }
        while self.order.len() >= MAX_PACKAGE_CACHE_COUNT
            || self.total_bytes.saturating_add(size) > MAX_PACKAGE_CACHE_BYTES
        {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(old) = self.map.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(old.size);
            }
        }
        self.total_bytes = self.total_bytes.saturating_add(size);
        self.order.push_back(key.clone());
        let package = CachedPackage {
            since: now,
            size,
            package: pkg,
        };
        self.map.insert(key, package);
    }
}

impl RegistryClient {
    pub fn new() -> Self {
        Self::with_endpoints(Endpoints::default())
    }

    pub(crate) fn with_endpoints(endpoints: Endpoints) -> Self {
        let http = HttpClient::new(endpoints.allow_insecure_hosts);
        Self {
            inner: Arc::new(Inner {
                http,
                endpoints,
                trees: github::TreeCache::default(),
                describe_cache: Mutex::new(BoundedCache::new(MAX_DESCRIBE_CACHE)),
                summary_cache: Mutex::new(BoundedCache::new(MAX_SUMMARY_CACHE)),
                describe_flight: SingleFlight::default(),
                describe_sem: Arc::new(Semaphore::new(MAX_DESCRIBE_CONCURRENCY)),
                package_cache: Mutex::new(PackageCache::new()),
                copies: Mutex::new(BoundedCache::new(MAX_COPY_CACHE)),
                flagged: Mutex::default(),
            }),
        }
    }

    /// `early` gets what the first directory found, so a slow one holds nothing up. The returned
    /// results are complete.
    pub async fn search(
        &self,
        query: &str,
        early: impl FnOnce(SearchResults) + Send,
    ) -> SearchResults {
        let trimmed = query.trim();
        if trimmed.chars().count() < 2 {
            return SearchResults::default();
        }

        let early = |found: &Result<Vec<SkillSummary>>| {
            if let Ok(list) = found
                && !list.is_empty()
            {
                let merged = merge_results(trimmed, Vec::new(), Ok(list.clone()), Ok(Vec::new()));
                self.record_summaries(&merged.skills, false);
                early(merged);
            }
        };
        let directories = (
            skills_sh::search(&self.inner.http, &self.inner.endpoints.skills_sh, trimmed),
            claw_hub::search(&self.inner.http, &self.inner.endpoints.claw_hub, trimmed),
        );

        if let Some(parsed) = github::parse_github_query(trimmed) {
            if parsed.is_url {
                return match github::list_skills_in_repo(
                    &self.inner.http,
                    &self.inner.endpoints,
                    &self.inner.trees,
                    &parsed,
                )
                .await
                {
                    Ok(skills) => SearchResults {
                        skills,
                        failures: Vec::new(),
                    },
                    Err(err) => SearchResults {
                        skills: Vec::new(),
                        failures: vec![RegistryFailure {
                            registry: Registry::Github,
                            message: err.to_string(),
                        }],
                    },
                };
            }

            // The repository itself is the best match, so only that comes early.
            let repo = pin!(github::list_skills_in_repo(
                &self.inner.http,
                &self.inner.endpoints,
                &self.inner.trees,
                &parsed,
            ));
            let both = pin!(async { tokio::join!(directories.0, directories.1) });
            let (gh_res, (sh_res, ch_res)) = match select(repo, both).await {
                Either::Left((repo, both)) => {
                    early(&repo);
                    (repo, both.await)
                }
                Either::Right((both, repo)) => (repo.await, both),
            };
            let gh_skills = gh_res.unwrap_or_default();
            let merged = merge_results(trimmed, gh_skills, sh_res, ch_res);
            self.record_summaries(&merged.skills, false);
            return merged;
        }

        let (sh_res, ch_res) = match select(pin!(directories.0), pin!(directories.1)).await {
            Either::Left((sh, ch)) => {
                early(&sh);
                (sh, ch.await)
            }
            Either::Right((ch, sh)) => {
                early(&ch);
                (sh.await, ch)
            }
        };
        let merged = merge_results(trimmed, Vec::new(), sh_res, ch_res);
        self.record_summaries(&merged.skills, false);
        merged
    }

    pub async fn popular(&self, page: u32) -> Result<Vec<SkillSummary>> {
        let items =
            skills_sh::popular(&self.inner.http, &self.inner.endpoints.skills_sh, page).await?;
        self.record_summaries(&items, true);
        Ok(items)
    }

    pub async fn describe(&self, skill: &SkillRef) -> Result<Option<String>> {
        {
            let mut cache = self
                .inner
                .describe_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(hit) = cache.get(skill) {
                return Ok(hit);
            }
        }

        let this = self.clone();
        let key = skill.clone();
        self.inner
            .describe_flight
            .run(key.clone(), move || async move {
                {
                    let mut cache = this
                        .inner
                        .describe_cache
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if let Some(hit) = cache.get(&key) {
                        return Ok(hit);
                    }
                }
                let _permit = this
                    .inner
                    .describe_sem
                    .acquire()
                    .await
                    .map_err(|_| SkillError::Other("Could not load description.".into()))?;
                let desc = this.describe_uncached(&key).await?;
                let mut cache = this
                    .inner
                    .describe_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                cache.insert(key, desc.clone());
                Ok(desc)
            })
            .await
    }

    async fn describe_uncached(&self, skill: &SkillRef) -> Result<Option<String>> {
        match skill.registry {
            Registry::ClawHub => {
                let meta = claw_hub::detail(
                    &self.inner.http,
                    &self.inner.endpoints.claw_hub,
                    &skill.source,
                    &skill.slug,
                )
                .await?;
                if meta.summary.is_some() {
                    return Ok(meta.summary);
                }
                Ok(meta
                    .skill_md
                    .and_then(|md| split_frontmatter(&md).0.description))
            }
            Registry::SkillsSh => {
                if let Some((owner, repo)) = split_owner_repo(&skill.source) {
                    let dl = skills_sh::download(
                        &self.inner.http,
                        &self.inner.endpoints.skills_sh,
                        owner,
                        repo,
                        &skill.slug,
                    )
                    .await?;
                    let Some(skill_md) = skills_sh::find_skill_md(&dl.files) else {
                        return Ok(None);
                    };
                    let (front, _) = split_frontmatter(&skill_md.contents);
                    Ok(front.description)
                } else {
                    well_known::describe(
                        &self.inner.http,
                        &self.inner.endpoints,
                        &skill.source,
                        &skill.slug,
                    )
                    .await
                }
            }
            Registry::Github => {
                let (owner, repo, git_ref) = parse_github_source(&skill.source)?;
                if let Some(pkg) = self.cached_package(skill)
                    && let Some(md) = find_package_skill_md(&pkg)
                {
                    let (front, _) = split_frontmatter(md);
                    return Ok(front.description);
                }
                let text = github::fetch_skill_md(
                    &self.inner.http,
                    &self.inner.endpoints,
                    &self.inner.trees,
                    owner,
                    repo,
                    git_ref.unwrap_or("HEAD"),
                    &skill.slug,
                )
                .await?;
                let (front, _) = split_frontmatter(&text);
                Ok(front.description)
            }
        }
    }

    pub async fn detail(&self, skill: &SkillRef) -> Result<SkillDetail> {
        let (contents, ratings, claw_meta) = match skill.registry {
            Registry::ClawHub => {
                let (pkg_res, meta_res) = tokio::join!(
                    self.fetch(skill),
                    tokio::time::timeout(
                        Duration::from_secs(5),
                        claw_hub::detail(
                            &self.inner.http,
                            &self.inner.endpoints.claw_hub,
                            &skill.source,
                            &skill.slug,
                        ),
                    )
                );
                let package = pkg_res?;
                let meta = meta_res.ok().and_then(Result::ok);
                let ratings = meta.as_ref().map(|meta| Ratings {
                    audits: self.with_warning(skill, claw_hub::audits_from_meta(meta)),
                    outdated: false,
                });
                (Contents::of(&package), ratings, meta)
            }
            Registry::Github => {
                let (owner, repo, git_ref) = parse_github_source(&skill.source)?;
                let contents = if let Some(pkg) = self.cached_package(skill) {
                    Contents::of(&pkg)
                } else {
                    self.detail_github_from_tree(
                        owner,
                        repo,
                        git_ref.unwrap_or("HEAD"),
                        &skill.slug,
                    )
                    .await?
                };
                let ratings = self.ratings_soon(skill, &contents).await;
                (contents, ratings, None)
            }
            Registry::SkillsSh => {
                if let Some((owner, repo)) = split_owner_repo(&skill.source) {
                    let contents = self.detail_skills_sh_github(skill, owner, repo).await?;
                    let ratings = self.ratings_soon(skill, &contents).await;
                    (contents, ratings, None)
                } else if let Some(package) = self.cached_package(skill) {
                    (Contents::of(&package), Some(Ratings::default()), None)
                } else {
                    let contents = match well_known::detail(
                        &self.inner.http,
                        &self.inner.endpoints,
                        &skill.source,
                        &skill.slug,
                    )
                    .await?
                    {
                        well_known::WellKnownDetail::Listed {
                            md,
                            files,
                            complete,
                        } => Contents {
                            skill_md: md,
                            files,
                            hashes: Vec::new(),
                            complete,
                        },
                        well_known::WellKnownDetail::Downloaded(package) => {
                            self.cache_package(skill, &package);
                            Contents::of(&package)
                        }
                    };
                    (contents, Some(Ratings::default()), None)
                }
            }
        };

        let (front, readme) = match contents.skill_md {
            Some(text) => {
                let (front, body) = split_frontmatter(&text);
                (front, body.to_owned())
            }
            None => (Default::default(), String::new()),
        };

        let fallback_name = if skill.slug == "." {
            parse_github_source(&skill.source)
                .map(|(_, repo, _)| repo.to_owned())
                .unwrap_or_else(|_| skill.source.clone())
        } else {
            skill
                .slug
                .rsplit('/')
                .next()
                .unwrap_or(&skill.slug)
                .to_owned()
        };

        let cached_summary = (skill.registry == Registry::SkillsSh)
            .then(|| self.cached_summary(skill))
            .flatten();

        let name = front
            .name
            .or_else(|| claw_meta.as_ref().and_then(|m| m.display_name.clone()))
            .unwrap_or(fallback_name);
        let description = front
            .description
            .or_else(|| claw_meta.as_ref().and_then(|m| m.summary.clone()));
        let installs = claw_meta
            .as_ref()
            .and_then(|m| m.downloads)
            .or_else(|| cached_summary.and_then(|m| m.installs));
        let official = cached_summary.is_some_and(|m| m.official);
        let flagged = ratings.as_ref().is_some_and(|ratings| {
            let mut audits = ratings.audits.iter();
            audits.any(|audit| audit.provider == "ClawHub" && audit.risk == Risk::Critical)
        });
        let audits_outdated = ratings.as_ref().is_some_and(|ratings| ratings.outdated);

        Ok(SkillDetail {
            summary: SkillSummary {
                skill: skill.clone(),
                name,
                description,
                installs,
                official,
                flagged,
                url: page_url(skill),
            },
            readme,
            files: contents.files,
            audits: ratings.map(|ratings| ratings.audits),
            audits_outdated,
            allowed_tools: front.allowed_tools,
            hooks: front.hooks,
            complete: contents.complete,
        })
    }

    async fn detail_github_from_tree(
        &self,
        owner: &str,
        repo: &str,
        git_ref: &str,
        folder: &str,
    ) -> Result<Contents> {
        validate_github_folder_path(folder)?;
        let tree = self
            .inner
            .trees
            .get_or_fetch(
                &self.inner.http,
                &self.inner.endpoints,
                owner,
                repo,
                git_ref,
            )
            .await?;
        let selection = github::select_folder_entries(&tree, folder)?;
        let md_entry = selection
            .files
            .iter()
            .find(|f| f.rel_path == "SKILL.md")
            .or_else(|| {
                selection
                    .files
                    .iter()
                    .find(|f| is_skill_md_path(&f.rel_path))
            });
        let md_text = match md_entry {
            Some(entry) => Some(
                github::fetch_raw_text(
                    &self.inner.http,
                    &self.inner.endpoints,
                    owner,
                    repo,
                    &tree.sha,
                    &entry.repo_path,
                )
                .await?,
            ),
            None => None,
        };
        Ok(Contents::in_folder(selection, md_text))
    }

    async fn detail_skills_sh_github(
        &self,
        skill: &SkillRef,
        owner: &str,
        repo: &str,
    ) -> Result<Contents> {
        if let Some(pkg) = self.cached_package(skill) {
            return Ok(Contents::of(&pkg));
        }

        let (tree_res, dl_res) = tokio::join!(
            self.inner.trees.get_or_fetch(
                &self.inner.http,
                &self.inner.endpoints,
                owner,
                repo,
                "HEAD",
            ),
            self.download_copy(owner, repo, &skill.slug)
        );

        let (dl, copy) = dl_res.ok().unzip();
        let tree = match tree_res {
            Ok(tree) => tree,
            Err(err @ (SkillError::RateLimited(_) | SkillError::Other(_))) => {
                if let Some(dl) = dl {
                    return Ok(Contents::of(&package_from_skills_sh_download(dl)?));
                }
                return Err(err);
            }
            Err(err) => return Err(err),
        };

        let sh_md = dl.as_ref().and_then(|d| skills_sh::find_skill_md(&d.files));
        let folder = github::find_skill_folder(
            &self.inner.http,
            &self.inner.endpoints,
            &tree,
            owner,
            repo,
            &skill.slug,
            copy.as_deref(),
        )
        .await?;
        let selection = github::select_folder_entries(&tree, &folder)?;

        let md_entry = selection
            .files
            .iter()
            .find(|f| f.rel_path == "SKILL.md")
            .or_else(|| {
                selection
                    .files
                    .iter()
                    .find(|f| is_skill_md_path(&f.rel_path))
            });
        let md_text = match md_entry {
            Some(entry) => {
                if let Some(sh_file) = sh_md
                    && git_blob_sha1(sh_file.contents.as_bytes()) == entry.sha
                {
                    Some(sh_file.contents.clone())
                } else {
                    Some(
                        github::fetch_raw_text(
                            &self.inner.http,
                            &self.inner.endpoints,
                            owner,
                            repo,
                            &tree.sha,
                            &entry.repo_path,
                        )
                        .await?,
                    )
                }
            }
            None => None,
        };

        Ok(Contents::in_folder(selection, md_text))
    }

    /// The skill and its ratings. This is the only way to get something to install, because a
    /// skill can only be looked up safely once it is clear what it is: a repository gives the same
    /// skill for several spellings, and the ratings know just one of them.
    ///
    /// An error in place of the ratings means that they could not be found out.
    pub async fn fetch_rated(&self, skill: &SkillRef) -> Result<(SkillPackage, Result<Ratings>)> {
        let package = self.fetch(skill).await?;
        let ratings = self.ratings(skill, &Contents::of(&package)).await;
        Ok((package, ratings))
    }

    /// For a page that someone is waiting for. `None` when the ratings could not be loaded.
    async fn ratings_soon(&self, skill: &SkillRef, contents: &Contents) -> Option<Ratings> {
        tokio::time::timeout(Duration::from_secs(8), self.ratings(skill, contents))
            .await
            .ok()?
            .ok()
    }

    async fn ratings(&self, skill: &SkillRef, contents: &Contents) -> Result<Ratings> {
        let http = &self.inner.http;
        let endpoints = &self.inner.endpoints;
        let (owner, repo, asked) = match skill.registry {
            Registry::ClawHub => {
                let base = &endpoints.claw_hub;
                let audits = claw_hub::audits(http, base, &skill.source, &skill.slug).await?;
                return Ok(Ratings {
                    audits: self.with_warning(skill, audits),
                    outdated: false,
                });
            }
            Registry::SkillsSh => match split_owner_repo(&skill.source) {
                Some((owner, repo)) => (owner, repo, skill.slug.clone()),
                // Nobody rates what a website serves.
                None => return Ok(Ratings::default()),
            },
            Registry::Github => {
                let (owner, repo, _) = parse_github_source(&skill.source)?;
                (owner, repo, github_folder_name(repo, &skill.slug))
            }
        };
        let skill_md = contents
            .skill_md
            .as_deref()
            .ok_or_else(|| SkillError::Other("Could not read this skill's SKILL.md.".into()))?;
        let names = rated_names(&asked, split_frontmatter(skill_md).0.name.as_deref());

        let look_up = async {
            let (mut rated, moved_to) = tokio::try_join!(
                skills_sh::ratings(http, endpoints, owner, repo, &names),
                github::current_name(http, endpoints, owner, repo),
            )?;
            let mut sources = vec![format!("{owner}/{repo}")];
            // GitHub still answers to a repository's old name, and each name has its own ratings.
            if let Some((owner, repo)) = moved_to {
                rated.extend(skills_sh::ratings(http, endpoints, &owner, &repo, &names).await?);
                sources.push(format!("{owner}/{repo}"));
            }

            let mut outdated = !rated.is_empty();
            for skill in &rated {
                let copy = self.copy(&skill.owner, &skill.repo, &skill.name).await;
                if copy.is_some_and(|copy| contents.are_those_of(&copy)) {
                    outdated = false;
                    break;
                }
            }
            let mut audits: Vec<Audit> = rated.into_iter().flat_map(|skill| skill.audits).collect();
            if self.is_flagged(&sources, &names) {
                audits.push(clawhub_warning());
            }
            Ok(Ratings {
                audits: skills_sh::worst(audits),
                outdated,
            })
        };
        tokio::time::timeout(Duration::from_secs(20), look_up)
            .await
            .map_err(|_| SkillError::Offline("The audit check timed out.".into()))?
    }

    /// Adds the warning that ClawHub gave in its search results, if its page has none.
    fn with_warning(&self, skill: &SkillRef, mut audits: Vec<Audit>) -> Vec<Audit> {
        if self.is_flagged(
            std::slice::from_ref(&skill.source),
            std::slice::from_ref(&skill.slug),
        ) {
            audits.push(clawhub_warning());
        }
        skills_sh::worst(audits)
    }

    fn is_flagged(&self, sources: &[String], names: &[String]) -> bool {
        let flagged = self.inner.flagged.lock();
        let flagged = flagged.unwrap_or_else(|err| err.into_inner());
        sources.iter().any(|source| {
            let mut names = names.iter();
            names.any(|name| flagged.contains(&flag_key(source, name)))
        })
    }

    async fn download_copy(
        &self,
        owner: &str,
        repo: &str,
        name: &str,
    ) -> Result<(skills_sh::DownloadResponse, Arc<SkillCopy>)> {
        let base = &self.inner.endpoints.skills_sh;
        let download = skills_sh::download(&self.inner.http, base, owner, repo, name).await?;
        let copy = Arc::new(SkillCopy::of(&download));
        let mut copies = self.inner.copies.lock().unwrap_or_else(|e| e.into_inner());
        let key = [owner, repo, name].map(str::to_owned);
        copies.insert(key, (Instant::now(), copy.clone()));
        Ok((download, copy))
    }

    /// What skills.sh has of a skill. `None` when there is nothing to compare with.
    async fn copy(&self, owner: &str, repo: &str, name: &str) -> Option<Arc<SkillCopy>> {
        let known = {
            let mut copies = self.inner.copies.lock().unwrap_or_else(|e| e.into_inner());
            copies.get(&[owner, repo, name].map(str::to_owned))
        };
        match known {
            Some((since, copy)) if is_fresh(since, Instant::now()) => Some(copy),
            _ => Some(self.download_copy(owner, repo, name).await.ok()?.1),
        }
    }

    #[cfg(test)]
    async fn audits(&self, skill: &SkillRef) -> Result<Vec<Audit>> {
        let contents = match (self.cached_package(skill), skill.registry) {
            (Some(package), _) => Contents::of(&package),
            (None, Registry::Github) => {
                let (owner, repo, git_ref) = parse_github_source(&skill.source)?;
                let git_ref = git_ref.unwrap_or("HEAD");
                self.detail_github_from_tree(owner, repo, git_ref, &skill.slug)
                    .await?
            }
            (None, _) => Contents {
                skill_md: Some(String::new()),
                files: Vec::new(),
                hashes: Vec::new(),
                complete: true,
            },
        };
        Ok(self.ratings(skill, &contents).await?.audits)
    }

    pub async fn fetch(&self, skill: &SkillRef) -> Result<SkillPackage> {
        if let Some(pkg) = self.cached_package(skill) {
            return Ok(pkg);
        }

        let pkg = match skill.registry {
            Registry::ClawHub => {
                claw_hub::fetch(
                    &self.inner.http,
                    &self.inner.endpoints.claw_hub,
                    &skill.source,
                    &skill.slug,
                )
                .await?
            }
            Registry::Github => {
                let (owner, repo, git_ref) = parse_github_source(&skill.source)?;
                validate_github_folder_path(&skill.slug)?;
                let tree = self
                    .inner
                    .trees
                    .get_or_fetch(
                        &self.inner.http,
                        &self.inner.endpoints,
                        owner,
                        repo,
                        git_ref.unwrap_or("HEAD"),
                    )
                    .await?;
                github::download_folder(
                    &self.inner.http,
                    &self.inner.endpoints,
                    &tree,
                    owner,
                    repo,
                    &skill.slug,
                )
                .await?
            }
            Registry::SkillsSh => self.fetch_skills_sh(skill).await?,
        };

        self.cache_package(skill, &pkg);
        Ok(pkg)
    }

    fn cache_package(&self, skill: &SkillRef, pkg: &SkillPackage) {
        if !pkg.complete {
            return;
        }
        let mut cache = self
            .inner
            .package_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        cache.insert(skill.clone(), pkg.clone(), Instant::now());
    }

    async fn fetch_skills_sh(&self, skill: &SkillRef) -> Result<SkillPackage> {
        let Some((owner, repo)) = split_owner_repo(&skill.source) else {
            return well_known::fetch(
                &self.inner.http,
                &self.inner.endpoints,
                &skill.source,
                &skill.slug,
            )
            .await;
        };

        let (tree_res, dl_res) = tokio::join!(
            self.inner.trees.get_or_fetch(
                &self.inner.http,
                &self.inner.endpoints,
                owner,
                repo,
                "HEAD",
            ),
            self.download_copy(owner, repo, &skill.slug)
        );

        let (dl, copy) = dl_res.ok().unzip();
        let tree = match tree_res {
            Ok(tree) => tree,
            Err(err @ (SkillError::RateLimited(_) | SkillError::Other(_))) => {
                if let Some(dl) = dl {
                    return package_from_skills_sh_download(dl);
                }
                return Err(err);
            }
            Err(err) => return Err(err),
        };

        let folder = github::find_skill_folder(
            &self.inner.http,
            &self.inner.endpoints,
            &tree,
            owner,
            repo,
            &skill.slug,
            copy.as_deref(),
        )
        .await?;

        github::download_folder(
            &self.inner.http,
            &self.inner.endpoints,
            &tree,
            owner,
            repo,
            &folder,
        )
        .await
    }

    fn cached_package(&self, skill: &SkillRef) -> Option<SkillPackage> {
        let mut cache = self
            .inner
            .package_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        cache.get(skill, Instant::now())
    }

    fn record_summaries(&self, items: &[SkillSummary], from_popular: bool) {
        let mut cache = self
            .inner
            .summary_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for item in items {
            if item.flagged {
                let mut flagged = self.inner.flagged.lock().unwrap_or_else(|e| e.into_inner());
                flagged.insert(flag_key(&item.skill.source, &item.skill.slug));
            }
            if item.skill.registry != Registry::SkillsSh {
                continue;
            }
            let existing = cache.get(&item.skill).unwrap_or_default();
            let installs = if from_popular {
                item.installs.or(existing.installs)
            } else if existing.from_popular {
                existing.installs.or(item.installs)
            } else {
                item.installs.or(existing.installs)
            };
            cache.insert(
                item.skill.clone(),
                SummaryMeta {
                    installs,
                    official: existing.official || item.official,
                    from_popular: existing.from_popular || from_popular,
                },
            );
        }
    }

    fn cached_summary(&self, skill: &SkillRef) -> Option<SummaryMeta> {
        let mut cache = self
            .inner
            .summary_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        cache.get(skill)
    }
}

impl Default for RegistryClient {
    fn default() -> Self {
        Self::new()
    }
}

/// Every name a skill may be rated under: what it was asked for by and what it calls itself, each
/// also in the form that skills.sh turns names into.
fn rated_names(asked: &str, own_name: Option<&str>) -> Vec<String> {
    let mut names = Vec::with_capacity(4);
    for name in [Some(asked), own_name].into_iter().flatten() {
        for name in [name.trim().to_owned(), normalize_skill_name(name.trim())] {
            if !matches!(name.as_str(), "" | "." | "..") && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

fn github_folder_name(repo: &str, slug: &str) -> String {
    if slug == "." {
        repo.to_owned()
    } else {
        slug.rsplit('/').next().unwrap_or(slug).to_owned()
    }
}

/// The page of a skill that a person can open in a browser.
pub fn page_url(skill: &SkillRef) -> String {
    match skill.registry {
        Registry::SkillsSh => skills_sh::skill_url(&skill.source, &skill.slug),
        Registry::ClawHub => claw_hub::skill_url(&skill.source, &skill.slug),
        Registry::Github => match parse_github_source(&skill.source) {
            Ok((owner, repo, git_ref)) => github::skill_url(owner, repo, git_ref, &skill.slug),
            Err(_) => format!("https://github.com/{}", skill.source),
        },
    }
}

fn clawhub_warning() -> Audit {
    Audit {
        provider: "ClawHub".into(),
        risk: Risk::Critical,
    }
}

/// Directories do not agree on capitals.
fn flag_key(source: &str, name: &str) -> [String; 2] {
    [source.to_lowercase(), name.to_lowercase()]
}

fn package_from_skills_sh_download(dl: skills_sh::DownloadResponse) -> Result<SkillPackage> {
    if dl.files.is_empty() {
        return Err(SkillError::NotFound(
            "That skill could not be found.".into(),
        ));
    }
    check_limits(
        dl.files.len(),
        dl.files.iter().map(|f| f.contents.len() as u64),
    )?;
    let mut files: Vec<skill_types::PackageFile> = dl
        .files
        .into_iter()
        .map(|file| skill_types::PackageFile {
            path: file.path,
            bytes: file.contents.into_bytes(),
            executable: false,
        })
        .collect();
    normalize_root_skill_md(&mut files, |f| f.path.as_str(), |f, p| f.path = p);
    Ok(SkillPackage {
        files,
        complete: false,
    })
}

fn find_package_skill_md(pkg: &SkillPackage) -> Option<&str> {
    let file = pkg
        .files
        .iter()
        .find(|f| f.path == "SKILL.md")
        .or_else(|| pkg.files.iter().find(|f| is_skill_md_path(&f.path)))?;
    std::str::from_utf8(&file.bytes).ok()
}

fn merge_results(
    query: &str,
    github_skills: Vec<SkillSummary>,
    sh_res: Result<Vec<SkillSummary>>,
    ch_res: Result<Vec<SkillSummary>>,
) -> SearchResults {
    let mut failures = Vec::new();
    let sh = match sh_res {
        Ok(list) => list,
        Err(err) => {
            failures.push(RegistryFailure {
                registry: Registry::SkillsSh,
                message: err.to_string(),
            });
            Vec::new()
        }
    };
    let ch = match ch_res {
        Ok(list) => list,
        Err(err) => {
            failures.push(RegistryFailure {
                registry: Registry::ClawHub,
                message: err.to_string(),
            });
            Vec::new()
        }
    };

    let q_lower = query.to_lowercase();
    let is_exact = |s: &SkillSummary| {
        s.skill.slug.to_lowercase() == q_lower || s.name.to_lowercase() == q_lower
    };

    let (sh_exact, sh_rest): (Vec<_>, Vec<_>) = sh.into_iter().partition(is_exact);
    let (ch_exact, ch_rest): (Vec<_>, Vec<_>) = ch.into_iter().partition(is_exact);

    let mut skills: Vec<SkillSummary> = Vec::with_capacity(
        github_skills.len() + sh_exact.len() + ch_exact.len() + sh_rest.len() + ch_rest.len(),
    );

    for item in github_skills
        .into_iter()
        .chain(interleave(sh_exact, ch_exact))
        .chain(interleave(sh_rest, ch_rest))
    {
        match skills.iter_mut().find(|known| known.skill == item.skill) {
            // Both directories can list the same skill, and a warning by either one counts.
            Some(known) => known.flagged |= item.flagged,
            None => skills.push(item),
        }
    }

    SearchResults { skills, failures }
}

fn interleave<T>(a: Vec<T>, b: Vec<T>) -> Vec<T> {
    let mut a = a.into_iter();
    let mut b = b.into_iter();
    let mut out = Vec::new();
    loop {
        match (a.next(), b.next()) {
            (Some(x), Some(y)) => {
                out.push(x);
                out.push(y);
            }
            (Some(x), None) => out.push(x),
            (None, Some(y)) => out.push(y),
            (None, None) => break,
        }
    }
    out
}
