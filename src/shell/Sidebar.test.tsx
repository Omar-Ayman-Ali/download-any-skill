import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { useApp } from "../lib/app-state";
import { renderApp } from "../lib/test-render";
import type { InstalledSkill } from "../lib/types";
import { Sidebar } from "./Sidebar";

function ViewProbe() {
  const { view } = useApp();
  return <output data-testid="view">{JSON.stringify(view)}</output>;
}

describe("Sidebar", () => {
  it("marks the current page and shows the installed count once loaded", async () => {
    renderApp(
      <>
        <Sidebar />
        <ViewProbe />
      </>,
    );

    const discover = screen.getByRole("button", { name: "Discover" });
    const library = screen.getByRole("button", { name: /My skills/ });
    const settings = screen.getByRole("button", { name: "Settings" });

    expect(discover.getAttribute("aria-current")).toBe("page");
    expect(library.getAttribute("aria-current")).toBeNull();
    expect(settings.getAttribute("aria-current")).toBeNull();

    await waitFor(() => {
      expect(library.textContent).toContain("2");
    });

    const user = userEvent.setup();
    await user.click(library);
    expect(library.getAttribute("aria-current")).toBe("page");
    expect(discover.getAttribute("aria-current")).toBeNull();

    await user.click(settings);
    expect(settings.getAttribute("aria-current")).toBe("page");
    expect(library.getAttribute("aria-current")).toBeNull();
  });

  it("keeps Discover selected on a skill page and My skills selected on an installed page", async () => {
    const first = renderApp(<Sidebar />, {
      view: {
        name: "skill",
        skill: { registry: "skillsSh", source: "anthropics/skills", slug: "pdf" },
        title: "pdf",
      },
    });
    expect(screen.getByRole("button", { name: "Discover" }).getAttribute("aria-current")).toBe("page");
    expect(screen.getByRole("button", { name: /My skills/ }).getAttribute("aria-current")).toBeNull();
    first.unmount();

    renderApp(<Sidebar />, {
      view: { name: "installed", id: "humanizer", title: "humanizer" },
    });
    expect(screen.getByRole("button", { name: /My skills/ }).getAttribute("aria-current")).toBe("page");
    expect(screen.getByRole("button", { name: "Discover" }).getAttribute("aria-current")).toBeNull();
  });

  it("shows up to 8 recently added skills installed through this app, newest first", async () => {
    const installed: InstalledSkill[] = [
      {
        id: "preexisting",
        folder: "preexisting",
        name: "preexisting",
        description: "",
        placements: [],
        origin: null,
        installedAt: null,
      },
      ...Array.from({ length: 10 }, (_, index): InstalledSkill => ({
        id: `skill-${index}`,
        folder: `skill-${index}`,
        name: `skill-${index}`,
        description: "",
        placements: [],
        origin: { registry: "skillsSh", source: "org/repo", slug: `skill-${index}` },
        installedAt: 1000 + index,
      })),
    ];

    renderApp(
      <>
        <Sidebar />
        <ViewProbe />
      </>,
      { api: { listInstalled: async () => installed } },
    );

    const recentSection = await screen.findByRole("region", { name: "Recently added" });
    const items = recentSection.querySelectorAll("button");
    expect(items).toHaveLength(8);
    expect(items[0]?.textContent).toBe("skill-9");
    expect(items[7]?.textContent).toBe("skill-2");
    expect(recentSection.textContent).not.toContain("preexisting");

    const user = userEvent.setup();
    await user.click(items[0]!);
    expect(JSON.parse(screen.getByTestId("view").textContent ?? "")).toEqual({
      name: "installed",
      id: "skill-9",
      title: "skill-9",
    });
  });

  it("hides Recently added when there are no app-installed skills", async () => {
    renderApp(<Sidebar />, {
      api: {
        listInstalled: async () => [
          {
            id: "manual",
            folder: "manual",
            name: "manual",
            description: "",
            placements: [],
            origin: null,
            installedAt: null,
          },
        ],
      },
    });

    await waitFor(() => {
      expect(screen.getByRole("button", { name: /My skills/ }).textContent).toContain("1");
    });
    expect(screen.queryByRole("region", { name: "Recently added" })).toBeNull();
  });

  it("clears the search query when clicking Discover", async () => {
    renderApp(
      <>
        <Sidebar />
        <ViewProbe />
      </>,
      { view: { name: "discover", query: "pdf" } },
    );

    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Discover" }));
    expect(JSON.parse(screen.getByTestId("view").textContent ?? "")).toEqual({
      name: "discover",
      query: "",
    });
  });

  it("leaves an open category when clicking Discover", async () => {
    renderApp(
      <>
        <Sidebar />
        <ViewProbe />
      </>,
      { view: { name: "discover", query: "", category: "design" } },
    );

    await userEvent.setup().click(screen.getByRole("button", { name: "Discover" }));
    expect(JSON.parse(screen.getByTestId("view").textContent ?? "")).toEqual({ name: "discover", query: "" });
  });
});
