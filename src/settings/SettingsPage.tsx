import { ExternalLink } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import { toSkillError } from "../lib/api";
import { useApp } from "../lib/app-state";
import { toolName, tools } from "../lib/format";
import { usePillGlide } from "../lib/motion";
import type { AgentFolder, SkillError, Theme, Tool } from "../lib/types";
import { Button } from "../ui/Button";

const TOOL_HINTS: Partial<Record<Tool, string>> = {
  antigravity: "App and CLI",
  t3Code: "App and CLI",
  shared: "Read by several tools",
};

const THEMES: { value: Theme; label: string }[] = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];

const SOURCES = [
  {
    name: "skills.sh",
    description: "Public directory of agent skills with search, install counts, and security audits.",
    url: "https://skills.sh",
  },
  {
    name: "ClawHub",
    description: "Community skill registry with downloadable packages.",
    url: "https://clawhub.ai",
  },
  {
    name: "GitHub",
    description: "Direct installs from public repositories and skill folders.",
    url: "https://github.com",
  },
];

type FoldersState =
  | { status: "loading" }
  | { status: "ready"; data: AgentFolder[] }
  | { status: "error"; error: SkillError };

export function SettingsPage() {
  const { api, settings, updateSettings, notify } = useApp();
  const [foldersState, setFoldersState] = useState<FoldersState>({ status: "loading" });
  const [attempt, setAttempt] = useState(0);
  const [toggled, setToggled] = useState<Set<Tool>>(() => new Set());
  const id = useId();
  const lastToolNoteId = `${id}-last`;
  const themes = useRef<HTMLDivElement>(null);
  usePillGlide(themes, ".settings-segment-active", settings.theme);

  useEffect(() => {
    let active = true;
    setFoldersState({ status: "loading" });
    api.folders().then(
      (data) => {
        if (active) setFoldersState({ status: "ready", data });
      },
      (raw) => {
        if (active) setFoldersState({ status: "error", error: toSkillError(raw) });
      },
    );
    return () => {
      active = false;
    };
  }, [api, attempt]);

  const toggleTool = (tool: Tool) => {
    const selected = settings.installTo.includes(tool);
    if (selected && settings.installTo.length <= 1) return;
    const nextSet = new Set(settings.installTo);
    if (selected) nextSet.delete(tool);
    else {
      nextSet.add(tool);
      setToggled((prev) => new Set(prev).add(tool));
    }
    const next = tools.filter((item) => nextSet.has(item));
    if (next.length === 0) return;
    void updateSettings({ ...settings, installTo: next });
  };

  const setTheme = (theme: Theme) => {
    if (settings.theme === theme) return;
    void updateSettings({ ...settings, theme });
  };

  const openSource = (url: string) => {
    api.openUrl(url).catch((raw) => {
      const message = toSkillError(raw).message;
      notify({ tone: "error", text: message ? `Could not open that link. ${message}` : "Could not open that link." });
    });
  };

  return (
    <div className="page settings-page">
      <header className="settings-header">
        <h1>Settings</h1>
      </header>

      <section className="settings-section">
        <fieldset className="settings-fieldset">
          <legend className="settings-section-title">Install skills for</legend>

          {foldersState.status === "loading" ? (
            <div className="settings-card settings-skeleton" aria-busy="true" aria-label="Loading folders">
              {tools.map((tool) => (
                <div key={tool} className="settings-skel-row" />
              ))}
            </div>
          ) : foldersState.status === "error" ? (
            <div className="settings-error" role="alert">
              <p>Could not load tool folders. {foldersState.error.message}</p>
              <Button size="small" onClick={() => setAttempt((n) => n + 1)}>
                Retry
              </Button>
            </div>
          ) : (
            <>
              <div className="settings-card">
                {tools.map((tool) => {
                  const folder = foldersState.data.find((item) => item.agent === tool);
                  const checked = settings.installTo.includes(tool);
                  const isLast = checked && settings.installTo.length === 1;
                  return (
                    <label
                      key={tool}
                      className={`settings-folder${isLast ? " settings-folder-locked" : ""}`}
                    >
                      <input
                        type="checkbox"
                        className={`settings-checkbox${toggled.has(tool) ? " settings-checkbox-draw" : ""}`}
                        checked={checked}
                        disabled={isLast}
                        aria-labelledby={`${id}-${tool}`}
                        aria-describedby={`${id}-${tool}-about${isLast ? ` ${lastToolNoteId}` : ""}`}
                        onChange={() => toggleTool(tool)}
                      />
                      <span className="settings-folder-body">
                        <span className="settings-folder-head">
                          <span id={`${id}-${tool}`} className="settings-folder-name">
                            {toolName[tool]}
                          </span>
                          {TOOL_HINTS[tool] && <span className="settings-folder-hint">{TOOL_HINTS[tool]}</span>}
                          {folder && !folder.exists && (
                            <span className="settings-folder-hint">Will be created</span>
                          )}
                        </span>
                        <span
                          id={`${id}-${tool}-about`}
                          className={folder ? "settings-folder-path" : "settings-folder-about"}
                        >
                          {folder?.path ??
                            "Uses the skills of the agent it runs, so this installs for Claude Code, Codex and Antigravity."}
                        </span>
                      </span>
                    </label>
                  );
                })}
              </div>
              {settings.installTo.length === 1 && (
                <p id={lastToolNoteId} className="settings-note">
                  At least one tool must stay selected.
                </p>
              )}
            </>
          )}
        </fieldset>
      </section>

      <section className="settings-section">
        <fieldset className="settings-fieldset">
          <legend className="settings-section-title">Theme</legend>
          <div ref={themes} className="settings-segmented">
            {THEMES.map((option) => {
              const selected = settings.theme === option.value;
              return (
                <label
                  key={option.value}
                  className={`settings-segment${selected ? " settings-segment-active" : ""}`}
                >
                  <input
                    type="radio"
                    name="theme"
                    className="settings-radio"
                    value={option.value}
                    checked={selected}
                    onChange={() => setTheme(option.value)}
                  />
                  <span>{option.label}</span>
                </label>
              );
            })}
          </div>
        </fieldset>
      </section>

      <section className="settings-section">
        <h2 className="settings-section-title">Where skills come from</h2>
        <div className="settings-card">
          {SOURCES.map((source) => (
            <div key={source.name} className="settings-source">
              <div className="settings-source-body">
                <span className="settings-source-name">{source.name}</span>
                <p className="settings-source-desc">{source.description}</p>
              </div>
              <Button
                variant="ghost"
                size="small"
                className="settings-source-link"
                aria-label={`Open ${source.name}`}
                onClick={() => openSource(source.url)}
              >
                <ExternalLink size={14} aria-hidden />
                <span>Open</span>
              </Button>
            </div>
          ))}
        </div>
        <p className="settings-disclaimer">
          Skills are written by other people. Read one before you rely on it.
        </p>
      </section>
    </div>
  );
}
