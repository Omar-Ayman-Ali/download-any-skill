import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { useApp } from "../lib/app-state";
import { renderApp } from "../lib/test-render";
import type { InstalledSkill } from "../lib/types";
import { LibraryPage } from "./LibraryPage";

function Harness() {
  const { view } = useApp();
  return (
    <>
      <output data-testid="view">{view.name}</output>
      <LibraryPage />
    </>
  );
}

describe("LibraryPage", () => {
  it("filters by name, description, and tool, and offers to clear when empty", async () => {
    const user = userEvent.setup();
    renderApp(<LibraryPage />, { view: { name: "library", filter: "" } });

    expect(await screen.findByRole("button", { name: "tdd" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "humanizer" })).toBeTruthy();

    // Tool filter appears because skills live in claude and shared.
    const filterGroup = screen.getByRole("group", { name: "Filter by tool" });
    await user.click(within(filterGroup).getByRole("button", { name: "Shared, 1 skill" }));
    expect(screen.getByRole("button", { name: "tdd" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "humanizer" })).toBeNull();

    await user.click(within(filterGroup).getByRole("button", { name: "All, 2 skills" }));
    expect(screen.getByRole("button", { name: "humanizer" })).toBeTruthy();

    // Filter by description text.
    const input = screen.getByRole("searchbox", { name: "Filter skills" });
    await user.type(input, "ai-sounding");
    expect(screen.queryByRole("button", { name: "tdd" })).toBeNull();
    expect(screen.getByRole("button", { name: "humanizer" })).toBeTruthy();

    // No match state with Clear filter.
    await user.clear(input);
    await user.type(input, "nonexistent-skill-xyz");
    expect(screen.getByText("No matching skills")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Clear filter" }));
    expect(screen.getByRole("button", { name: "tdd" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "humanizer" })).toBeTruthy();
  });

  it("shows how many skills each tool has and updates counts with the text filter", async () => {
    const user = userEvent.setup();
    renderApp(<LibraryPage />, { view: { name: "library", filter: "" } });

    expect((await screen.findByLabelText("2 installed")).textContent).toBe("2");
    const tools = screen.getByRole("group", { name: "Filter by tool" });
    expect(within(tools).getByRole("button", { name: "All, 2 skills" })).toBeTruthy();
    expect(within(tools).getByRole("button", { name: "Claude Code, 2 skills" })).toBeTruthy();
    expect(within(tools).getByRole("button", { name: "Shared, 1 skill" })).toBeTruthy();

    await user.click(within(tools).getByRole("button", { name: "Shared, 1 skill" }));
    expect(screen.getByLabelText("1 of 2 installed").textContent).toBe("1");
    await user.click(within(tools).getByRole("button", { name: "Claude Code, 2 skills" }));
    expect(screen.getByLabelText("2 installed").textContent).toBe("2");

    // The text filter updates both the heading count and every tool filter count.
    await user.type(screen.getByRole("searchbox", { name: "Filter skills" }), "ai-sounding");
    expect(screen.getByLabelText("1 of 2 installed").textContent).toBe("1");
    expect(within(tools).getByRole("button", { name: "All, 1 skill" })).toBeTruthy();
    expect(within(tools).getByRole("button", { name: "Claude Code, 1 skill" })).toBeTruthy();
    expect(within(tools).getByRole("button", { name: "Shared, 0 skills" })).toBeTruthy();
  });

  it("hides tool filter buttons when skills only live in one tool", async () => {
    const single: InstalledSkill[] = [
      {
        id: "one",
        folder: "one",
        name: "one",
        description: "Only in Claude Code.",
        placements: [{ agent: "claude", path: "/home/you/.claude/skills/one", linkTarget: null }],
        origin: null,
        installedAt: null,
      },
    ];
    renderApp(<LibraryPage />, { api: { listInstalled: async () => single }, view: { name: "library", filter: "" } });
    expect(await screen.findByRole("button", { name: "one" })).toBeTruthy();
    expect(screen.queryByRole("group", { name: "Filter by tool" })).toBeNull();
  });

  it("removes a skill only after confirmation and keeps it on cancel", async () => {
    const user = userEvent.setup();
    const removeInstalled = vi.fn(async () => undefined);
    renderApp(<LibraryPage />, { api: { removeInstalled }, view: { name: "library", filter: "" } });

    await screen.findByRole("button", { name: "humanizer" });

    // Cancel leaves the skill untouched.
    await user.click(screen.getByRole("button", { name: "Remove humanizer" }));
    const cancelDialog = screen.getByRole("dialog", { hidden: true });
    await user.click(within(cancelDialog).getByRole("button", { name: "Cancel", hidden: true }));
    await waitFor(() => expect(cancelDialog.isConnected).toBe(false));
    expect(removeInstalled).not.toHaveBeenCalled();

    // Confirm calls removeInstalled.
    await user.click(screen.getByRole("button", { name: "Remove humanizer" }));
    const confirmDialog = screen.getByRole("dialog", { hidden: true });
    await user.click(within(confirmDialog).getByRole("button", { name: "Remove", hidden: true }));
    await waitFor(() => expect(removeInstalled).toHaveBeenCalledWith("humanizer"));
  });

  it("shows empty state with a button to Discover", async () => {
    const user = userEvent.setup();
    renderApp(<Harness />, { api: { listInstalled: async () => [] }, view: { name: "library", filter: "" } });

    expect(await screen.findByText("No skills yet")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Discover skills" }));
    expect(screen.getByTestId("view").textContent).toBe("discover");
  });

  it("retries after a load failure", async () => {
    const user = userEvent.setup();
    const listInstalled = vi
      .fn<() => Promise<InstalledSkill[]>>()
      .mockRejectedValueOnce({ kind: "disk", message: "Permission denied." })
      .mockResolvedValueOnce([]);
    renderApp(<LibraryPage />, { api: { listInstalled }, view: { name: "library", filter: "" } });

    expect(await screen.findByText("Could not load your skills")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("No skills yet")).toBeTruthy();
  });

  it("shows skeleton rows only after 150 ms while loading", async () => {
    vi.useFakeTimers();
    try {
      const pending = new Promise<InstalledSkill[]>(() => {});
      renderApp(<LibraryPage />, { api: { listInstalled: () => pending }, view: { name: "library", filter: "" } });

      expect(screen.queryByLabelText("Loading skills")).toBeNull();
      act(() => {
        vi.advanceTimersByTime(160);
      });
      expect(screen.getByLabelText("Loading skills")).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });
});
