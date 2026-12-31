import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { renderApp } from "../lib/test-render";
import type { Settings } from "../lib/types";
import { SettingsPage } from "./SettingsPage";

describe("SettingsPage", () => {
  it("keeps at least one tool folder selected and explains why", async () => {
    const user = userEvent.setup();
    const saveSettings = vi.fn<(settings: Settings) => Promise<void>>(async () => undefined);
    renderApp(<SettingsPage />, { api: { saveSettings }, view: { name: "settings" } });

    const claude = await screen.findByRole("checkbox", { name: /Claude Code/ });
    const codex = screen.getByRole("checkbox", { name: /Codex/ });
    expect(screen.getByText("Will be created")).toBeTruthy();
    expect(screen.getAllByText("App and CLI")).toHaveLength(2);
    expect(screen.getByText("Read by several tools")).toBeTruthy();

    // Only Claude Code is selected initially, so it stays locked with a reason.
    expect((claude as HTMLInputElement).checked).toBe(true);
    expect((claude as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByText("At least one tool must stay selected.")).toBeTruthy();

    // Turn on Codex: now both can be toggled.
    await user.click(codex);
    await waitFor(() => expect(saveSettings).toHaveBeenCalledWith({ installTo: ["claude", "codex"], theme: "system" }));
    expect((claude as HTMLInputElement).disabled).toBe(false);
    expect(screen.queryByText("At least one tool must stay selected.")).toBeNull();

    // Turn off Claude Code: Codex becomes the last checked box.
    await user.click(claude);
    await waitFor(() => expect(saveSettings).toHaveBeenCalledWith({ installTo: ["codex"], theme: "system" }));
    expect((codex as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByText("At least one tool must stay selected.")).toBeTruthy();
  });

  it("explains T3 Code, which has no folder of its own", async () => {
    const saveSettings = vi.fn<(settings: Settings) => Promise<void>>(async () => undefined);
    renderApp(<SettingsPage />, { api: { saveSettings }, view: { name: "settings" } });

    const box = await screen.findByRole("checkbox", { name: "T3 Code" });
    const about = document.getElementById(box.getAttribute("aria-describedby")!);
    expect(about?.textContent).toContain("installs for Claude Code, Codex and Antigravity");
    await userEvent.click(box);
    expect(saveSettings).toHaveBeenCalledWith({ installTo: ["claude", "t3Code"], theme: "system" });
  });

  it("changes theme immediately and updates data-theme", async () => {
    const user = userEvent.setup();
    renderApp(<SettingsPage />, { view: { name: "settings" } });

    await screen.findByRole("checkbox", { name: /Claude Code/ });
    await user.click(screen.getByRole("radio", { name: "Dark" }));
    await waitFor(() => expect(document.documentElement.dataset.theme).toBe("dark"));

    await user.click(screen.getByRole("radio", { name: "Light" }));
    await waitFor(() => expect(document.documentElement.dataset.theme).toBe("light"));

    await user.click(screen.getByRole("radio", { name: "System" }));
    await waitFor(() => expect(document.documentElement.dataset.theme).toBe("system"));
  });

  it("shows sources and safety note", async () => {
    renderApp(<SettingsPage />, { view: { name: "settings" } });
    expect(await screen.findByText("skills.sh")).toBeTruthy();
    expect(screen.getByText("ClawHub")).toBeTruthy();
    expect(screen.getByText("GitHub")).toBeTruthy();
    expect(screen.getByText("Skills are written by other people. Read one before you rely on it.")).toBeTruthy();
  });
});
