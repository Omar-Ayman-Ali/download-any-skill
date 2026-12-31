import type { Agent, Registry, SkillRef, Tool } from "./types";

const compact = new Intl.NumberFormat("en", { notation: "compact", maximumFractionDigits: 1 });

export const formatCount = (count: number) => compact.format(count);

export function formatSize(bytes: number): string {
  if (bytes < 1000) return `${bytes} B`;
  if (bytes < 1_000_000) return `${(bytes / 1000).toFixed(1)} kB`;
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}

export const refKey = (skill: SkillRef) => `${skill.registry}:${skill.source}/${skill.slug}`;

export const registryName: Record<Registry, string> = {
  skillsSh: "skills.sh",
  clawHub: "ClawHub",
  github: "GitHub",
};

/** In the order they are shown. */
export const agents: Agent[] = ["claude", "codex", "antigravity", "shared"];
export const tools: Tool[] = ["claude", "codex", "antigravity", "t3Code", "shared"];

export const toolName: Record<Tool, string> = {
  claude: "Claude Code",
  codex: "Codex",
  antigravity: "Antigravity",
  t3Code: "T3 Code",
  shared: "Shared",
};

/** Where each tool finds skills. Same as `Tool::folders` in skill-types. */
export const toolFolders: Record<Tool, Agent[]> = {
  claude: ["claude"],
  codex: ["codex"],
  antigravity: ["antigravity"],
  t3Code: ["claude", "codex", "antigravity"],
  shared: ["shared"],
};
