import { useLayoutEffect, useRef, useState } from "react";
import { SkillPage } from "./detail/SkillPage";
import { DiscoverPage } from "./discover/DiscoverPage";
import { refKey } from "./lib/format";
import { useApp, type View } from "./lib/app-state";
import { InstalledPage } from "./library/InstalledPage";
import { LibraryPage } from "./library/LibraryPage";
import { SettingsPage } from "./settings/SettingsPage";
import { Sidebar } from "./shell/Sidebar";

function Page({ view }: { view: View }) {
  switch (view.name) {
    case "discover":
      return <DiscoverPage />;
    case "skill":
      return <SkillPage key={refKey(view.skill)} skill={view.skill} />;
    case "library":
      return <LibraryPage />;
    case "installed":
      return <InstalledPage key={view.id} id={view.id} />;
    case "settings":
      return <SettingsPage />;
  }
}

export function App() {
  const { view, depth } = useApp();
  const main = useRef<HTMLElement>(null);
  const scrolls = useRef<number[]>([]);
  const last = useRef({ place: "", depth: 0 });
  const place = view.name === "skill" ? refKey(view.skill) : view.name === "installed" ? view.id : view.name;
  // How the page came in, for its animation. Empty for the first one.
  const [shown, setShown] = useState({ place, depth, came: "" });
  if (shown.place !== place || shown.depth !== depth) {
    const opened = view.name === "skill" || view.name === "installed" ? "view-in" : "view-over";
    const came = shown.place === place ? shown.came : depth < shown.depth ? "view-back" : opened;
    setShown({ place, depth, came });
  }
  // Before the browser reports a scroll of its own, which would overwrite the remembered position.
  useLayoutEffect(() => {
    if (last.current.place === place && last.current.depth === depth) return;
    const cameBack = depth < last.current.depth;
    const first = last.current.place === "";
    last.current = { place, depth };
    if (!cameBack) scrolls.current[depth] = 0;
    main.current?.scrollTo?.(0, scrolls.current[depth] ?? 0);
    if (!first) main.current?.focus({ preventScroll: true });
  }, [place, depth]);
  return (
    <div className="app">
      <Sidebar />
      <main
        ref={main}
        className="main"
        tabIndex={-1}
        onScroll={(event) => {
          scrolls.current[depth] = event.currentTarget.scrollTop;
        }}
      >
        <div key={place} className={`view ${shown.came}`}>
          <Page view={view} />
        </div>
      </main>
    </div>
  );
}
