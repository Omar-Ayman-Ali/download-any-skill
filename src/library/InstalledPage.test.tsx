import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { useApp } from "../lib/app-state";
import { renderApp } from "../lib/test-render";
import type { InstalledDetail } from "../lib/types";
import { InstalledPage } from "./InstalledPage";

function Harness({ id }: { id: string }) {
  const { view } = useApp();
  return (
    <>
      <output data-testid="view">{view.name}</output>
      <InstalledPage id={id} />
    </>
  );
}

describe("InstalledPage", () => {
  it("shows locations, link target, files, and returns to My skills after removal", async () => {
    const user = userEvent.setup();
    renderApp(<Harness id="tdd" />, { view: { name: "installed", id: "tdd", title: "tdd" } });

    expect(await screen.findByRole("heading", { level: 1, name: "tdd" })).toBeTruthy();
    expect(await screen.findByText("/home/you/.claude/skills/tdd")).toBeTruthy();
    expect(screen.getByText(/Link to/)).toBeTruthy();
    expect(screen.getByText("/home/you/.local/share/skills/tdd")).toBeTruthy();
    expect(screen.getByText("SKILL.md")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Remove tdd" }));
    const dialog = screen.getByRole("dialog", { hidden: true });
    await user.click(within(dialog).getByRole("button", { name: "Remove", hidden: true }));

    await waitFor(() => expect(screen.getByTestId("view").textContent).toBe("library"));
  });

  it("shows not-found state and retries on other errors", async () => {
    const user = userEvent.setup();
    const readInstalled = vi
      .fn<(id: string) => Promise<InstalledDetail>>()
      .mockRejectedValueOnce({ kind: "disk", message: "Could not read folder." })
      .mockRejectedValueOnce({ kind: "notFound", message: "That skill is not installed." });
    renderApp(<InstalledPage id="missing" />, {
      api: { readInstalled },
      view: { name: "installed", id: "missing", title: "missing" },
    });

    expect(await screen.findByText("Could not load this skill")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Skill not found")).toBeTruthy();
  });
});
