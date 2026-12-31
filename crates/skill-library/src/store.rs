use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use skill_types::{Result, Settings, SkillError, SkillPackage, SkillRef, Tool};
use tempfile::NamedTempFile;

use crate::validate::{MAX_FILES, MAX_TOTAL_BYTES};

const SETTINGS_FILE: &str = "settings.json";
const MANIFEST_FILE: &str = "installed.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Manifest {
    #[serde(default)]
    pub(crate) entries: BTreeMap<String, ManifestEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ManifestEntry {
    pub(crate) origin: SkillRef,
    pub(crate) installed_at: u64,
    /// Tells whether the folder still holds this skill.
    pub(crate) skill_md_hash: String,
    /// Tells whether anything in it was changed, so replacing it would lose work.
    pub(crate) content_hash: String,
}

pub(crate) trait Trasher: Send + Sync {
    fn trash(&self, path: &Path) -> Result<()>;
    /// Puts back what was last trashed from `path`.
    fn restore(&self, path: &Path) -> Result<()>;
}

pub(crate) struct SystemTrash;

impl Trasher for SystemTrash {
    fn trash(&self, path: &Path) -> Result<()> {
        trash::delete(path).map_err(|err| {
            SkillError::Disk(format!(
                "Could not move '{}' to the Trash: {err}",
                path.display()
            ))
        })
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn restore(&self, path: &Path) -> Result<()> {
        // The Trash records where a folder really was, with links in its parents resolved.
        let real = match (path.parent().map(fs::canonicalize), path.file_name()) {
            (Some(Ok(parent)), Some(name)) => parent.join(name),
            _ => path.to_path_buf(),
        };
        let items = trash::os_limited::list().map_err(|err| {
            SkillError::Disk(format!("Could not inspect the Trash to restore: {err}"))
        })?;
        let item = items
            .into_iter()
            .filter(|item| item.original_path() == real)
            .max_by_key(|item| item.time_deleted)
            .ok_or_else(|| {
                SkillError::Disk(format!(
                    "Could not find '{}' in the Trash to restore.",
                    path.display()
                ))
            })?;
        trash::os_limited::restore_all([item]).map_err(|err| {
            SkillError::Disk(format!(
                "Could not restore '{}' from the Trash: {err}",
                path.display()
            ))
        })
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    fn restore(&self, path: &Path) -> Result<()> {
        Err(SkillError::Disk(format!(
            "Could not automatically restore '{}' from the Trash.",
            path.display()
        )))
    }
}

/// Python writes these when a skill's scripts run. They are not the user's changes.
const IGNORED_DIR: &str = "__pycache__";

fn update_file_hash(hasher: &mut Sha256, rel: &str, bytes: &[u8]) {
    hasher.update((rel.len() as u64).to_le_bytes());
    hasher.update(rel.as_bytes());
    hasher.update((bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

pub(crate) fn package_content_hash(package: &SkillPackage) -> String {
    let mut files: Vec<(&str, &[u8])> = package
        .files
        .iter()
        .filter(|f| !f.path.split('/').any(|part| part == IGNORED_DIR))
        .map(|f| (f.path.as_str(), f.bytes.as_slice()))
        .collect();
    files.sort_by(|a, b| a.0.cmp(b.0));

    let mut hasher = Sha256::new();
    for (rel, bytes) in files {
        update_file_hash(&mut hasher, rel, bytes);
    }
    encode_hex(&hasher.finalize())
}

pub(crate) fn dir_content_hash(root: &Path) -> Option<String> {
    if !fs::metadata(root).is_ok_and(|m| m.is_dir()) {
        return None;
    }

    let mut files = Vec::new();
    let mut total_bytes: u64 = 0;
    let mut stack = vec![(root.to_path_buf(), String::new())];

    while let Some((dir, prefix)) = stack.pop() {
        for entry in fs::read_dir(&dir).ok()? {
            let entry = entry.ok()?;
            let file_type = entry.file_type().ok()?;
            if file_type.is_symlink() {
                return None;
            }
            let name = entry.file_name().to_str()?.to_owned();
            if file_type.is_dir() && name == IGNORED_DIR {
                continue;
            }
            let rel = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            if file_type.is_dir() {
                stack.push((entry.path(), rel));
            } else if file_type.is_file() {
                if files.len() >= MAX_FILES {
                    return None;
                }
                let meta = fs::symlink_metadata(entry.path()).ok()?;
                total_bytes = total_bytes.saturating_add(meta.len());
                if total_bytes > MAX_TOTAL_BYTES {
                    return None;
                }
                files.push((rel, entry.path()));
            } else {
                return None;
            }
        }
    }

    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut hasher = Sha256::new();
    for (rel, path) in files {
        let bytes = fs::read(&path).ok()?;
        update_file_hash(&mut hasher, &rel, &bytes);
    }
    Some(encode_hex(&hasher.finalize()))
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    encode_hex(&Sha256::digest(bytes))
}

pub(crate) fn skill_id(folder: &str, skill_md_bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(folder.as_bytes());
    hasher.update([0u8]);
    hasher.update(skill_md_bytes);
    encode_hex(&hasher.finalize())
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub(crate) fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(crate) fn dedupe_tools(tools: &[Tool]) -> Vec<Tool> {
    let mut out = Vec::with_capacity(tools.len());
    for &tool in tools {
        if !out.contains(&tool) {
            out.push(tool);
        }
    }
    out
}

pub(crate) fn read_settings(data: &Path) -> Settings {
    let path = data.join(SETTINGS_FILE);
    let Ok(bytes) = fs::read(&path) else {
        return Settings::default();
    };
    let Ok(mut settings) = serde_json::from_slice::<Settings>(&bytes) else {
        return Settings::default();
    };
    settings.install_to = dedupe_tools(&settings.install_to);
    if settings.install_to.is_empty() {
        return Settings::default();
    }
    settings
}

pub(crate) fn write_settings(data: &Path, settings: &Settings) -> Result<()> {
    let install_to = dedupe_tools(&settings.install_to);
    if install_to.is_empty() {
        return Err(SkillError::Other(
            "Choose at least one folder to install skills into.".into(),
        ));
    }
    let clean = Settings {
        install_to,
        theme: settings.theme,
    };
    let bytes = serde_json::to_vec_pretty(&clean)
        .map_err(|err| SkillError::Other(format!("Could not encode settings: {err}")))?;
    write_atomic(&data.join(SETTINGS_FILE), &bytes)
}

#[derive(Deserialize)]
struct RawManifest {
    #[serde(default)]
    entries: BTreeMap<String, serde_json::Value>,
}

pub(crate) fn read_manifest(data: &Path) -> Manifest {
    let path = data.join(MANIFEST_FILE);
    let Ok(bytes) = fs::read(&path) else {
        return Manifest::default();
    };
    let Ok(raw) = serde_json::from_slice::<RawManifest>(&bytes) else {
        return Manifest::default();
    };
    let entries = raw
        .entries
        .into_iter()
        .filter_map(|(path, value)| {
            serde_json::from_value::<ManifestEntry>(value)
                .ok()
                .map(|entry| (path, entry))
        })
        .collect();
    Manifest { entries }
}

pub(crate) fn write_manifest(data: &Path, manifest: &Manifest) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(manifest)
        .map_err(|err| SkillError::Other(format!("Could not encode install manifest: {err}")))?;
    write_atomic(&data.join(MANIFEST_FILE), &bytes)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or_else(|| {
        SkillError::Disk(format!(
            "Cannot write '{}' without a parent folder.",
            path.display()
        ))
    })?;
    fs::create_dir_all(parent).map_err(|err| {
        SkillError::Disk(format!(
            "Could not create folder '{}': {err}",
            parent.display()
        ))
    })?;

    let mut tmp = NamedTempFile::new_in(parent).map_err(|err| {
        SkillError::Disk(format!(
            "Could not create a temporary file in '{}': {err}",
            parent.display()
        ))
    })?;
    tmp.write_all(bytes).map_err(|err| {
        SkillError::Disk(format!(
            "Could not write temporary file for '{}': {err}",
            path.display()
        ))
    })?;
    tmp.flush().map_err(|err| {
        SkillError::Disk(format!(
            "Could not flush temporary file for '{}': {err}",
            path.display()
        ))
    })?;
    let _ = tmp.as_file().sync_all();

    tmp.persist(path).map_err(|err| {
        SkillError::Disk(format!(
            "Could not save '{}': {}",
            path.display(),
            err.error
        ))
    })?;
    Ok(())
}
