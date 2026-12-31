import { ArrowUp, CircleAlert, Search, X } from "lucide-react";
import {
  type FormEvent,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { toSkillError } from "../lib/api";
import { useApp, type View } from "../lib/app-state";
import { registryName } from "../lib/format";
import { useBoxGlide, useIconFlight } from "../lib/motion";
import type { Registry, SearchResults, SkillError } from "../lib/types";
import { Button } from "../ui/Button";
import { Notice } from "../ui/Notice";
import { Spinner } from "../ui/Spinner";
import { getDiscoverCache, startSearch } from "./cache";
import { findCategory, findTopic } from "./categories";
import { CategoryHeader } from "./CategoryHeader";
import { CategoryIndex } from "./CategoryIndex";
import { PopularSkills } from "./PopularSkills";
import { SkillList, SkillListSkeleton } from "./SkillList";

const DEBOUNCE_MS = 200;

type DiscoverMode = "home" | "category" | "results";

interface SearchState {
  query: string;
  results: SearchResults | null;
  error: SkillError | null;
  loading: boolean;
  /** Its rows have just been found. Not when they were already here. */
  fresh: boolean;
}

function rowsOnScreen(list: HTMLElement | null): number {
  return [...(list?.children ?? [])].filter((row) => row.getBoundingClientRect().top < innerHeight).length;
}

function formatPartialFailure(failures: { registry: Registry; message: string }[]): string | null {
  if (failures.length === 0) return null;
  const failedRegistries = new Set(failures.map((item) => item.registry));
  if (failedRegistries.size === 1) {
    if (failedRegistries.has("clawHub")) {
      return "ClawHub did not answer. Showing results from skills.sh.";
    }
    if (failedRegistries.has("skillsSh")) {
      return "skills.sh did not answer. Showing results from ClawHub.";
    }
    const only = failures[0]!;
    return only.message || `${registryName[only.registry]} did not answer.`;
  }
  return failures.map((item) => item.message).filter(Boolean).join(" ");
}

function isTypingInField(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target.isContentEditable;
}

export function DiscoverPage() {
  const { api, view, depth, canGoBack, go, back } = useApp();
  const cache = getDiscoverCache(api);
  const viewQuery = view.name === "discover" ? view.query : "";
  const viewCategory = view.name === "discover" ? view.category : undefined;
  const viewTopic = view.name === "discover" ? view.topic : undefined;

  const typedQuery = viewQuery.trim().length >= 2 ? viewQuery.trim() : "";
  const category = findCategory(viewCategory);
  const activeTopic = category ? findTopic(category, viewTopic) : undefined;
  const mode: DiscoverMode = typedQuery ? "results" : category ? "category" : "home";
  const activeQuery = typedQuery || activeTopic?.[1] || "";
  const isSearching = mode !== "home";
  const topicIndex = category && activeTopic ? category.topics.indexOf(activeTopic) : -1;

  const containerRef = useRef<HTMLDivElement>(null);
  const formRef = useRef<HTMLFormElement>(null);
  useBoxGlide(formRef, isSearching);
  useIconFlight(containerRef, mode === "category" ? category?.id : undefined);

  const transitionRef = useRef<{
    mode: DiscoverMode;
    categoryId: string | undefined;
    topicIndex: number;
    returningFrom: string | undefined;
    opened: boolean;
    topicSlide: "" | "in" | "back";
  }>({
    mode,
    categoryId: category?.id,
    topicIndex,
    returningFrom: undefined,
    opened: false,
    topicSlide: "",
  });
  if (
    transitionRef.current.mode !== mode ||
    transitionRef.current.categoryId !== category?.id ||
    transitionRef.current.topicIndex !== topicIndex
  ) {
    const prev = transitionRef.current;
    const returningFrom = mode === "home" && prev.mode === "category" ? prev.categoryId : undefined;
    const topicSlide =
      mode === "category" &&
      prev.mode === "category" &&
      prev.categoryId === category?.id &&
      prev.topicIndex !== topicIndex
        ? topicIndex > prev.topicIndex
          ? "in"
          : "back"
        : "";
    transitionRef.current = {
      mode,
      categoryId: category?.id,
      topicIndex,
      returningFrom,
      opened: mode === "category" && prev.mode === "home",
      topicSlide,
    };
  }
  const { returningFrom, opened, topicSlide } = transitionRef.current;

  const inputRef = useRef<HTMLInputElement>(null);
  const resultsRef = useRef<HTMLUListElement>(null);
  const debounceRef = useRef<number | null>(null);
  const forceSearchRef = useRef(false);

  const [draft, setDraft] = useState(viewQuery);

  // Search state
  const [searchState, setSearchState] = useState<SearchState>(() => {
    const cached = activeQuery ? cache.searches.get(activeQuery) : undefined;
    return {
      query: activeQuery,
      results: cached ?? null,
      error: null,
      loading: Boolean(activeQuery && !cached),
      fresh: false,
    };
  });
  const [searchRetryTick, setSearchRetryTick] = useState(0);

  const cachedForActive = activeQuery ? cache.searches.get(activeQuery) : undefined;
  const effectiveSearchLoading =
    isSearching && (searchState.query === activeQuery ? searchState.loading : !cachedForActive);
  const effectiveSearchError =
    isSearching && searchState.query === activeQuery ? searchState.error : null;
  const effectiveSearchResults = isSearching
    ? searchState.query === activeQuery
      ? searchState.results
      : (cachedForActive ?? null)
    : null;

  const clearDebounce = useCallback(() => {
    if (debounceRef.current !== null) {
      window.clearTimeout(debounceRef.current);
      debounceRef.current = null;
    }
  }, []);

  useEffect(() => clearDebounce, [clearDebounce]);

  // The box follows every page except the ones that typing in it opened.
  const followedView = useRef(view);
  useLayoutEffect(() => {
    if (view === followedView.current) return;
    followedView.current = view;
    clearDebounce();
    setDraft(viewQuery);
  }, [clearDebounce, view, viewQuery]);

  const commitQuery = useCallback(
    (query: string) => {
      if (query === viewQuery) return;
      const next: View = {
        name: "discover",
        query,
        ...(viewCategory ? { category: viewCategory } : {}),
        ...(viewTopic ? { topic: viewTopic } : {}),
      };
      followedView.current = next;
      go(next, { replace: true });
    },
    [go, viewCategory, viewQuery, viewTopic],
  );

  const clearSearch = useCallback(() => {
    clearDebounce();
    setDraft("");
    commitQuery("");
  }, [clearDebounce, commitQuery]);

  const openCategory = useCallback(
    (categoryId: string) => go({ name: "discover", query: "", category: categoryId }),
    [go],
  );

  const selectTopic = (search: string) => {
    if (!category) return;
    if (search === activeTopic?.[1]) clearSearch();
    else go({ name: "discover", query: "", category: category.id, topic: search }, { replace: true });
  };

  const leaveCategory = useCallback(() => {
    if (canGoBack) back();
    else go({ name: "discover", query: "" }, { replace: true });
  }, [back, canGoBack, go]);

  const retrySearch = useCallback(() => {
    forceSearchRef.current = true;
    setSearchRetryTick((tick) => tick + 1);
  }, []);

  // Run search when activeQuery or retry tick changes. Before painting, so that the old rows make
  // way for known matches without an empty moment.
  useLayoutEffect(() => {
    if (!activeQuery) {
      setSearchState({ query: "", results: null, error: null, loading: false, fresh: false });
      return;
    }

    const force = forceSearchRef.current;
    forceSearchRef.current = false;
    const cached = cache.searches.get(activeQuery);
    if (cached && !force) {
      setSearchState({ query: activeQuery, results: cached, error: null, loading: false, fresh: false });
      return;
    }

    // Rows only arrive one after another for a topic, because nothing should move while typing.
    const state = { query: activeQuery, error: null, fresh: !typedQuery };
    const show = (results: SearchResults) =>
      setSearchState({ ...state, results: results.skills.length > 0 ? results : null, loading: true });
    const search = startSearch(api, activeQuery);
    const viewer = { show, rowsOnScreen: () => rowsOnScreen(resultsRef.current) };
    search.viewer = viewer;
    show(search.results);

    let left = false;
    search.done.then(
      (results) => {
        if (!left) setSearchState({ ...state, results, loading: false });
      },
      (error) => {
        if (!left) setSearchState({ ...state, results: null, error: toSkillError(error), loading: false });
      },
    );
    return () => {
      left = true;
      // Coming back from a skill shows the same rows in the same place.
      search.fixed = search.results.skills.length;
      if (search.viewer === viewer) search.viewer = null;
    };
  }, [activeQuery, api, cache, searchRetryTick]);

  // A new search or topic starts at the top, only when depth stayed the same so Back keeps its scroll.
  const shownRef = useRef({ query: activeQuery, depth });
  useEffect(() => {
    const prev = shownRef.current;
    shownRef.current = { query: activeQuery, depth };
    if (prev.depth !== depth || prev.query === activeQuery) return;
    containerRef.current?.closest(".main")?.scrollTo?.(0, 0);
  }, [activeQuery, depth]);

  // Runs after App's layout-effect focus call so keyboard users land back on the category they opened.
  useEffect(() => {
    if (mode !== "home" || !returningFrom) return;
    containerRef.current
      ?.querySelector<HTMLButtonElement>(`[data-category="${returningFrom}"]`)
      ?.focus({ preventScroll: true });
  }, [mode, returningFrom]);

  // Keyboard shortcuts: / or Ctrl/Cmd+K focuses search, Escape clears search or leaves category.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (document.querySelector("dialog[open]")) return;

      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        if (isTypingInField(event.target) && event.target !== inputRef.current) return;
        event.preventDefault();
        inputRef.current?.focus();
        inputRef.current?.select();
        return;
      }

      if (event.key === "/" && !event.metaKey && !event.ctrlKey && !event.altKey) {
        if (isTypingInField(event.target)) return;
        event.preventDefault();
        inputRef.current?.focus();
        return;
      }

      if (event.key === "Escape") {
        if (isTypingInField(event.target) && event.target !== inputRef.current) return;
        if (draft.length > 0 || typedQuery.length > 0) {
          event.preventDefault();
          clearSearch();
        } else if (mode === "category") {
          event.preventDefault();
          leaveCategory();
        }
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [clearSearch, draft.length, leaveCategory, mode, typedQuery.length]);

  const handleInputChange = (next: string) => {
    setDraft(next);
    clearDebounce();
    const trimmed = next.trim();
    if (trimmed.length < 2) {
      commitQuery("");
      return;
    }
    debounceRef.current = window.setTimeout(() => {
      debounceRef.current = null;
      commitQuery(trimmed);
    }, DEBOUNCE_MS);
  };

  const handleSubmit = (event: FormEvent) => {
    event.preventDefault();
    clearDebounce();
    const trimmed = draft.trim();
    if (trimmed.length === 0) {
      clearSearch();
      return;
    }
    if (trimmed.length < 2) return;
    if (trimmed === typedQuery) {
      if (effectiveSearchLoading) return;
      if (effectiveSearchError || !effectiveSearchResults || effectiveSearchResults.failures.length > 0) {
        retrySearch();
      }
      return;
    }
    commitQuery(trimmed);
  };

  const partialFailureText = useMemo(
    () => (effectiveSearchResults ? formatPartialFailure(effectiveSearchResults.failures) : null),
    [effectiveSearchResults],
  );

  const announcementLabel = mode === "category" && activeTopic ? activeTopic[0] : activeQuery;

  const announcement = useMemo(() => {
    if (!isSearching || effectiveSearchLoading) return "";
    if (effectiveSearchError) return `Search failed. ${effectiveSearchError.message}`;
    if (!effectiveSearchResults) return "";
    const count = effectiveSearchResults.skills.length;
    const summary =
      count === 0
        ? `No skills found for ${announcementLabel}.`
        : count === 1
          ? `1 result for ${announcementLabel}.`
          : `${count} results for ${announcementLabel}.`;
    return partialFailureText ? `${summary} ${partialFailureText}` : summary;
  }, [
    announcementLabel,
    effectiveSearchError,
    effectiveSearchLoading,
    effectiveSearchResults,
    isSearching,
    partialFailureText,
  ]);

  const resultsWrapperKey =
    mode === "category" && category && activeTopic ? `${category.id}:${activeTopic[1]}` : "typed";
  const resultsWrapperClass =
    mode === "category" && topicSlide ? `discover-results-body discover-topic-${topicSlide}` : "discover-results-body";
  return (
    <div
      ref={containerRef}
      className={`discover-page discover-mode-${mode}`}
    >
      <div className="discover-hero">
        {mode === "home" && <h1 className="discover-greeting">What should your agent learn?</h1>}

        <form ref={formRef} className="discover-search-form" role="search" onSubmit={handleSubmit}>
          <div className="discover-search-box">
            <Search size={18} className="discover-search-icon" aria-hidden />
            <input
              ref={inputRef}
              type="search"
              className="discover-search-input"
              value={draft}
              onChange={(event) => handleInputChange(event.target.value)}
              placeholder="Search skills or paste a GitHub link"
              aria-label="Search skills or paste a GitHub link"
              autoComplete="off"
              spellCheck={false}
            />
            {draft.length > 0 && (
              <button
                type="button"
                className="discover-clear"
                aria-label="Clear search"
                onClick={() => {
                  clearSearch();
                  inputRef.current?.focus();
                }}
              >
                <X size={16} aria-hidden />
              </button>
            )}
            <button type="submit" className="discover-submit" aria-label="Search">
              <ArrowUp size={18} strokeWidth={2.2} aria-hidden />
            </button>
          </div>
        </form>
      </div>

      {mode === "home" && (
        <CategoryIndex
          cache={cache}
          returningFrom={returningFrom}
          onSelect={openCategory}
        />
      )}

      {mode === "category" && category && activeTopic && (
        <CategoryHeader
          key={category.id}
          category={category}
          activeTopic={activeTopic}
          opened={opened}
          onBack={leaveCategory}
          onSelectTopic={selectTopic}
        />
      )}

      <p className="visually-hidden" role="status" aria-live="polite" aria-atomic="true">
        {announcement}
      </p>

      {isSearching ? (
        <section
          key="results"
          className="discover-section"
          aria-label={mode === "category" && activeTopic ? `${activeTopic[0]} skills` : "Search results"}
        >
          <div key={resultsWrapperKey} className={resultsWrapperClass}>
            <div className="discover-status" aria-hidden="true">
              {effectiveSearchLoading ? (
                <span className="discover-status-loading">
                  <Spinner />
                  Searching
                </span>
              ) : !effectiveSearchError && effectiveSearchResults && effectiveSearchResults.skills.length > 0 ? (
                <span className="discover-status-count">
                  {effectiveSearchResults.skills.length}{" "}
                  {effectiveSearchResults.skills.length === 1 ? "skill" : "skills"}
                </span>
              ) : null}
            </div>

            {effectiveSearchLoading && !effectiveSearchResults ? (
              <SkillListSkeleton label="Loading search results" />
            ) : effectiveSearchError ? (
              <Notice
                title={
                  effectiveSearchError.kind === "offline"
                    ? "You appear to be offline"
                    : "Search did not complete"
                }
                alert
                action={
                  <Button variant="secondary" onClick={retrySearch}>
                    Retry
                  </Button>
                }
              >
                {effectiveSearchError.message}
              </Notice>
            ) : effectiveSearchResults ? (
              <>
                {partialFailureText && (
                  <p className="discover-partial">
                    <CircleAlert size={15} aria-hidden />
                    <span>{partialFailureText}</span>
                    <Button variant="ghost" size="small" onClick={retrySearch}>
                      Retry
                    </Button>
                  </p>
                )}

                {effectiveSearchResults.skills.length === 0 ? (
                  <Notice title="No skills found">
                    {mode === "category"
                      ? "Try another topic, or search above."
                      : "Try another search term, or paste a GitHub link such as owner/repo into the search box."}
                  </Notice>
                ) : (
                  <SkillList
                    skills={effectiveSearchResults.skills}
                    name={activeQuery}
                    fresh={searchState.query === activeQuery && searchState.fresh}
                    listRef={resultsRef}
                  />
                )}
              </>
            ) : null}
          </div>
        </section>
      ) : (
        <PopularSkills />
      )}
    </div>
  );
}
