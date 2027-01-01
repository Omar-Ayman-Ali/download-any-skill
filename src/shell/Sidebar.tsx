import { Compass, Layers, Settings } from "lucide-react";
import { useEffect, useMemo, useRef } from "react";
import { useApp } from "../lib/app-state";
import { usePillGlide } from "../lib/motion";

export function Sidebar() {
  const { view, go, installed } = useApp();
  const nav = useRef<HTMLElement>(null);

  const active =
    view.name === "discover" || view.name === "skill"
      ? "discover"
      : view.name === "library" || view.name === "installed"
        ? "library"
        : "settings";

  usePillGlide(nav, '.shell-nav-item[aria-current="page"]', active);

  const recent = useMemo(() => {
    if (!installed) return [];
    return installed
      .filter((skill) => skill.origin !== null && skill.installedAt !== null)
      .sort((a, b) => (b.installedAt ?? 0) - (a.installedAt ?? 0))
      .slice(0, 8);
  }, [installed]);

  // Skills that were here from the start. Any other one eases into the list.
  const known = useRef<Set<string> | null>(null);
  useEffect(() => {
    if (!installed) return;
    const ids = new Set(installed.map((skill) => skill.id));
    known.current = known.current ? new Set([...known.current].filter((id) => ids.has(id))) : ids;
  }, [installed]);

  const openDiscover = () => {
    if (view.name === "discover" && view.query === "" && !view.category) return;
    go({ name: "discover", query: "" });
  };

  const openLibrary = () => {
    if (view.name === "library") return;
    go({ name: "library", filter: "" });
  };

  const openSettings = () => {
    if (view.name === "settings") return;
    go({ name: "settings" });
  };

  return (
    <aside className="shell-sidebar" aria-label="Sidebar">
      <div className="shell-brand">
        <img src="/icon.svg" alt="" className="shell-mark" width={24} height={24} />
        <span className="shell-title">Download Any Skill</span>
      </div>

      <nav ref={nav} className="shell-nav" aria-label="Main">
        <button
          type="button"
          className="shell-item shell-nav-item"
          aria-current={active === "discover" ? "page" : undefined}
          onClick={openDiscover}
        >
          <Compass size={17} strokeWidth={1.8} aria-hidden />
          <span className="shell-label">Discover</span>
        </button>

        <button
          type="button"
          className="shell-item shell-nav-item"
          aria-current={active === "library" ? "page" : undefined}
          onClick={openLibrary}
        >
          <Layers size={17} strokeWidth={1.8} aria-hidden />
          <span className="shell-label">My skills</span>
          {installed !== null && (
            <span key={installed.length} className="shell-count" aria-label={`${installed.length} installed`}>
              {installed.length}
            </span>
          )}
        </button>

        {recent.length > 0 && (
          <section className="shell-recent" aria-label="Recently added">
            <h2 className="shell-recent-heading">Recently added</h2>
            <ul className="shell-recent-list">
              {recent.map((skill) => {
                const isOpen = view.name === "installed" && view.id === skill.id;
                return (
                  <li
                    key={skill.id}
                    className={known.current?.has(skill.id) === false ? "shell-recent-new" : undefined}
                  >
                    <button
                      type="button"
                      className={`shell-item shell-recent-item${isOpen ? " shell-recent-open" : ""}`}
                      title={skill.name}
                      onClick={() => go({ name: "installed", id: skill.id, title: skill.name })}
                    >
                      <span className="shell-recent-name">{skill.name}</span>
                    </button>
                  </li>
                );
              })}
            </ul>
          </section>
        )}

        <div className="shell-footer">
          <button
            type="button"
            className="shell-item shell-nav-item"
            aria-current={active === "settings" ? "page" : undefined}
            onClick={openSettings}
          >
            <Settings size={17} strokeWidth={1.8} aria-hidden />
            <span className="shell-label">Settings</span>
          </button>
        </div>
      </nav>
    </aside>
  );
}
