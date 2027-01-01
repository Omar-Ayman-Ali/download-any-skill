import "@fontsource-variable/inter";
import "@fontsource-variable/source-serif-4";
import "./styles/tokens.css";
import "./styles/ui.css";
import "./shell/shell.css";
import "./discover/discover.css";
import "./library/library.css";
import "./detail/detail.css";
import "./settings/settings.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { loadApi, toSkillError } from "./lib/api";
import { AppProvider } from "./lib/app-state";
import { Notice } from "./ui/Notice";

const root = createRoot(document.getElementById("root")!);

try {
  const api = await loadApi();
  const settings = await api.getSettings();
  root.render(
    <StrictMode>
      <AppProvider api={api} settings={settings}>
        <App />
      </AppProvider>
    </StrictMode>,
  );
} catch (error) {
  root.render(
    <Notice title="Download Any Skill could not start" alert>
      {toSkillError(error).message}
    </Notice>,
  );
}
