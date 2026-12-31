import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { useApp } from "../lib/app-state";
import { renderApp } from "../lib/test-render";
import type { SearchResults, SkillSummary } from "../lib/types";
import { DiscoverPage } from "./DiscoverPage";

function ViewProbe() {
  const { view } = useApp();
  return <output data-testid="view">{JSON.stringify(view)}</output>;
}

const makeSkill = (slug: string, overrides: Partial<SkillSummary> = {}): SkillSummary => ({
  ref: { registry: "skillsSh", source: "anthropics/skills", slug },
  name: slug,
  description: `Description for ${slug}`,
  installs: 1200,
  official: false,
  flagged: false,
  url: `https://skills.sh/anthropics/skills/${slug}`,
  ...overrides,
});

const found = (...slugs: string[]): SearchResults => ({ skills: slugs.map((slug) => makeSkill(slug)), failures: [] });

describe("DiscoverPage", () => {
  it("typing searches after debounce, keeps focus, and shows results", async () => {
    const search = vi.fn(async (query: string): Promise<SearchResults> => ({
      skills: [makeSkill(`matched-${query}`, { official: true })],
      failures: [],
    }));

    renderApp(<DiscoverPage />, { api: { search } });

    const input = screen.getByRole("searchbox", { name: /Search skills/i });
    const user = userEvent.setup();

    // Under 2 characters must not search.
    await user.type(input, "p");
    await new Promise((resolve) => setTimeout(resolve, 350));
    expect(search).not.toHaveBeenCalled();

    await user.type(input, "df");
    await waitFor(() => {
      expect(search).toHaveBeenCalledWith("pdf", expect.anything());
    });

    const match = await screen.findByRole("button", { name: "matched-pdf" });
    expect(within(match.closest("li")!).getByText("Official")).toBeTruthy();
    expect(document.activeElement).toBe(input);
  });

  it("ignores a slow old search answer when a newer one finishes", async () => {
    let resolveFirst!: (value: SearchResults) => void;
    let resolveSecond!: (value: SearchResults) => void;

    const search = vi.fn((query: string) => {
      if (query === "first") {
        return new Promise<SearchResults>((resolve) => {
          resolveFirst = resolve;
        });
      }
      return new Promise<SearchResults>((resolve) => {
        resolveSecond = resolve;
      });
    });

    renderApp(<DiscoverPage />, { api: { search } });
    const input = screen.getByRole("searchbox", { name: /Search skills/i });
    const user = userEvent.setup();

    await user.type(input, "first{Enter}");
    await waitFor(() => expect(search).toHaveBeenCalledWith("first", expect.anything()));

    await user.clear(input);
    await user.type(input, "second{Enter}");
    await waitFor(() => expect(search).toHaveBeenCalledWith("second", expect.anything()));

    resolveSecond({ skills: [makeSkill("newer-skill")], failures: [] });
    expect(await screen.findByRole("button", { name: "newer-skill" })).toBeTruthy();

    resolveFirst({ skills: [makeSkill("stale-skill")], failures: [] });
    await new Promise((resolve) => setTimeout(resolve, 20));

    expect(screen.getByRole("button", { name: "newer-skill" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "stale-skill" })).toBeNull();
  });

  it("installs a skill from the install button without opening the skill page", async () => {
    const installSpy = vi.fn();
    renderApp(
      <>
        <DiscoverPage />
        <ViewProbe />
      </>,
      {
        api: {
          install: async (skill, options) => {
            installSpy(skill, options);
            return {
              skill: {
                id: skill.slug,
                folder: skill.slug,
                name: skill.slug,
                description: "",
                placements: [],
                origin: skill,
                installedAt: 1798700100,
              },
              complete: true,
            };
          },
        },
      },
    );

    const installButton = await screen.findByRole("button", { name: "Install pdf" });
    const user = userEvent.setup();
    await user.click(installButton);

    await waitFor(() => expect(installSpy).toHaveBeenCalledTimes(1));
    expect(JSON.parse(screen.getByTestId("view").textContent ?? "")).toEqual({
      name: "discover",
      query: "",
    });
  });

  it("opens the skill page when clicking a row", async () => {
    renderApp(
      <>
        <DiscoverPage />
        <ViewProbe />
      </>,
    );

    const rowButton = await screen.findByRole("button", { name: "pdf" });
    const user = userEvent.setup();
    await user.click(rowButton);

    expect(JSON.parse(screen.getByTestId("view").textContent ?? "")).toEqual({
      name: "skill",
      skill: { registry: "skillsSh", source: "anthropics/skills", slug: "pdf" },
      title: "pdf",
    });
  });

  it("retries a failed search when clicking Retry", async () => {
    let calls = 0;
    const search = vi.fn(async (): Promise<SearchResults> => {
      calls += 1;
      if (calls === 1) {
        throw { kind: "offline", message: "Could not reach the skill registries." };
      }
      return { skills: [makeSkill("recovered-skill")], failures: [] };
    });

    renderApp(<DiscoverPage />, { api: { search }, view: { name: "discover", query: "pdf" } });

    expect(await screen.findByText("You appear to be offline")).toBeTruthy();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Retry" }));

    expect(await screen.findByRole("button", { name: "recovered-skill" })).toBeTruthy();
    expect(search).toHaveBeenCalledTimes(2);
  });

  it("shows a quiet partial failure line when one registry fails", async () => {
    renderApp(<DiscoverPage />, {
      api: {
        search: async () => ({
          skills: [makeSkill("pdf")],
          failures: [{ registry: "clawHub", message: "ClawHub did not answer." }],
        }),
      },
      view: { name: "discover", query: "partial" },
    });

    expect(
      await screen.findByText("ClawHub did not answer. Showing results from skills.sh."),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: "pdf" })).toBeTruthy();
  });

  it("handles keyboard shortcuts (/ and Escape) and hides Show more when a popular page is empty", async () => {
    renderApp(<DiscoverPage />);

    const showMore = await screen.findByRole("button", { name: "Show more" });
    const user = userEvent.setup();
    await user.click(showMore);

    await waitFor(() => {
      expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
    });

    const input = screen.getByRole("searchbox", { name: /Search skills/i });
    await user.keyboard("/");
    expect(document.activeElement).toBe(input);

    await user.type(input, "pdf{Enter}");
    expect(await screen.findByRole("button", { name: "pdf" })).toBeTruthy();

    await user.keyboard("{Escape}");
    expect((input as HTMLInputElement).value).toBe("");
    expect(await screen.findByRole("heading", { name: "What should your agent learn?" })).toBeTruthy();
  });

  it("stops calling describe for a minute after a rateLimited error", async () => {
    const describeSpy = vi.fn(async () => {
      throw { kind: "rateLimited", message: "Too many requests." };
    });

    renderApp(<DiscoverPage />, {
      api: {
        popular: async () => [makeSkill("first-null", { description: null })],
        search: async () => ({
          skills: [makeSkill("second-null", { description: null })],
          failures: [],
        }),
        describe: describeSpy,
      },
    });

    await screen.findByRole("button", { name: "first-null" });
    await waitFor(() => expect(describeSpy).toHaveBeenCalledTimes(1));

    const input = screen.getByRole("searchbox", { name: /Search skills/i });
    const user = userEvent.setup();
    await user.type(input, "second{Enter}");
    await screen.findByRole("button", { name: "second-null" });
    await new Promise((resolve) => setTimeout(resolve, 20));

    expect(describeSpy).toHaveBeenCalledTimes(1);
  });

  it("treats a search where every source failed as an error and does not remember it", async () => {
    const message = "Could not reach the registry. Check your internet connection.";
    const search = vi
      .fn<() => Promise<SearchResults>>()
      .mockResolvedValueOnce({
        skills: [],
        failures: [
          { registry: "skillsSh", message },
          { registry: "clawHub", message },
        ],
      })
      .mockResolvedValue({ skills: [makeSkill("pdf-tools")], failures: [] });
    renderApp(<DiscoverPage />, { api: { search } });
    const user = userEvent.setup();

    await user.type(screen.getByRole("searchbox"), "pdf{Enter}");
    expect((await screen.findByRole("alert")).textContent).toContain(message);
    expect(screen.queryByText("No skills found")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("button", { name: "pdf-tools" })).toBeTruthy();
  });

  it("clears old results when the search gets too short", async () => {
    renderApp(<DiscoverPage />, {
      api: { search: async (query) => ({ skills: [makeSkill(`matched-${query}`)], failures: [] }) },
    });
    const user = userEvent.setup();
    const input = screen.getByRole<HTMLInputElement>("searchbox");

    await user.type(input, "pd{Enter}");
    await screen.findByRole("button", { name: "matched-pd" });
    await user.type(input, "{Backspace}");
    expect(await screen.findByRole("heading", { name: "What should your agent learn?" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "matched-pd" })).toBeNull();
    expect(input.value).toBe("p");
  });

  it("asks again for a search that was only partly answered", async () => {
    const search = vi.fn(async (query: string): Promise<SearchResults> => ({
      skills: [makeSkill(`matched-${query}`)],
      failures: [{ registry: "clawHub", message: "ClawHub did not answer." }],
    }));
    renderApp(<DiscoverPage />, { api: { search } });
    const user = userEvent.setup();
    const input = screen.getByRole("searchbox");

    await user.type(input, "pdf{Enter}");
    await screen.findByRole("button", { name: "matched-pdf" });
    await user.type(input, "{Enter}");
    await waitFor(() => expect(search).toHaveBeenCalledTimes(2));
  });

  describe("while a directory is still searching", () => {
    const rows = () =>
      within(screen.getByRole("region", { name: "Search results" }))
        .getAllByRole("listitem")
        .map((row) => row.querySelector(".discover-row-trigger")?.textContent);

    /** A search that answers when the test says so. */
    function slowSearch() {
      const answer = { early: (_: SearchResults) => {}, all: (_: SearchResults) => {} };
      const search = (_: string, onEarly?: (found: SearchResults) => void) => {
        answer.early = (found) => onEarly?.(found);
        return new Promise<SearchResults>((resolve) => (answer.all = resolve));
      };
      return { answer, search };
    }
    const view = { name: "discover", query: "pdf" } as const;

    it("shows what the first one found, then the best order", async () => {
      const { answer, search } = slowSearch();
      renderApp(<DiscoverPage />, { api: { search }, view });

      act(() => answer.early(found("pdf-b")));
      expect(rows()).toEqual(["pdf-b"]);
      expect(screen.getByText("Searching")).toBeTruthy();

      await act(async () => answer.all(found("pdf-a", "pdf-b")));
      expect(rows()).toEqual(["pdf-a", "pdf-b"]);
      expect(screen.queryByText("Searching")).toBeNull();
      expect(screen.getByText("2 skills")).toBeTruthy();
    });

    it("does not move rows that have been there long enough to read", async () => {
      const { answer, search } = slowSearch();
      renderApp(<DiscoverPage />, { api: { search }, view });

      act(() => answer.early(found("pdf-b", "pdf-c")));
      await new Promise((resolve) => setTimeout(resolve, 550));
      await act(async () => answer.all(found("pdf-a", "pdf-c", "pdf-b")));
      expect(rows()).toEqual(["pdf-b", "pdf-c", "pdf-a"]);
    });

    it("starts with skills it has already seen", async () => {
      const { search } = slowSearch();
      const popular = async () => found("docx", "pdf-tools", "epdf").skills;
      renderApp(<DiscoverPage />, { api: { search, popular } });
      await screen.findByRole("button", { name: "docx" });

      await userEvent.type(screen.getByRole("searchbox"), "pdf{Enter}");
      expect(rows()).toEqual(["pdf-tools"]);

      // Every one of them is from "anthropics/skills".
      await userEvent.clear(screen.getByRole("searchbox"));
      await userEvent.type(screen.getByRole("searchbox"), "anthropics docx{Enter}");
      expect(rows()).toEqual(["docx"]);
      await userEvent.clear(screen.getByRole("searchbox"));
      await userEvent.type(screen.getByRole("searchbox"), "anthropics{Enter}");
      expect(within(screen.getByRole("region", { name: "Search results" })).queryByRole("button")).toBeNull();
    });
  });

  it("shows the popular list from the last start while a new one loads", async () => {
    const popular = async () => [makeSkill("saved-skill")];
    const first = renderApp(<DiscoverPage />, { api: { popular } });
    await screen.findByRole("button", { name: "saved-skill" });
    first.unmount();

    const again = vi.fn(async () => [makeSkill("newer-skill")]);
    const second = renderApp(<DiscoverPage />, { api: { popular: again } });
    expect(screen.getByRole("button", { name: "saved-skill" })).toBeTruthy();
    expect(again).toHaveBeenCalledTimes(1);
    await act(async () => {});
    expect(screen.queryByRole("button", { name: "newer-skill" })).toBeNull();
    second.unmount();

    renderApp(<DiscoverPage />);
    expect(screen.getByRole("button", { name: "newer-skill" })).toBeTruthy();
  });

  describe("categories", () => {
    it("opens a category, searches once with its first topic, and shows its heading and count", async () => {
      const search = vi.fn(async (query: string): Promise<SearchResults> => ({
        skills: [makeSkill(`skill-${query}`)],
        failures: [],
      }));

      renderApp(
        <>
          <DiscoverPage />
          <ViewProbe />
        </>,
        { api: { search, popular: async () => [] } },
      );

      const user = userEvent.setup();
      const nav = screen.getByRole("navigation", { name: "Categories" });
      await user.click(within(nav).getByRole("button", { name: "Web apps" }));

      expect(await screen.findByRole("heading", { level: 1, name: "Web apps" })).toBeTruthy();
      expect(search).toHaveBeenCalledTimes(1);
      expect(search).toHaveBeenCalledWith("react", expect.anything());
      expect(await screen.findByRole("button", { name: "skill-react" })).toBeTruthy();
      expect(screen.getByText("1 skill")).toBeTruthy();

      const topics = screen.getByRole("group", { name: "Topics" });
      expect(within(topics).getByRole("button", { name: "React", pressed: true })).toBeTruthy();
      expect(screen.getByText("1 result for React.")).toBeTruthy();
      expect(JSON.parse(screen.getByTestId("view").textContent ?? "")).toEqual({
        name: "discover",
        query: "",
        category: "web",
      });
    });

    it("switches topics, marks the chosen one pressed, and reuses cached topics without searching again", async () => {
      const search = vi.fn(async (query: string): Promise<SearchResults> => ({
        skills:
          query === "nextjs"
            ? [makeSkill("next-one"), makeSkill("next-two")]
            : [makeSkill(`skill-${query}`)],
        failures: [],
      }));

      renderApp(<DiscoverPage />, { api: { search, popular: async () => [] } });
      const user = userEvent.setup();

      await user.click(screen.getByRole("button", { name: "Web apps" }));
      await screen.findByRole("button", { name: "skill-react" });
      expect(search).toHaveBeenCalledTimes(1);

      const topics = screen.getByRole("group", { name: "Topics" });
      await user.click(within(topics).getByRole("button", { name: "Next.js" }));

      await screen.findByRole("button", { name: "next-one" });
      expect(search).toHaveBeenCalledTimes(2);
      expect(search).toHaveBeenLastCalledWith("nextjs", expect.anything());
      expect(within(topics).getByRole("button", { name: "Next.js", pressed: true })).toBeTruthy();
      expect(within(topics).getByRole("button", { name: "React", pressed: false })).toBeTruthy();
      expect(screen.getByText("2 skills")).toBeTruthy();
      expect(screen.getByText("2 results for Next.js.")).toBeTruthy();

      // Going back to React uses the cache and does not search again.
      await user.click(within(topics).getByRole("button", { name: "React" }));
      expect(await screen.findByRole("button", { name: "skill-react" })).toBeTruthy();
      expect(search).toHaveBeenCalledTimes(2);
      expect(screen.getByText("1 skill")).toBeTruthy();
    });

    it("returns home with All categories and Escape, restoring focus to the category button", async () => {
      const search = vi.fn(async (query: string): Promise<SearchResults> => ({
        skills: [makeSkill(`skill-${query}`)],
        failures: [],
      }));

      renderApp(<DiscoverPage />, { api: { search } });
      const user = userEvent.setup();

      await user.click(screen.getByRole("button", { name: "Design" }));
      await screen.findByRole("heading", { level: 1, name: "Design" });

      await user.click(screen.getByRole("button", { name: "All categories" }));
      expect(await screen.findByRole("heading", { name: "What should your agent learn?" })).toBeTruthy();
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Design" }));

      await user.click(screen.getByRole("button", { name: "Documents" }));
      await screen.findByRole("heading", { level: 1, name: "Documents" });

      await user.keyboard("{Escape}");
      expect(await screen.findByRole("heading", { name: "What should your agent learn?" })).toBeTruthy();
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Documents" }));
    });

    it("typing in a category shows typed results, clearing or Escape returns to the category, and a second Escape returns home", async () => {
      const search = vi.fn(async (query: string): Promise<SearchResults> => ({
        skills: [makeSkill(`skill-${query}`)],
        failures: [],
      }));

      renderApp(<DiscoverPage />, { api: { search } });
      const user = userEvent.setup();

      await user.click(screen.getByRole("button", { name: "Web apps" }));
      await screen.findByRole("button", { name: "skill-react" });
      await user.click(screen.getByRole("button", { name: "Vue" }));
      await screen.findByRole("button", { name: "skill-vue" });

      const input = screen.getByRole("searchbox", { name: /Search skills/i });
      await user.type(input, "pdf{Enter}");
      expect(await screen.findByRole("button", { name: "skill-pdf" })).toBeTruthy();
      expect(screen.queryByRole("heading", { level: 1, name: "Web apps" })).toBeNull();

      // Clear button returns to the same category and topic.
      await user.click(screen.getByRole("button", { name: "Clear search" }));
      expect(await screen.findByRole("heading", { level: 1, name: "Web apps" })).toBeTruthy();
      expect(screen.getByRole("button", { name: "Vue", pressed: true })).toBeTruthy();
      expect(screen.getByRole("button", { name: "skill-vue" })).toBeTruthy();

      // Type again, then Escape once returns to category, second Escape returns home.
      await user.type(input, "rust{Enter}");
      expect(await screen.findByRole("button", { name: "skill-rust" })).toBeTruthy();
      expect(screen.queryByRole("heading", { level: 1, name: "Web apps" })).toBeNull();

      await user.keyboard("{Escape}");
      expect(await screen.findByRole("heading", { level: 1, name: "Web apps" })).toBeTruthy();
      expect(screen.getByRole("button", { name: "Vue", pressed: true })).toBeTruthy();

      await user.keyboard("{Escape}");
      expect(await screen.findByRole("heading", { name: "What should your agent learn?" })).toBeTruthy();
    });

    it("keeps a topic that is chosen right after typing", async () => {
      const search = vi.fn(async (query: string) => found(`skill-${query}`));
      renderApp(<DiscoverPage />, { api: { search }, view: { name: "discover", query: "", category: "web" } });
      const input = screen.getByRole<HTMLInputElement>("searchbox");

      await userEvent.type(input, "pdf");
      await userEvent.click(screen.getByRole("button", { name: "Vue" }));
      expect(input.value).toBe("");
      await act(() => new Promise((resolve) => setTimeout(resolve, 250)));
      expect(screen.getByRole("button", { name: "Vue", pressed: true })).toBeTruthy();
      expect(search.mock.calls.map(([query]) => query)).toEqual(["react", "vue"]);
    });

    it("joins a search that is still running", async () => {
      const answers = new Map<string, (results: SearchResults) => void>();
      const search = vi.fn((query: string) => new Promise<SearchResults>((resolve) => answers.set(query, resolve)));
      renderApp(<DiscoverPage />, { api: { search }, view: { name: "discover", query: "", category: "web" } });

      await userEvent.click(screen.getByRole("button", { name: "Vue" }));
      await userEvent.click(screen.getByRole("button", { name: "React" }));
      expect(search).toHaveBeenCalledTimes(2);
      await act(async () => answers.get("vue")!(found("skill-vue")));
      expect(screen.queryByRole("button", { name: "skill-vue" })).toBeNull();
      await act(async () => answers.get("react")!(found("skill-react")));
      expect(screen.getByRole("button", { name: "skill-react" })).toBeTruthy();
    });

    it("keeps a partly answered topic, and asks again only with Retry", async () => {
      const search = vi
        .fn<(query: string) => Promise<SearchResults>>()
        .mockImplementation(async (query) => found(`skill-${query}`))
        .mockResolvedValueOnce({
          ...found("some-react"),
          failures: [{ registry: "clawHub", message: "ClawHub did not answer." }],
        });
      renderApp(<DiscoverPage />, { api: { search }, view: { name: "discover", query: "", category: "web" } });

      await screen.findByRole("button", { name: "some-react" });
      await userEvent.click(screen.getByRole("button", { name: "Vue" }));
      await userEvent.click(screen.getByRole("button", { name: "React" }));
      expect(await screen.findByRole("button", { name: "some-react" })).toBeTruthy();
      expect(search).toHaveBeenCalledTimes(2);

      await userEvent.click(screen.getByRole("button", { name: "Retry" }));
      expect(await screen.findByRole("button", { name: "skill-react" })).toBeTruthy();
      expect(screen.getByRole("button", { name: "some-react" })).toBeTruthy();
      expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    });

    it("keeps the popular list that arrives while a category is open", async () => {
      let answer = (_: SkillSummary[]) => {};
      const popular = vi.fn(() => new Promise<SkillSummary[]>((resolve) => (answer = resolve)));
      renderApp(<DiscoverPage />, { api: { popular } });

      await userEvent.click(screen.getByRole("button", { name: "Design" }));
      await act(async () => answer(found("liked-skill").skills));
      await userEvent.click(screen.getByRole("button", { name: "All categories" }));
      expect(screen.getByRole("button", { name: "liked-skill" })).toBeTruthy();
      expect(popular).toHaveBeenCalledTimes(1);
    });
  });
});
