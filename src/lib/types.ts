// Mirrors crates/skill-types/src/lib.rs. Change both together.

export type Registry = "skillsSh" | "clawHub" | "github";

export interface SkillRef {
  registry: Registry;
  source: string;
  slug: string;
}

export interface SkillSummary {
  ref: SkillRef;
  name: string;
  /** Null for skills.sh results until `describe` is called. */
  description: string | null;
  installs: number | null;
  official: boolean;
  flagged: boolean;
  url: string;
}

export interface SearchResults {
  skills: SkillSummary[];
  failures: { registry: Registry; message: string }[];
}

export type Risk = "unknown" | "safe" | "low" | "medium" | "high" | "critical";

export interface Audit {
  provider: string;
  risk: Risk;
}

export interface FileInfo {
  path: string;
  /** Null when the source lists files without their sizes. */
  size: number | null;
  executable: boolean;
}

export interface SkillDetail extends SkillSummary {
  readme: string;
  files: FileInfo[];
  /** Empty when nobody has audited the skill. Null when that could not be checked. */
  audits: Audit[] | null;
  /** The audits may be about other files than these, such as an older version. */
  auditsOutdated: boolean;
  /** Tools the skill lets an agent use without asking. */
  allowedTools: string | null;
  /** The skill runs its own commands on agent events. */
  hooks: boolean;
  /** False when binary files could not be fetched. */
  complete: boolean;
}

/** A skills folder, named after the agent that reads it. */
export type Agent = "claude" | "codex" | "antigravity" | "shared";

/** Something to install skills for. */
export type Tool = Agent | "t3Code";

export interface AgentFolder {
  agent: Agent;
  path: string;
  exists: boolean;
}

export interface Placement {
  agent: Agent;
  path: string;
  /** Set when `path` is a symlink. Removing it leaves the target alone. */
  linkTarget: string | null;
}

export interface InstalledSkill {
  id: string;
  folder: string;
  name: string;
  description: string;
  placements: Placement[];
  /** Null when the skill was here before this app. */
  origin: SkillRef | null;
  /** Unix seconds. */
  installedAt: number | null;
}

export interface InstallReport {
  skill: InstalledSkill;
  /** False when some files could not be downloaded and are missing. */
  complete: boolean;
}

export interface InstalledDetail extends InstalledSkill {
  readme: string;
  files: FileInfo[];
}

export type Theme = "system" | "light" | "dark";

export interface Settings {
  /** Never empty. */
  installTo: Tool[];
  theme: Theme;
}

export interface SkillError {
  kind: "offline" | "rateLimited" | "notFound" | "conflict" | "risky" | "unsafe" | "disk" | "other";
  message: string;
}
