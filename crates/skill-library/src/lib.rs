//! Reads and changes the skills on this computer. Never touches the network.

mod store;
mod validate;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, TryLockError};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use skill_types::{
    Agent, AgentFolder, FileInfo, InstalledDetail, InstalledSkill, Placement, Result, Settings,
    SkillError, SkillPackage, SkillRef, Tool, split_frontmatter,
};
use tempfile::TempDir;

use crate::store::{
    ManifestEntry, SystemTrash, Trasher, dir_content_hash, package_content_hash, read_manifest,
    read_settings, sha256_hex, skill_id, unix_seconds, write_manifest, write_settings,
};
use crate::validate::{
    MAX_FILES, folder_name, safe_child_path, shown, validate_package, verify_direct_child,
};

const AGENTS: [Agent; 4] = [
    Agent::Claude,
    Agent::Codex,
    Agent::Antigravity,
    Agent::Shared,
];
const TEMP_PREFIX: &str = ".download-any-skill-tmp-";
/// The skill being replaced waits next to its place under this name. It belongs to the user, so
/// it is never deleted.
const ASIDE_PREFIX: &str = ".download-any-skill-old-";
const LOCK_PATIENCE: Duration = Duration::from_secs(20);
const STALE_TEMP_AGE: Duration = Duration::from_secs(60 * 60);

pub struct Library {
    home: PathBuf,
    data: PathBuf,
    trash: Arc<dyn Trasher>,
}

impl Library {
    /// `home` holds the agents' skill folders. `data` is this app's own folder.
    pub fn new(home: PathBuf, data: PathBuf) -> Self {
        let lib = Self {
            home,
            data,
            trash: Arc::new(SystemTrash),
        };
        lib.clean_up_after_a_crash();
        lib
    }

    #[cfg(test)]
    pub(crate) fn with_trasher(home: PathBuf, data: PathBuf, trash: Arc<dyn Trasher>) -> Self {
        let lib = Self { home, data, trash };
        lib.clean_up_after_a_crash();
        lib
    }

    pub fn folders(&self) -> Vec<AgentFolder> {
        AGENTS
            .into_iter()
            .map(|agent| {
                let path = self.agent_dir(agent);
                let exists = path.is_dir();
                AgentFolder {
                    agent,
                    path: path.to_string_lossy().into_owned(),
                    exists,
                }
            })
            .collect()
    }

    pub fn settings(&self) -> Settings {
        read_settings(&self.data)
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        write_settings(&self.data, settings)
    }

    pub fn list(&self) -> Result<Vec<InstalledSkill>> {
        let manifest = read_manifest(&self.data);
        let mut grouped: BTreeMap<String, InstalledSkill> = BTreeMap::new();

        for agent in AGENTS {
            let dir = self.agent_dir(agent);
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(_) => continue,
            };

            for entry in entries.flatten() {
                let folder = entry.file_name().to_string_lossy().into_owned();
                if folder.starts_with('.') {
                    continue;
                }
                let path = entry.path();
                let Ok(symlink_meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                let link_target = if symlink_meta.file_type().is_symlink() {
                    let Ok(target_meta) = fs::metadata(&path) else {
                        continue;
                    };
                    if !target_meta.is_dir() {
                        continue;
                    }
                    let resolved = dunce::canonicalize(&path)
                        .or_else(|_| fs::read_link(&path))
                        .map(|p| p.to_string_lossy().into_owned())
                        .ok();
                    Some(resolved.unwrap_or_default())
                } else if symlink_meta.is_dir() {
                    None
                } else {
                    continue;
                };

                let skill_md_path = path.join("SKILL.md");
                let Ok(skill_md_bytes) = fs::read(&skill_md_path) else {
                    continue;
                };

                let id = skill_id(&folder, &skill_md_bytes);
                let path_str = path.to_string_lossy().into_owned();

                let manifest_match = manifest
                    .entries
                    .get(&path_str)
                    .filter(|entry| entry.skill_md_hash == sha256_hex(&skill_md_bytes))
                    .cloned();

                let placement = Placement {
                    agent,
                    path: path_str,
                    link_target,
                };

                match grouped.get_mut(&id) {
                    Some(existing) => {
                        existing.placements.push(placement);
                        if let Some(m) = manifest_match {
                            let replace_origin =
                                existing.installed_at.is_none_or(|ts| m.installed_at > ts);
                            if replace_origin {
                                existing.origin = Some(m.origin);
                                existing.installed_at = Some(m.installed_at);
                            }
                        }
                    }
                    None => {
                        let text = String::from_utf8_lossy(&skill_md_bytes);
                        let (front, _) = split_frontmatter(&text);
                        let name = front.name.unwrap_or_else(|| folder.clone());
                        let description = front.description.unwrap_or_default();
                        grouped.insert(
                            id.clone(),
                            InstalledSkill {
                                id,
                                folder,
                                name,
                                description,
                                placements: vec![placement],
                                origin: manifest_match.as_ref().map(|m| m.origin.clone()),
                                installed_at: manifest_match.as_ref().map(|m| m.installed_at),
                            },
                        );
                    }
                }
            }
        }

        let mut skills: Vec<InstalledSkill> = grouped.into_values().collect();

        skills.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.folder.cmp(&b.folder))
                .then_with(|| a.id.cmp(&b.id))
        });

        Ok(skills)
    }

    pub fn read(&self, id: &str) -> Result<InstalledDetail> {
        let skill = self
            .list()?
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| SkillError::NotFound("That skill is not installed.".into()))?;

        let first = skill
            .placements
            .first()
            .ok_or_else(|| SkillError::NotFound("That skill is not installed.".into()))?;
        let root = Path::new(&first.path);
        let skill_md_path = root.join("SKILL.md");
        let bytes = fs::read(&skill_md_path).map_err(|err| {
            SkillError::Disk(format!(
                "Could not read '{}': {err}",
                skill_md_path.display()
            ))
        })?;
        let text = String::from_utf8_lossy(&bytes);
        let (_, body) = split_frontmatter(&text);
        let readme = body.to_owned();

        let files = collect_skill_files(root)?;

        Ok(InstalledDetail {
            skill,
            readme,
            files,
        })
    }

    pub fn install(
        &self,
        origin: &SkillRef,
        package: &SkillPackage,
        replace: bool,
    ) -> Result<InstalledSkill> {
        self.install_for(&self.settings().install_to, origin, package, replace)
    }

    pub fn install_for(
        &self,
        tools: &[Tool],
        origin: &SkillRef,
        package: &SkillPackage,
        replace: bool,
    ) -> Result<InstalledSkill> {
        if tools.is_empty() {
            return Err(SkillError::Other(
                "Choose at least one folder to install skills into.".into(),
            ));
        }
        let _lock = self.lock(LOCK_PATIENCE)?;
        let package = &without_plugin(package);
        let skill_md_bytes = validate_package(package)?;
        let text = String::from_utf8_lossy(skill_md_bytes);
        let (front, _) = split_frontmatter(&text);
        // A skill at the root of a repository has "." for a slug, so use the repository's name.
        let repo = origin.source.split('#').next().unwrap_or_default();
        let slug = if origin.slug == "." {
            repo
        } else {
            &origin.slug
        };
        let folder = folder_name(front.name.as_deref(), slug)?;
        let pkg_hash = package_content_hash(package);

        let mut manifest = read_manifest(&self.data);

        let mut plans = Vec::with_capacity(tools.len());
        let mut planned_dirs = HashSet::new();
        let mut conflicts = Vec::new();
        for &agent in tools.iter().flat_map(|tool| tool.folders()) {
            let agent_dir = self.agent_dir(agent);
            check_agent_dir(&agent_dir)?;
            // Two tools can share a folder, and people link one skills folder to another.
            // Install there once.
            if !planned_dirs.insert(real_place(&agent_dir)) {
                continue;
            }
            let dest = safe_child_path(&agent_dir, &folder)?;
            let existing = inspect_destination(&dest)?;

            let action = match existing {
                None => PlannedAction::Write(None),
                Some(kind) => {
                    let dest_hash = dir_content_hash(&dest);
                    if dest_hash.as_deref() == Some(pkg_hash.as_str()) {
                        PlannedAction::KeepExisting
                    } else {
                        let dest_str = dest.to_string_lossy().into_owned();
                        let entry = manifest.entries.get(&dest_str);
                        let is_our_origin = kind == ExistingKind::Directory
                            && entry.is_some_and(|e| e.origin == *origin);
                        let same_origin_unedited = is_our_origin
                            && entry.is_some_and(|e| {
                                dest_hash.as_deref() == Some(e.content_hash.as_str())
                            });

                        if same_origin_unedited && !package.complete {
                            // What is there may be complete, so it is worth more than this copy.
                            continue;
                        }
                        if !same_origin_unedited && !replace {
                            conflicts.push((dest.clone(), kind, is_our_origin));
                        }
                        PlannedAction::Write(Some(kind))
                    }
                }
            };

            plans.push(InstallPlan {
                agent_dir,
                dest,
                action,
            });
        }

        if !conflicts.is_empty() {
            return Err(SkillError::Conflict(conflict_message(
                &folder, &conflicts, &plans,
            )));
        }

        let mut staged = Vec::with_capacity(plans.len());
        let mut created_dirs = Vec::new();
        for plan in plans {
            match plan.action {
                PlannedAction::KeepExisting => staged.push((plan, StagedAction::KeepExisting)),
                PlannedAction::Write(existing) => {
                    let existed_before = plan.agent_dir.exists();
                    match stage_package(&plan.agent_dir, package) {
                        Ok(temp_dir) => {
                            if !existed_before {
                                created_dirs.push(plan.agent_dir.clone());
                            }
                            staged.push((plan, StagedAction::Swap { existing, temp_dir }));
                        }
                        Err(err) => {
                            drop(staged);
                            for dir in created_dirs.iter().rev() {
                                let _ = fs::remove_dir(dir);
                            }
                            return Err(err);
                        }
                    }
                }
            }
        }

        let mut kept = Vec::new();
        let mut swaps: Vec<Swap> = Vec::new();
        let mut staged = staged.into_iter();
        while let Some((plan, action)) = staged.next() {
            match action {
                StagedAction::KeepExisting => kept.push(plan.dest),
                StagedAction::Swap { existing, temp_dir } => {
                    match Swap::start(plan.dest, existing, temp_dir) {
                        Ok(swap) => swaps.push(swap),
                        Err(err) => {
                            // Temporary folders still waiting would keep the new folders from going.
                            drop(staged);
                            return Err(undo_install(err, swaps, &created_dirs));
                        }
                    }
                }
            }
        }

        let before = manifest.clone();
        let entry = ManifestEntry {
            origin: origin.clone(),
            installed_at: unix_seconds(),
            skill_md_hash: sha256_hex(skill_md_bytes),
            content_hash: pkg_hash,
        };
        for dest in kept.iter().chain(swaps.iter().map(|swap| &swap.dest)) {
            manifest.insert(dest, entry.clone());
        }
        if let Err(err) = write_manifest(&self.data, &manifest) {
            return Err(undo_install(err, swaps, &created_dirs));
        }

        // Everything is in place, so the old skills can go. What is in the Trash cannot be put back
        // on every system, so this comes last, and links go after the folders, which can fail.
        let (folders, links): (Vec<_>, Vec<_>) =
            swaps.into_iter().partition(|swap| swap.replaces_folder());
        let mut folders = folders.into_iter();
        let mut replaced: Vec<PathBuf> = Vec::new();
        while let Some(swap) = folders.next() {
            if let Err(err) = swap.trash_old(self.trash.as_ref()) {
                let rest = folders.chain(links).collect();
                let mut err = undo_install(err, rest, &created_dirs);
                let mut manifest = before;
                for dest in &replaced {
                    manifest.insert(dest, entry.clone());
                    err = add_note(err, &format!("{} was already replaced.", dest.display()));
                }
                let _ = write_manifest(&self.data, &manifest);
                return Err(err);
            }
            replaced.push(swap.dest);
        }
        for swap in links {
            swap.unlink_old();
        }

        let id = skill_id(&folder, skill_md_bytes);
        let skills = self.list()?;
        let installed = skills
            .iter()
            .find(|skill| skill.id == id)
            // Every copy was already there and better than this download.
            .or_else(|| {
                skills
                    .iter()
                    .find(|skill| skill.origin.as_ref() == Some(origin))
            });
        installed.cloned().ok_or_else(|| {
            SkillError::Disk(format!(
                "{folder} was removed while it was being installed."
            ))
        })
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let _lock = self.lock(LOCK_PATIENCE)?;
        let skill = self
            .list()?
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| SkillError::NotFound("That skill is not installed.".into()))?;

        let mut links = Vec::new();
        let mut dirs = Vec::new();

        for placement in &skill.placements {
            let path = PathBuf::from(&placement.path);
            let agent_dir = self.agent_dir(placement.agent);
            verify_direct_child(&agent_dir, &path)?;

            let meta = fs::symlink_metadata(&path).map_err(|err| {
                SkillError::Disk(format!("Could not inspect '{}': {err}", path.display()))
            })?;
            if meta.file_type().is_symlink() {
                links.push(path);
            } else {
                dirs.push(path);
            }
        }

        let mut removed_paths = Vec::new();

        // Two placements can be the same folder seen through a linked skills folder,
        // so one may already be gone when its turn comes.
        for path in links {
            if let Err(err) = remove_link(&path)
                && err.kind() != ErrorKind::NotFound
            {
                self.prune_manifest(&removed_paths);
                return Err(SkillError::Disk(format!(
                    "Could not unlink '{}': {err}",
                    path.display()
                )));
            }
            removed_paths.push(path);
        }

        for path in dirs {
            if inspect_destination(&path)?.is_some()
                && let Err(err) = self.trash.trash(&path)
            {
                self.prune_manifest(&removed_paths);
                return Err(err);
            }
            removed_paths.push(path);
        }

        let mut manifest = read_manifest(&self.data);
        for path in &removed_paths {
            manifest
                .entries
                .remove(&path.to_string_lossy().into_owned());
        }
        write_manifest(&self.data, &manifest)
    }

    fn prune_manifest(&self, removed: &[PathBuf]) {
        if removed.is_empty() {
            return;
        }
        let mut manifest = read_manifest(&self.data);
        for path in removed {
            manifest
                .entries
                .remove(&path.to_string_lossy().into_owned());
        }
        let _ = write_manifest(&self.data, &manifest);
    }

    /// Keeps other copies of the app from touching skills while this one does, until the file is
    /// dropped. Some disks cannot lock files, and that is no reason to stop working.
    fn lock(&self, patience: Duration) -> Result<Option<fs::File>> {
        let file =
            fs::create_dir_all(&self.data).and_then(|()| fs::File::create(self.data.join("lock")));
        let Ok(file) = file else {
            return Ok(None);
        };
        let started = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Some(file)),
                Err(TryLockError::Error(_)) => return Ok(None),
                Err(TryLockError::WouldBlock) if started.elapsed() < patience => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(TryLockError::WouldBlock) => {
                    return Err(SkillError::Disk(
                        "Another copy of the app is busy with your skills. Try again in a moment."
                            .into(),
                    ));
                }
            }
        }
    }

    fn clean_up_after_a_crash(&self) {
        // What a running install put aside is not left over. The next start can look again.
        let Ok(_lock) = self.lock(Duration::ZERO) else {
            return;
        };
        let now = SystemTime::now();
        for agent in AGENTS {
            let dir = self.agent_dir(agent);
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let file_name = entry.file_name();
                let Some(name) = file_name.to_str() else {
                    continue;
                };
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if let Some(skill) = name.strip_prefix(ASIDE_PREFIX) {
                    self.rescue_old_skill(&path, &meta, &dir.join(skill));
                } else if name.starts_with(TEMP_PREFIX)
                    && meta.is_dir()
                    && meta.modified().is_ok_and(|at| {
                        now.duration_since(at).is_ok_and(|age| age > STALE_TEMP_AGE)
                    })
                {
                    let _ = fs::remove_dir_all(&path);
                }
            }
        }
    }

    /// Finishes a replacement that was cut off: the old skill goes back to its place, or to the
    /// Trash if the new one is already there.
    fn rescue_old_skill(&self, aside: &Path, meta: &fs::Metadata, place: &Path) {
        let _ = match inspect_destination(place) {
            Ok(None) => rename(aside, place).map_err(|err| SkillError::Disk(err.to_string())),
            Ok(Some(_)) if meta.file_type().is_symlink() => {
                remove_link(aside).map_err(|err| SkillError::Disk(err.to_string()))
            }
            Ok(Some(_)) => self.trash_visibly(aside, place),
            Err(err) => Err(err),
        };
    }

    /// Names that start with a dot are hidden in the Trash too, where nobody would find them.
    fn trash_visibly(&self, aside: &Path, place: &Path) -> Result<()> {
        let mut visible = place.as_os_str().to_owned();
        visible.push("-old");
        while fs::symlink_metadata(&visible).is_ok() {
            visible.push("-old");
        }
        let visible = Path::new(&visible);
        rename(aside, visible).map_err(|err| SkillError::Disk(err.to_string()))?;
        self.trash.trash(visible).inspect_err(|_| {
            // The next start tries again.
            let _ = rename(visible, aside);
        })
    }

    fn agent_dir(&self, agent: Agent) -> PathBuf {
        match agent {
            Agent::Claude => self.home.join(".claude").join("skills"),
            Agent::Codex => self.home.join(".codex").join("skills"),
            Agent::Antigravity => self.home.join(".gemini").join("config").join("skills"),
            Agent::Shared => self.home.join(".agents").join("skills"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExistingKind {
    Symlink,
    Directory,
    Other,
}

enum PlannedAction {
    KeepExisting,
    Write(Option<ExistingKind>),
}

enum StagedAction {
    KeepExisting,
    Swap {
        existing: Option<ExistingKind>,
        temp_dir: TempDir,
    },
}

struct InstallPlan {
    agent_dir: PathBuf,
    dest: PathBuf,
    action: PlannedAction,
}

/// One folder where the new skill took its place, and what was there before.
struct Swap {
    dest: PathBuf,
    /// Where the new skill was prepared. Deleted with everything in it when this is dropped.
    temp_dir: TempDir,
    old: Option<(PathBuf, ExistingKind)>,
}

impl Swap {
    /// Moves the old skill aside and the new one in. Changes nothing when it fails.
    fn start(dest: PathBuf, existing: Option<ExistingKind>, temp_dir: TempDir) -> Result<Self> {
        let old = match existing {
            None => None,
            Some(kind) => {
                let aside = aside_path(&dest)?;
                if inspect_destination(&aside)?.is_some() {
                    return Err(SkillError::Disk(format!(
                        "An older copy of this skill is still in '{}'. Move it away and try again.",
                        aside.display()
                    )));
                }
                rename(&dest, &aside).map_err(|err| {
                    SkillError::Disk(format!("Could not replace '{}': {err}", dest.display()))
                })?;
                Some((aside, kind))
            }
        };
        let swap = Self {
            dest,
            temp_dir,
            old,
        };
        if let Err(err) = rename(swap.temp_dir.path(), &swap.dest) {
            let err = SkillError::Disk(format!(
                "Could not move the new skill into '{}': {err}.",
                swap.dest.display()
            ));
            return Err(match swap.put_old_back() {
                Ok(()) => err,
                Err(note) => add_note(err, &note),
            });
        }
        Ok(swap)
    }

    fn replaces_folder(&self) -> bool {
        self.old
            .as_ref()
            .is_some_and(|(_, kind)| *kind != ExistingKind::Symlink)
    }

    /// Puts everything back as it was. An error says where the old skill is.
    fn undo(&self) -> std::result::Result<(), String> {
        if rename(&self.dest, self.temp_dir.path()).is_err() {
            // Only the new skill is there, and the old one needs the place.
            let _ = fs::remove_dir_all(&self.dest);
        }
        self.put_old_back()
    }

    fn put_old_back(&self) -> std::result::Result<(), String> {
        let Some((aside, _)) = &self.old else {
            return Ok(());
        };
        rename(aside, &self.dest).map_err(|err| {
            format!(
                "The previous skill could not be put back ({err}). It is in '{}'.",
                aside.display()
            )
        })
    }

    /// The Trash remembers where a folder was, so the old skill goes there from its own place.
    /// When that fails, everything is as it was before.
    fn trash_old(&self, trash: &dyn Trasher) -> Result<()> {
        self.undo().map_err(SkillError::Disk)?;
        if !self.temp_dir.path().join("SKILL.md").is_file() {
            // Undoing had to delete the new skill, so there is nothing to replace the old one with.
            return Err(SkillError::Disk(format!(
                "Could not replace '{}', because another program is using it.",
                self.dest.display()
            )));
        }
        trash.trash(&self.dest)?;
        rename(self.temp_dir.path(), &self.dest).map_err(|err| {
            SkillError::Disk(format!(
                "Could not move the new skill into '{}': {err}. The previous skill is in the Trash.",
                self.dest.display()
            ))
        })
    }

    fn unlink_old(&self) {
        if let Some((aside, ExistingKind::Symlink)) = &self.old {
            let _ = remove_link(aside);
        }
    }
}

/// Undoes what an install did so far and returns `err`, with a note about anything that could
/// not be put back.
fn undo_install(mut err: SkillError, swaps: Vec<Swap>, created_dirs: &[PathBuf]) -> SkillError {
    for swap in swaps.iter().rev() {
        if let Err(note) = swap.undo() {
            err = add_note(err, &note);
        }
    }
    // The temporary folders have to go before the folders they are in.
    drop(swaps);
    for dir in created_dirs.iter().rev() {
        let _ = fs::remove_dir(dir);
    }
    err
}

fn add_note(err: SkillError, note: &str) -> SkillError {
    match err {
        SkillError::Disk(message) => SkillError::Disk(format!("{message} {note}")),
        other => other,
    }
}

fn aside_path(dest: &Path) -> Result<PathBuf> {
    let name = dest
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| SkillError::Unsafe(format!("Invalid skill path '{}'.", dest.display())))?;
    Ok(dest.with_file_name(format!("{ASIDE_PREFIX}{name}")))
}

/// Virus scanners on Windows hold on to new files for a moment, so there it tries a few times.
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    const SHARING_VIOLATION: i32 = 32;
    let is_held = |err: &std::io::Error| {
        cfg!(windows)
            && (err.kind() == ErrorKind::PermissionDenied
                || err.raw_os_error() == Some(SHARING_VIOLATION))
    };
    for _ in 0..10 {
        match fs::rename(from, to) {
            Err(err) if is_held(&err) => {
                std::thread::sleep(Duration::from_millis(100));
            }
            done => return done,
        }
    }
    fs::rename(from, to)
}

/// Removes a link and leaves what it points to alone.
fn remove_link(link: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt;
        if fs::symlink_metadata(link)?.file_type().is_symlink_dir() {
            return fs::remove_dir(link);
        }
    }
    fs::remove_file(link)
}

/// Where a folder really is, with links resolved, also when it does not exist yet.
fn real_place(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|existing| {
            let real = dunce::canonicalize(existing).ok()?;
            Some(real.join(path.strip_prefix(existing).ok()?))
        })
        .unwrap_or_else(|| path.to_path_buf())
}

fn check_agent_dir(agent_dir: &Path) -> Result<()> {
    if let Ok(meta) = fs::symlink_metadata(agent_dir)
        && meta.file_type().is_symlink()
        && fs::metadata(agent_dir).is_err()
    {
        return Err(SkillError::Disk(format!(
            "{} is a link to a folder that does not exist.",
            agent_dir.display()
        )));
    }
    Ok(())
}

/// Says what replacing would do to each folder in `conflicts`: where it is, what it is,
/// and whether it came from the same source as the download.
fn conflict_message(
    folder: &str,
    conflicts: &[(PathBuf, ExistingKind, bool)],
    plans: &[InstallPlan],
) -> String {
    let real = |path: &Path| dunce::canonicalize(path).ok();
    let mut messages: Vec<String> = Vec::new();
    for (dest, kind, is_our_origin) in conflicts {
        let message = match kind {
            ExistingKind::Symlink => {
                let target = real(dest)
                    .or_else(|| fs::read_link(dest).ok())
                    .unwrap_or_default();
                let is_original = |path: &Path| path != dest && real(path) == Some(target.clone());
                if conflicts.iter().any(|(path, ..)| is_original(path)) {
                    // The message about the original covers both.
                    continue;
                }
                let target_name = target.display();
                if plans.iter().any(|plan| is_original(&plan.dest)) {
                    format!(
                        "{folder} is a link to {target_name}. Both are replaced, and the original moves to the Trash."
                    )
                } else {
                    format!(
                        "{folder} is a link to {target_name}. Only the link is replaced. The original files stay where they are."
                    )
                }
            }
            ExistingKind::Directory if *is_our_origin => format!(
                "You changed files in {folder} after installing it. Your version will move to the Trash."
            ),
            ExistingKind::Directory | ExistingKind::Other => format!(
                "You already have a different skill in a folder named {folder}. It will move to the Trash."
            ),
        };
        if !messages.contains(&message) {
            messages.push(message);
        }
    }
    messages.join(" ")
}

fn inspect_destination(dest: &Path) -> Result<Option<ExistingKind>> {
    match fs::symlink_metadata(dest) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                Ok(Some(ExistingKind::Symlink))
            } else if meta.is_dir() {
                Ok(Some(ExistingKind::Directory))
            } else {
                Ok(Some(ExistingKind::Other))
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(SkillError::Disk(format!(
            "Could not check '{}': {err}",
            dest.display()
        ))),
    }
}

/// Claude Code loads a skill's folder as a plugin when it has one of these in it, and runs the
/// hooks that come with it. People and agents asked for a skill, so that part stays out.
fn without_plugin(package: &SkillPackage) -> SkillPackage {
    let is_plugin = |path: &str| {
        path.split('/')
            .any(|part| part.to_lowercase() == ".claude-plugin")
    };
    SkillPackage {
        files: package
            .files
            .iter()
            .filter(|file| !is_plugin(&file.path))
            .cloned()
            .collect(),
        complete: package.complete,
    }
}

fn stage_package(agent_dir: &Path, package: &SkillPackage) -> Result<TempDir> {
    fs::create_dir_all(agent_dir).map_err(|err| {
        SkillError::Disk(format!(
            "Could not create skills folder '{}': {err}",
            agent_dir.display()
        ))
    })?;

    let temp_dir = tempfile::Builder::new()
        .prefix(TEMP_PREFIX)
        .tempdir_in(agent_dir)
        .map_err(|err| {
            SkillError::Disk(format!(
                "Could not create temporary folder in '{}': {err}",
                agent_dir.display()
            ))
        })?;

    set_mode(temp_dir.path(), 0o755)?;

    for file in &package.files {
        let target = temp_dir.path().join(&file.path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                SkillError::Disk(format!(
                    "Could not create folder for '{}': {err}",
                    shown(&file.path)
                ))
            })?;
        }
        // Some disks treat different names as one file, and then a later file must not replace
        // an earlier one.
        fs::File::create_new(&target)
            .and_then(|mut new| new.write_all(&file.bytes))
            .map_err(|err| {
                SkillError::Disk(format!("Could not write '{}': {err}", shown(&file.path)))
            })?;
        let mode = if file.executable { 0o755 } else { 0o644 };
        set_mode(&target, mode)?;
    }

    Ok(temp_dir)
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|err| {
        SkillError::Disk(format!(
            "Could not set permissions on '{}': {err}",
            path.display()
        ))
    })
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn is_executable(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_meta: &fs::Metadata) -> bool {
    false
}

fn collect_skill_files(root: &Path) -> Result<Vec<FileInfo>> {
    let mut files = Vec::new();
    walk_dir_files(root, "", &mut files)?;
    files.sort_by(|a, b| {
        let a_root = a.path == "SKILL.md";
        let b_root = b.path == "SKILL.md";
        b_root.cmp(&a_root).then_with(|| a.path.cmp(&b.path))
    });
    Ok(files)
}

fn walk_dir_files(dir: &Path, prefix: &str, out: &mut Vec<FileInfo>) -> Result<()> {
    if out.len() >= MAX_FILES {
        return Ok(());
    }

    let entries = fs::read_dir(dir).map_err(|err| {
        SkillError::Disk(format!("Could not read folder '{}': {err}", dir.display()))
    })?;

    let mut child_files = Vec::new();
    let mut child_dirs = Vec::new();

    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if file_type.is_file() {
            child_files.push((rel, entry.path()));
        } else if file_type.is_dir() {
            child_dirs.push((rel, entry.path()));
        }
    }

    child_files.sort_by(|a, b| {
        let a_root = a.0 == "SKILL.md";
        let b_root = b.0 == "SKILL.md";
        b_root.cmp(&a_root).then_with(|| a.0.cmp(&b.0))
    });
    child_dirs.sort_by(|a, b| a.0.cmp(&b.0));

    for (rel, path) in child_files {
        if out.len() >= MAX_FILES {
            return Ok(());
        }
        if let Ok(meta) = fs::symlink_metadata(&path) {
            out.push(FileInfo {
                path: rel,
                size: Some(meta.len()),
                executable: is_executable(&meta),
            });
        }
    }

    for (rel, path) in child_dirs {
        if out.len() >= MAX_FILES {
            return Ok(());
        }
        let _ = walk_dir_files(&path, &rel, out);
    }

    Ok(())
}
