import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { createMockApi } from "../lib/mock";
import { renderApp } from "../lib/test-render";
import type { SkillDetail, SkillRef } from "../lib/types";
import { SkillPage } from "./SkillPage";

const canvasRef: SkillRef = {
  registry: "skillsSh",
  source: "anthropics/skills",
  slug: "canvas-design",
};

const pdfRef: SkillRef = {
  registry: "skillsSh",
  source: "anthropics/skills",
  slug: "pdf",
};

describe("SkillPage", () => {
  it("shows audits, scripts line, incomplete warning, and expands long file lists", async () => {
    const user = userEvent.setup();
    const files = [
      { path: "SKILL.md", size: 1200, executable: false },
      { path: "scripts/build.py", size: 400, executable: false },
      { path: "scripts/run.sh", size: 200, executable: true },
      { path: "scripts/helper.mjs", size: 300, executable: false },
      ...Array.from({ length: 12 }, (_, i) => ({
        path: `assets/file-${i}.txt`,
        size: 100 + i,
        executable: false,
      })),
    ];
    renderApp(<SkillPage skill={canvasRef} />, {
      api: {
        detail: async () => ({
          ref: canvasRef,
          name: "canvas-design",
          description: "Design visual art.",
          installs: 401233,
          official: true,
          flagged: false,
          url: "https://skills.sh/anthropics/skills/canvas-design",
          readme: "# Canvas",
          files,
          audits: [
            { provider: "Agent Trust Hub", risk: "safe" },
            { provider: "CheckOne", risk: "low" },
            { provider: "CheckTwo", risk: "medium" },
            { provider: "Snyk", risk: "high" },
          ],
          auditsOutdated: true,
          allowedTools: null,
          hooks: false,
          complete: false,
        }),
      },
      view: { name: "skill", skill: canvasRef, title: "canvas-design" },
    });

    expect(await screen.findByText("Safe")).toBeTruthy();
    expect(screen.getByText("Low risk")).toBeTruthy();
    expect(screen.getByText("Medium risk")).toBeTruthy();
    expect(screen.getByText("High risk")).toBeTruthy();
    expect(
      screen.getByText("These ratings may be for an older version of this skill, or for other files."),
    ).toBeTruthy();
    expect(screen.getByText("Contains 3 scripts your agent may run.")).toBeTruthy();
    expect(screen.getByText("Some files are missing, such as links or files that could not be downloaded.")).toBeTruthy();

    // Only 12 files initially, then expand all 16.
    expect(screen.queryByText("assets/file-11.txt")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Show all 16 files" }));
    expect(screen.getByText("assets/file-11.txt")).toBeTruthy();
  });

  it("allows installing while details are still loading", async () => {
    const user = userEvent.setup();
    let resolveDetail!: (detail: SkillDetail) => void;
    const detail = vi.fn(
      () =>
        new Promise<SkillDetail>((resolve) => {
          resolveDetail = resolve;
        }),
    );
    const install = vi.fn(async () => ({
      skill: {
        id: "pdf",
        folder: "pdf",
        name: "pdf",
        description: "PDF tools.",
        placements: [{ agent: "claude" as const, path: "/home/you/.claude/skills/pdf", linkTarget: null }],
        origin: pdfRef,
        installedAt: 1798700000,
      },
      complete: true,
    }));

    renderApp(<SkillPage skill={pdfRef} />, {
      api: { detail, install },
      view: { name: "skill", skill: pdfRef, title: "PDF tools" },
    });

    // Title from view appears right away while detail is still pending.
    expect(screen.getByRole("heading", { level: 1, name: "PDF tools" })).toBeTruthy();
    expect(screen.getByLabelText("Loading details")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Install PDF tools" }));
    await waitFor(() => expect(install).toHaveBeenCalledWith(pdfRef, { replace: false, acceptRisk: false }));

    resolveDetail({
      ref: pdfRef,
      name: "pdf",
      description: "PDF tools.",
      installs: 812004,
      official: true,
      flagged: false,
      url: "https://skills.sh/anthropics/skills/pdf",
      readme: "# PDF",
      files: [],
      audits: [],
      auditsOutdated: false,
      allowedTools: null,
      hooks: false,
      complete: true,
    });
    expect(await screen.findByText("No one has audited this skill yet.")).toBeTruthy();
  });

  it("says what a skill may do and when its safety is unknown", async () => {
    const mock = createMockApi(0);
    renderApp(<SkillPage skill={pdfRef} />, {
      api: {
        detail: async (ref) => ({
          ...(await mock.detail(ref)),
          files: [{ path: "SKILL.md", size: null, executable: false }],
          audits: null,
          auditsOutdated: false,
          allowedTools: "Bash(git:*)",
          hooks: true,
        }),
      },
      view: { name: "skill", skill: pdfRef, title: "pdf" },
    });

    expect(await screen.findByText("Could not check whether this skill is safe.")).toBeTruthy();
    expect(screen.queryByText("No one has audited this skill yet.")).toBeNull();
    expect(screen.getByText("Bash(git:*)")).toBeTruthy();
    expect(screen.getByText("Runs its own commands when your agent does certain things.")).toBeTruthy();
    expect(screen.getByText("SKILL.md").closest("li")?.textContent).toBe("SKILL.md");
  });

  it("retries after a load failure and handles notFound", async () => {
    const user = userEvent.setup();
    const detail = vi
      .fn<() => Promise<SkillDetail>>()
      .mockRejectedValueOnce({ kind: "offline", message: "No connection." })
      .mockRejectedValueOnce({ kind: "notFound", message: "Removed upstream." });

    renderApp(<SkillPage skill={pdfRef} />, {
      api: { detail },
      view: { name: "skill", skill: pdfRef, title: "pdf" },
    });

    expect(await screen.findByText("Could not reach the registry")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("This skill is no longer available")).toBeTruthy();
  });

  it("shows an error toast when opening the source link fails", async () => {
    const user = userEvent.setup();
    renderApp(<SkillPage skill={pdfRef} />, {
      api: {
        openUrl: async () => {
          throw new Error("No browser");
        },
      },
      view: { name: "skill", skill: pdfRef, title: "pdf" },
    });

    await screen.findByRole("button", { name: "View on skills.sh" });
    await user.click(screen.getByRole("button", { name: "View on skills.sh" }));
    expect(await screen.findByText(/Could not open that link/)).toBeTruthy();
  });
});
