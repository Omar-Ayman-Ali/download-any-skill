import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { ConfirmDialog, type ConfirmRequest } from "../ui/ConfirmDialog";
import { type Toast, Toasts } from "../ui/Toasts";
import { type Api, toSkillError } from "./api";
import { refKey, toolFolders } from "./format";
import type { Agent, InstalledSkill, Settings, SkillError, SkillRef } from "./types";

export type View =
  /**
   * `category` is an id and `topic` the search words of one of its topics, from
   * src/discover/categories.ts. A query wins over both.
   */
  | { name: "discover"; query: string; category?: string; topic?: string }
  | { name: "skill"; skill: SkillRef; title: string }
  | { name: "library"; filter: string; tool?: Agent }
  | { name: "installed"; id: string; title: string }
  | { name: "settings" };

export type InstallStatus = "idle" | "installing" | "installed";

interface AppState {
  api: Api;
  view: View;
  /** How many pages Back can return to. */
  depth: number;
  canGoBack: boolean;
  /** Opens a page. `replace` swaps the current page instead of adding to history. */
  go(view: View, options?: { replace?: boolean }): void;
  back(): void;
  /** Null until the first load finishes. */
  installed: InstalledSkill[] | null;
  installedError: SkillError | null;
  refreshInstalled(): Promise<void>;
  statusOf(skill: SkillRef): InstallStatus;
  /** Handles every outcome, including the questions about conflicts and risk. Never throws. */
  install(skill: SkillRef, name: string): Promise<void>;
  /** Asks first. Resolves to true when the skill was removed. Never throws. */
  remove(skill: InstalledSkill): Promise<boolean>;
  settings: Settings;
  /** Applies at once and reverts if saving fails. */
  updateSettings(settings: Settings): Promise<void>;
  notify(toast: Omit<Toast, "id">): void;
}

const Context = createContext<AppState | null>(null);

export function useApp(): AppState {
  const state = useContext(Context);
  if (!state) throw new Error("useApp must be used inside AppProvider");
  return state;
}

interface Props {
  api: Api;
  settings: Settings;
  initialView?: View;
  children: ReactNode;
}

export function AppProvider({ api, settings: loaded, initialView, children }: Props) {
  const [history, setHistory] = useState<View[]>([initialView ?? { name: "discover", query: "" }]);
  const [installed, setInstalled] = useState<InstalledSkill[] | null>(null);
  const [installedError, setInstalledError] = useState<SkillError | null>(null);
  const [installing, setInstalling] = useState<ReadonlySet<string>>(new Set());
  const [settings, setSettings] = useState(loaded);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [questions, setQuestions] = useState<ConfirmRequest[]>([]);
  const nextId = useRef(0);
  const busy = useRef(new Set<string>());

  const view = history[history.length - 1]!;

  const go = useCallback<AppState["go"]>((next, options) => {
    setHistory((past) => [...(options?.replace ? past.slice(0, -1) : past), next]);
  }, []);
  const back = useCallback(() => setHistory((past) => (past.length > 1 ? past.slice(0, -1) : past)), []);

  const dismiss = useCallback((id: number) => setToasts((all) => all.filter((toast) => toast.id !== id)), []);
  const notify = useCallback<AppState["notify"]>((toast) => {
    const id = nextId.current++;
    setToasts((all) => {
      // Make room by dropping good news first, so problems stay readable.
      const drop = Math.max(0, all.findIndex((shown) => shown.tone === "success"));
      return [...(all.length < 3 ? all : all.toSpliced(drop, 1)), { ...toast, id }];
    });
  }, []);

  const ask = useCallback(
    (request: Omit<ConfirmRequest, "id" | "answer">) =>
      new Promise<boolean>((resolve) => {
        const id = nextId.current++;
        const answer = (accepted: boolean) => {
          setQuestions((all) => all.filter((question) => question.id !== id));
          resolve(accepted);
        };
        setQuestions((all) => [...all, { ...request, id, answer }]);
      }),
    [],
  );

  const refreshInstalled = useCallback(async () => {
    try {
      setInstalled(await api.listInstalled());
      setInstalledError(null);
    } catch (error) {
      setInstalledError(toSkillError(error));
    }
  }, [api]);

  useEffect(() => {
    void refreshInstalled();
    // Skills also change outside the app, so look again when the window comes back.
    window.addEventListener("focus", refreshInstalled);
    return () => window.removeEventListener("focus", refreshInstalled);
  }, [refreshInstalled]);

  useEffect(() => {
    const root = document.documentElement;
    let latest = true;
    const show = () => {
      if (latest) root.dataset.theme = settings.theme;
    };
    const changed = root.dataset.theme !== undefined && root.dataset.theme !== settings.theme;
    // Fades from one theme to the other. It rejects when a second change cuts it short.
    if (changed && document.startViewTransition) document.startViewTransition(show).ready.catch(() => {});
    else show();
    return () => {
      latest = false;
    };
  }, [settings.theme]);

  const install = useCallback<AppState["install"]>(
    async (skill, name) => {
      const key = refKey(skill);
      if (busy.current.has(key)) return;
      busy.current.add(key);
      setInstalling(new Set(busy.current));
      const options = { replace: false, acceptRisk: false };
      try {
        for (;;) {
          try {
            const { complete } = await api.install(skill, options);
            await refreshInstalled();
            notify(
              complete
                ? { tone: "success", text: `${name} is installed` }
                : {
                    tone: "warning",
                    text: `${name} is installed, but some of its files are missing. Removing it and installing it again later may get them.`,
                  },
            );
            return;
          } catch (raw) {
            const error = toSkillError(raw);
            if (error.kind === "conflict" && !options.replace) {
              const accepted = await ask({
                title: `Replace ${name}?`,
                body: error.message,
                confirm: "Replace",
                danger: true,
              });
              if (!accepted) return;
              options.replace = true;
            } else if (error.kind === "risky" && !options.acceptRisk) {
              const accepted = await ask({
                title: `Install ${name} anyway?`,
                body: `${error.message} Skills can tell your agent to run commands on this computer.`,
                confirm: "Install anyway",
                danger: true,
              });
              if (!accepted) return;
              options.acceptRisk = true;
            } else {
              throw error;
            }
          }
        }
      } catch (error) {
        notify({ tone: "error", text: `Could not install ${name}. ${toSkillError(error).message}` });
      } finally {
        busy.current.delete(key);
        setInstalling(new Set(busy.current));
      }
    },
    [api, ask, notify, refreshInstalled],
  );

  const remove = useCallback<AppState["remove"]>(
    async (skill) => {
      const links = skill.placements.filter((place) => place.linkTarget).length;
      const accepted = await ask({
        title: `Remove ${skill.name}?`,
        body:
          links === skill.placements.length
            ? "Only the link is removed. The original files stay where they are."
            : links > 0
              ? "The copy moves to the Trash and its links are removed."
              : "It moves to the Trash, so you can restore it later.",
        details: skill.placements.map((place) => place.path),
        confirm: "Remove",
        danger: true,
      });
      if (!accepted) return false;
      try {
        await api.removeInstalled(skill.id);
        notify({ tone: "success", text: `${skill.name} was removed` });
        return true;
      } catch (error) {
        notify({ tone: "error", text: `Could not remove ${skill.name}. ${toSkillError(error).message}` });
        return false;
      } finally {
        await refreshInstalled();
      }
    },
    [api, ask, notify, refreshInstalled],
  );

  const updateSettings = useCallback<AppState["updateSettings"]>(
    async (next) => {
      const previous = settings;
      setSettings(next);
      try {
        await api.saveSettings(next);
      } catch (error) {
        setSettings(previous);
        notify({ tone: "error", text: `Could not save settings. ${toSkillError(error).message}` });
      }
    },
    [api, notify, settings],
  );

  const agentsByOrigin = useMemo(() => {
    const agents = new Map<string, Set<Agent>>();
    for (const skill of installed ?? []) {
      if (!skill.origin) continue;
      const key = refKey(skill.origin);
      const known = agents.get(key) ?? new Set();
      for (const place of skill.placements) known.add(place.agent);
      agents.set(key, known);
    }
    return agents;
  }, [installed]);
  const statusOf = useCallback<AppState["statusOf"]>(
    (skill) => {
      const key = refKey(skill);
      if (installing.has(key)) return "installing";
      const agents = agentsByOrigin.get(key);
      const wanted = settings.installTo.flatMap((tool) => toolFolders[tool]);
      return agents && wanted.every((agent) => agents.has(agent)) ? "installed" : "idle";
    },
    [agentsByOrigin, installing, settings.installTo],
  );

  const state = useMemo<AppState>(
    () => ({
      api,
      view,
      depth: history.length - 1,
      canGoBack: history.length > 1,
      go,
      back,
      installed,
      installedError,
      refreshInstalled,
      statusOf,
      install,
      remove,
      settings,
      updateSettings,
      notify,
    }),
    [api, view, history.length, go, back, installed, installedError, refreshInstalled, statusOf, install, remove, settings, updateSettings, notify],
  );

  return (
    <Context.Provider value={state}>
      {children}
      {questions[0] && <ConfirmDialog key={questions[0].id} request={questions[0]} />}
      <Toasts toasts={toasts} dismiss={dismiss} />
    </Context.Provider>
  );
}
