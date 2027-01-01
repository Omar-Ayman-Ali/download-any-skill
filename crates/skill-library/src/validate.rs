use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use skill_types::{Result, SkillError, SkillPackage};

pub(crate) const MAX_FILES: usize = 2_000;
pub(crate) const MAX_FILE_BYTES: usize = 25 * 1024 * 1024;
pub(crate) const MAX_TOTAL_BYTES: u64 = 60 * 1024 * 1024;

pub(crate) fn validate_package(package: &SkillPackage) -> Result<&[u8]> {
    if package.files.len() > MAX_FILES {
        return Err(SkillError::Unsafe(format!(
            "This skill has too many files (maximum is {MAX_FILES})."
        )));
    }

    let mut total_bytes: u64 = 0;
    let mut seen_files = HashSet::with_capacity(package.files.len());
    let mut dir_prefixes = HashSet::new();
    let mut skill_md: Option<&[u8]> = None;

    for file in &package.files {
        if file.bytes.len() > MAX_FILE_BYTES {
            return Err(SkillError::Unsafe(format!(
                "The file '{}' exceeds the 25 MB per-file limit.",
                shown(&file.path)
            )));
        }
        total_bytes = total_bytes.saturating_add(file.bytes.len() as u64);
        if total_bytes > MAX_TOTAL_BYTES {
            return Err(SkillError::Unsafe(
                "This skill exceeds the 60 MB total size limit.".into(),
            ));
        }

        validate_relative_path(&file.path)?;

        let lower = file.path.to_lowercase();
        if !seen_files.insert(lower.clone()) {
            return Err(SkillError::Unsafe(format!(
                "This skill contains duplicate paths for '{}'.",
                shown(&file.path)
            )));
        }
        for (idx, _) in lower.match_indices('/') {
            dir_prefixes.insert(lower[..idx].to_owned());
        }

        if file.path == "SKILL.md" {
            skill_md = Some(file.bytes.as_slice());
        }
    }

    for file in &package.files {
        let lower = file.path.to_lowercase();
        if dir_prefixes.contains(&lower) {
            return Err(SkillError::Unsafe(format!(
                "The path '{}' is used as both a file and a folder.",
                shown(&file.path)
            )));
        }
    }

    skill_md.ok_or_else(|| {
        SkillError::Unsafe("This skill is missing a SKILL.md file at its root.".into())
    })
}

/// A path from a stranger, for a message. Agents read those too, so it must not look like more
/// than a path.
pub(crate) fn shown(path: &str) -> String {
    const MAX: usize = 80;
    let mut shown: String = path
        .chars()
        .take(MAX)
        .map(|c| if c.is_control() { '\u{fffd}' } else { c })
        .collect();
    if path.chars().nth(MAX).is_some() {
        shown.push('…');
    }
    shown
}

fn validate_relative_path(path: &str) -> Result<()> {
    let shown = shown(path);
    if path.is_empty() {
        return Err(SkillError::Unsafe(
            "A file in this skill has an empty path.".into(),
        ));
    }
    if path.contains('\0') {
        return Err(SkillError::Unsafe(
            "A file path in this skill contains a NUL byte.".into(),
        ));
    }
    if path.contains('\\') {
        return Err(SkillError::Unsafe(format!(
            "The path '{shown}' contains a backslash."
        )));
    }
    if path.starts_with('/') || Path::new(path).is_absolute() {
        return Err(SkillError::Unsafe(format!(
            "The path '{shown}' must be relative, not absolute."
        )));
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(SkillError::Unsafe(format!(
            "The path '{shown}' contains a Windows drive prefix."
        )));
    }

    for segment in path.split('/') {
        if segment.is_empty() {
            return Err(SkillError::Unsafe(format!(
                "The path '{shown}' contains an empty segment."
            )));
        }
        if segment == "." || segment == ".." {
            return Err(SkillError::Unsafe(format!(
                "The path '{shown}' contains a '.' or '..' component."
            )));
        }
        if segment.eq_ignore_ascii_case(".git") {
            return Err(SkillError::Unsafe(format!(
                "The path '{shown}' contains a .git folder."
            )));
        }
        if cfg!(windows) && !is_windows_name(segment) {
            return Err(SkillError::Unsafe(format!(
                "Windows cannot store a file named '{shown}'."
            )));
        }
    }

    Ok(())
}

/// Windows reads some names as another file: `.git.` is `.git`, `SKILL.md::$DATA` is `SKILL.md`,
/// and `nul.txt` is a device. The checks above would miss those.
pub(crate) fn is_windows_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_uppercase();
    let is_port = ["COM", "LPT"].iter().any(|port| {
        stem.strip_prefix(port)
            .is_some_and(|n| n.chars().count() == 1 && n.contains(|c: char| c.is_numeric()))
    });
    !name.ends_with(['.', ' '])
        && !name.contains(|c: char| c.is_control() || "<>:\"|?*".contains(c))
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !is_port
}

fn sanitize_folder_name(raw: &str) -> Option<String> {
    let lowered = raw.to_lowercase();
    let mut sanitized = String::with_capacity(lowered.len());
    let mut in_dash = false;
    for ch in lowered.chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '.' || ch == '_' {
            sanitized.push(ch);
            in_dash = false;
        } else if !in_dash {
            sanitized.push('-');
            in_dash = true;
        }
    }

    let trimmed = sanitized.trim_matches(['-', '.']);
    let capped = if trimmed.len() > 64 {
        &trimmed[..64]
    } else {
        trimmed
    };
    let final_name = capped.trim_end_matches(['-', '.']);
    if final_name.is_empty() || (cfg!(windows) && !is_windows_name(final_name)) {
        None
    } else {
        Some(final_name.to_owned())
    }
}

pub(crate) fn folder_name(front_name: Option<&str>, slug: &str) -> Result<String> {
    if let Some(clean) = front_name.and_then(sanitize_folder_name) {
        return Ok(clean);
    }
    let last_segment = slug.split('/').rev().find(|s| !s.is_empty()).unwrap_or("");
    sanitize_folder_name(last_segment)
        .ok_or_else(|| SkillError::Unsafe("This skill does not have a usable folder name.".into()))
}

pub(crate) fn safe_child_path(parent: &Path, name: &str) -> Result<PathBuf> {
    if name.is_empty()
        || name.starts_with('.')
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return Err(SkillError::Unsafe(format!(
            "Refusing to access an unsafe folder name '{name}'."
        )));
    }
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => {
            return Err(SkillError::Unsafe(format!(
                "Refusing to access an unsafe folder name '{name}'."
            )));
        }
    }
    let child = parent.join(name);
    if child.parent() != Some(parent) {
        return Err(SkillError::Unsafe(format!(
            "Refusing to access '{}' outside '{}'.",
            child.display(),
            parent.display()
        )));
    }
    Ok(child)
}

pub(crate) fn verify_direct_child(agent_dir: &Path, path: &Path) -> Result<()> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| SkillError::Unsafe(format!("Invalid skill path '{}'.", path.display())))?;
    let expected = safe_child_path(agent_dir, name)?;
    if path != expected {
        return Err(SkillError::Unsafe(format!(
            "Refusing to touch '{}' outside '{}'.",
            path.display(),
            agent_dir.display()
        )));
    }
    Ok(())
}
