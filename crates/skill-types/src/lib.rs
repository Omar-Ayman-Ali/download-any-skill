//! Types shared by the network crate, the disk crate and the UI.
//! `src/lib/types.ts` mirrors the serialized shapes. Change both together.

mod frontmatter;

pub use frontmatter::{Frontmatter, UNCLEAR, split_frontmatter};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Registry {
    SkillsSh,
    ClawHub,
    Github,
}

/// Identifies one skill in one registry.
///
/// `source` is `owner/repo` for GitHub-backed skills, a host name such as
/// `open.feishu.cn` for skills.sh entries served from a website, and the owner
/// handle for ClawHub. `slug` is the registry's own id for the skill, which is
/// often not the name of the folder that holds it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillRef {
    pub registry: Registry,
    pub source: String,
    pub slug: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillSummary {
    #[serde(rename = "ref")]
    pub skill: SkillRef,
    pub name: String,
    /// Missing for skills.sh results until `describe` is called.
    pub description: Option<String>,
    pub installs: Option<u64>,
    pub official: bool,
    /// The registry itself marks this skill as suspicious.
    pub flagged: bool,
    /// Page a person can open in a browser.
    pub url: String,
}

/// One registry that could not answer. The others still can.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryFailure {
    pub registry: Registry,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResults {
    pub skills: Vec<SkillSummary>,
    pub failures: Vec<RegistryFailure>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Risk {
    Safe,
    Low,
    Medium,
    /// Could be anything, so it ranks above every rating that is fine.
    Unknown,
    High,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Audit {
    /// Display name, such as "Socket" or "Snyk".
    pub provider: String,
    pub risk: Risk,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInfo {
    pub path: String,
    /// `None` when the source lists files without their sizes.
    pub size: Option<u64>,
    pub executable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillDetail {
    #[serde(flatten)]
    pub summary: SkillSummary,
    /// `SKILL.md` without its frontmatter.
    pub readme: String,
    pub files: Vec<FileInfo>,
    /// Empty when nobody has audited the skill. `None` when that could not be checked.
    pub audits: Option<Vec<Audit>>,
    /// The audits may be about other files than these, such as an older version.
    pub audits_outdated: bool,
    /// Tools the skill lets an agent use without asking.
    pub allowed_tools: Option<String>,
    /// The skill runs its own commands on agent events.
    pub hooks: bool,
    /// False when binary files could not be fetched.
    pub complete: bool,
}

/// A whole skill in memory. Paths are untrusted until `skill-library` checks them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackage {
    pub files: Vec<PackageFile>,
    pub complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageFile {
    pub path: String,
    pub bytes: Vec<u8>,
    pub executable: bool,
}

/// A skills folder, named after the agent that reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Agent {
    /// `~/.claude/skills`
    Claude,
    /// `~/.codex/skills`
    Codex,
    /// `~/.gemini/config/skills`, read by the Antigravity app, CLI and IDE
    Antigravity,
    /// `~/.agents/skills`, read by several tools
    Shared,
}

/// Something to install skills for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tool {
    Claude,
    Codex,
    Antigravity,
    /// Has no skills folder. It uses the one of the agent it runs.
    T3Code,
    Shared,
}

impl Tool {
    pub fn folders(self) -> &'static [Agent] {
        match self {
            Self::Claude => &[Agent::Claude],
            Self::Codex => &[Agent::Codex],
            Self::Antigravity => &[Agent::Antigravity],
            Self::T3Code => &[Agent::Claude, Agent::Codex, Agent::Antigravity],
            Self::Shared => &[Agent::Shared],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentFolder {
    pub agent: Agent,
    pub path: String,
    pub exists: bool,
}

/// One copy of an installed skill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Placement {
    pub agent: Agent,
    pub path: String,
    /// Set when `path` is a symlink. Removing it leaves the target alone.
    pub link_target: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledSkill {
    /// Stable for as long as the skill's folder name and `SKILL.md` do not change.
    pub id: String,
    pub folder: String,
    pub name: String,
    pub description: String,
    /// Identical copies are grouped, so there is at least one.
    pub placements: Vec<Placement>,
    /// Where this app downloaded it from. `None` when it was already here.
    pub origin: Option<SkillRef>,
    /// Unix seconds.
    pub installed_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallReport {
    pub skill: InstalledSkill,
    /// False when some files could not be downloaded and are missing.
    pub complete: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledDetail {
    #[serde(flatten)]
    pub skill: InstalledSkill,
    pub readme: String,
    pub files: Vec<FileInfo>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Never empty.
    pub install_to: Vec<Tool>,
    pub theme: Theme,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            install_to: vec![Tool::Claude],
            theme: Theme::System,
        }
    }
}

/// Every error the UI can receive. `kind` decides what the UI offers next.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "kind", content = "message", rename_all = "camelCase")]
pub enum SkillError {
    #[error("{0}")]
    Offline(String),
    #[error("{0}")]
    RateLimited(String),
    #[error("{0}")]
    NotFound(String),
    /// Installing would replace something. The message says what and where it goes,
    /// and the UI asks before going on.
    #[error("{0}")]
    Conflict(String),
    /// An audit rates the skill as critical, or the audits could not be checked.
    /// The UI asks before going on.
    #[error("{0}")]
    Risky(String),
    /// The package broke a safety rule and nothing was written.
    #[error("{0}")]
    Unsafe(String),
    #[error("{0}")]
    Disk(String),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, SkillError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_the_shapes_the_ui_expects() {
        let skill = SkillRef {
            registry: Registry::SkillsSh,
            source: "anthropics/skills".into(),
            slug: "pdf".into(),
        };
        assert_eq!(
            serde_json::to_string(&skill).unwrap(),
            r#"{"registry":"skillsSh","source":"anthropics/skills","slug":"pdf"}"#
        );
        assert_eq!(
            serde_json::to_string(&SkillError::Conflict("taken".into())).unwrap(),
            r#"{"kind":"conflict","message":"taken"}"#
        );
    }
}
