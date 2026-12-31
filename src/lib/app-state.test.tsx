import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { InstallButton } from "../ui/InstallButton";
import { useApp } from "./app-state";
import { createMockApi } from "./mock";
import { renderApp } from "./test-render";
import type { Agent, SkillError, SkillRef, Tool } from "./types";

const skill = (slug: string, source = "anthropics/skills"): SkillRef => ({ registry: "skillsSh", source, slug });
const conflict = (message: string): SkillError => ({ kind: "conflict", message });
const dialog = () => screen.findByRole("dialog", { hidden: true });
const press = async (name: string) =>
  userEvent.click(within(await dialog()).getByRole("button", { name, hidden: true }));

describe("installing", () => {
  it("asks one question at a time and finishes both installs", async () => {
    const mock = createMockApi(0);
    renderApp(
      <>
        <InstallButton skill={skill("pdf")} name="pdf" />
        <InstallButton skill={skill("canvas-design")} name="canvas-design" />
      </>,
      {
        api: {
          ...mock,
          install: async (ref, options) => {
            if (!options.replace) throw conflict(`You already have ${ref.slug}.`);
            return mock.install(ref, options);
          },
        },
      },
    );
    await userEvent.click(screen.getByRole("button", { name: "Install pdf" }));
    await userEvent.click(screen.getByRole("button", { name: "Install canvas-design" }));

    expect((await dialog()).textContent).toContain("You already have pdf.");
    await press("Replace");
    await waitFor(async () => expect((await dialog()).textContent).toContain("You already have canvas-design."));
    await press("Cancel");

    await waitFor(() => expect(screen.queryByRole("dialog", { hidden: true })).toBeNull());
    expect(await screen.findByRole("button", { name: "pdf is installed" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Install canvas-design" })).toBeTruthy();
  });

  it.each<[Tool, Agent[]]>([
    ["codex", ["claude", "codex"]],
    ["t3Code", ["claude", "codex", "antigravity"]],
  ])("offers the install again after %s is selected too", async (tool, folders) => {
    function Also() {
      const { settings, updateSettings } = useApp();
      return (
        <button type="button" onClick={() => void updateSettings({ ...settings, installTo: ["claude", tool] })}>
          also
        </button>
      );
    }
    const { api } = renderApp(
      <>
        <InstallButton skill={skill("pdf")} name="pdf" />
        <Also />
      </>,
    );
    await userEvent.click(screen.getByRole("button", { name: "Install pdf" }));
    await screen.findByRole("button", { name: "pdf is installed" });

    await userEvent.click(screen.getByRole("button", { name: "also" }));
    await userEvent.click(await screen.findByRole("button", { name: "Install pdf" }));
    expect(await screen.findByRole("button", { name: "pdf is installed" })).toBeTruthy();
    const pdf = (await api.listInstalled()).find((item) => item.id === "pdf");
    expect(pdf?.placements.map((place) => place.agent)).toEqual(folders);
  });

  it("says when files are missing and keeps that message on screen", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const mock = createMockApi(0);
    renderApp(<InstallButton skill={skill("pdf")} name="pdf" />, {
      api: { ...mock, install: async (...args) => ({ ...(await mock.install(...args)), complete: false }) },
    });
    act(() => screen.getByRole("button", { name: "Install pdf" }).click());
    const text = /pdf is installed, but some of its files are missing/;
    await screen.findByText(text);
    act(() => void vi.advanceTimersByTime(10_000));
    expect(screen.getByText(text)).toBeTruthy();
    vi.useRealTimers();
  });

  it("keeps a problem on screen when later messages arrive", async () => {
    function Say() {
      const { notify } = useApp();
      return (
        <>
          <button type="button" onClick={() => notify({ tone: "warning", text: "problem" })}>
            warn
          </button>
          <button type="button" onClick={() => notify({ tone: "success", text: "fine" })}>
            ok
          </button>
        </>
      );
    }
    renderApp(<Say />);
    await userEvent.click(screen.getByRole("button", { name: "warn" }));
    for (let i = 0; i < 4; i++) await userEvent.click(screen.getByRole("button", { name: "ok" }));
    expect(screen.getByText("problem")).toBeTruthy();
    expect(screen.getAllByText("fine")).toHaveLength(2);
  });

  it("takes a message away after a click on its close button", async () => {
    renderApp(<InstallButton skill={skill("pdf")} name="pdf" />);
    await userEvent.click(screen.getByRole("button", { name: "Install pdf" }));
    const message = await screen.findByText("pdf is installed");
    await userEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(message.isConnected).toBe(false));
  });

  it("keeps keyboard focus on the button", async () => {
    renderApp(<InstallButton skill={skill("pdf")} name="pdf" />);
    await userEvent.click(screen.getByRole("button", { name: "Install pdf" }));
    expect(document.activeElement).toBe(await screen.findByRole("button", { name: "pdf is installed" }));
  });
});

describe("moving between pages", () => {
  it("keeps the My skills filter on Back and moves focus to the new page", async () => {
    renderApp(<App />, { view: { name: "library", filter: "" } });
    await userEvent.type(await screen.findByRole("searchbox", { name: "Filter skills" }), "human");
    await userEvent.click(screen.getByRole("button", { name: "Claude Code, 1 skill" }));
    await userEvent.click(within(screen.getByRole("main")).getByRole("button", { name: "humanizer" }));
    expect(document.activeElement).toBe(screen.getByRole("main"));

    await userEvent.click(await screen.findByRole("button", { name: "Back" }));
    const filter = await screen.findByRole<HTMLInputElement>("searchbox", { name: "Filter skills" });
    expect(filter.value).toBe("human");
    expect(screen.getByRole("button", { name: "Claude Code, 1 skill" }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.queryByRole("button", { name: "tdd" })).toBeNull();
  });

  it("returns to the scroll position of that page, not of an earlier one", async () => {
    renderApp(<App />, { view: { name: "library", filter: "" } });
    const main = screen.getByRole("main");
    const scrollTo = vi.fn();
    main.scrollTo = scrollTo;
    const open = async () => userEvent.click(await within(main).findByRole("button", { name: "humanizer" }));
    const back = async () => userEvent.click(await screen.findByRole("button", { name: "Back" }));
    const scroll = (top: number) => {
      main.scrollTop = top;
      fireEvent.scroll(main);
    };

    scroll(300);
    await open();
    scroll(500);
    await back();
    expect(scrollTo).toHaveBeenLastCalledWith(0, 300);

    // Settings now sits where the scrolled skill page was.
    await userEvent.click(screen.getByRole("button", { name: "Settings" }));
    await userEvent.click(screen.getByRole("button", { name: /^My skills/ }));
    await userEvent.click(await within(main).findByRole("button", { name: "humanizer" }));
    await back();
    expect(scrollTo).toHaveBeenLastCalledWith(0, 0);
  });
});
