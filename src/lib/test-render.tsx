import { render } from "@testing-library/react";
import type { ReactNode } from "react";
import type { Api } from "./api";
import { AppProvider, type View } from "./app-state";
import { createMockApi } from "./mock";

/** Renders UI against the mock backend. Override single calls to test failures. */
export function renderApp(ui: ReactNode, options: { api?: Partial<Api>; view?: View } = {}) {
  const api: Api = { ...createMockApi(0), ...options.api };
  const result = render(
    <AppProvider api={api} settings={{ installTo: ["claude"], theme: "system" }} initialView={options.view}>
      {ui}
    </AppProvider>,
  );
  return { api, ...result };
}
