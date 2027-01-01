import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  AgentFolder,
  InstalledDetail,
  InstalledSkill,
  InstallReport,
  SearchResults,
  Settings,
  SkillDetail,
  SkillError,
  SkillRef,
  SkillSummary,
} from "./types";

export interface Api {
  /** `onEarly` gets what the first directory found, while the other one is still busy. */
  search(query: string, onEarly?: (found: SearchResults) => void): Promise<SearchResults>;
  popular(page: number): Promise<SkillSummary[]>;
  describe(skill: SkillRef): Promise<string | null>;
  detail(skill: SkillRef): Promise<SkillDetail>;
  /** `replace` accepts losing what is there now, `acceptRisk` a critical or unknown audit. */
  install(skill: SkillRef, options: { replace: boolean; acceptRisk: boolean }): Promise<InstallReport>;
  listInstalled(): Promise<InstalledSkill[]>;
  readInstalled(id: string): Promise<InstalledDetail>;
  removeInstalled(id: string): Promise<void>;
  folders(): Promise<AgentFolder[]>;
  getSettings(): Promise<Settings>;
  saveSettings(settings: Settings): Promise<void>;
  openUrl(url: string): Promise<void>;
}

const desktop: Api = {
  search: (query, onEarly) => invoke("search", { query, early: new Channel(onEarly) }),
  popular: (page) => invoke("popular", { page }),
  describe: (skill) => invoke("describe", { skill }),
  detail: (skill) => invoke("detail", { skill }),
  install: (skill, options) => invoke("install", { skill, ...options }),
  listInstalled: () => invoke("list_installed"),
  readInstalled: (id) => invoke("read_installed", { id }),
  removeInstalled: (id) => invoke("remove_installed", { id }),
  folders: () => invoke("folders"),
  getSettings: () => invoke("get_settings"),
  saveSettings: (settings) => invoke("save_settings", { settings }),
  openUrl: (url) => openUrl(url),
};

/** The mock lets the UI run in a plain browser and in tests. It is left out of release builds. */
export async function loadApi(): Promise<Api> {
  if (isTauri()) return desktop;
  if (import.meta.env.DEV) return (await import("./mock")).createMockApi();
  throw new Error("Download Any Skill only runs as a desktop app.");
}

export function toSkillError(error: unknown): SkillError {
  if (typeof error === "object" && error !== null && "kind" in error && "message" in error) {
    return error as SkillError;
  }
  return { kind: "other", message: error instanceof Error ? error.message : String(error) };
}
