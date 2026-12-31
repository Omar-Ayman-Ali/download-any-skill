import { type Api, toSkillError } from "../lib/api";
import { refKey } from "../lib/format";
import type { SearchResults, SkillRef, SkillSummary } from "../lib/types";

/** After this long, someone may be reading the rows, so new results no longer move them. */
const READING_MS = 500;

/** A search that has no answer yet. It goes on when its page is left, and coming back joins it. */
export interface RunningSearch {
  /** What was found so far. */
  results: SearchResults;
  /** How many rows at the top keep their place, because someone has seen them. */
  fixed: number;
  /** The page that shows it, while that is open. */
  viewer: { rowsOnScreen(): number; show(results: SearchResults): void } | null;
  /** Everything that was found. */
  done: Promise<SearchResults>;
}

export interface PopularCache {
  items: SkillSummary[];
  nextPage: number;
  hasMore: boolean;
}

export interface DiscoverCache {
  searches: Map<string, SearchResults>;
  running: Map<string, RunningSearch>;
  popular: PopularCache | null;
  popularRequest: Promise<PopularCache> | null;
  /** The popular list is from an earlier start, so it needs a fresh copy for the next one. */
  popularIsSaved: boolean;
  descriptions: Map<string, string | null>;
  describeInFlight: Map<string, Promise<string | null>>;
  describePausedUntil: number;
  visibleCounts: Map<string, number>;
  /** How tall the content of each row was, so that Back finds the same row in the same place. */
  rowHeights: Map<string, number>;
  /** True once the home category index has played its opening rise. */
  homeIndexShown: boolean;
}

const MAX_SEARCH_CACHE = 50;
const RATE_LIMIT_PAUSE_MS = 60_000;

const caches = new WeakMap<Api, DiscoverCache>();

export function getDiscoverCache(api: Api): DiscoverCache {
  let cache = caches.get(api);
  if (!cache) {
    const saved = savedPopular();
    cache = {
      searches: new Map(),
      running: new Map(),
      popular: saved && { items: saved, nextPage: 1, hasMore: true },
      popularRequest: null,
      popularIsSaved: saved !== null,
      descriptions: new Map(),
      describeInFlight: new Map(),
      describePausedUntil: 0,
      visibleCounts: new Map(),
      rowHeights: new Map(),
      homeIndexShown: false,
    };
    caches.set(api, cache);
  }
  return cache;
}

export function dedupeSkills(skills: SkillSummary[]): SkillSummary[] {
  const seen = new Set<string>();
  return skills.filter((skill) => {
    const key = refKey(skill.ref);
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

const POPULAR_KEY = "popular-skills-1";
const POPULAR_MAX_AGE_MS = 7 * 24 * 60 * 60 * 1000;

/** The list takes seconds to load, so it is kept for the next start. */
function savePopular(items: SkillSummary[]) {
  if (items.length === 0) return;
  try {
    localStorage.setItem(POPULAR_KEY, JSON.stringify({ savedAt: Date.now(), items }));
  } catch {
    // Without storage the next start only loads it again.
  }
}

function savedPopular(): SkillSummary[] | null {
  try {
    const saved = JSON.parse(localStorage.getItem(POPULAR_KEY) ?? "null");
    return saved && Date.now() - saved.savedAt < POPULAR_MAX_AGE_MS ? saved.items : null;
  } catch {
    return null;
  }
}

/** The first page of popular skills. Asked for once, even if the page that needs it closes and opens again. */
export function loadPopular(api: Api): Promise<PopularCache> {
  const cache = getDiscoverCache(api);
  cache.popularRequest ??= api
    .popular(0)
    .then((page) => {
      const items = dedupeSkills(page);
      savePopular(items);
      cache.popular = { items, nextPage: 1, hasMore: items.length > 0 };
      return cache.popular;
    })
    .finally(() => {
      cache.popularRequest = null;
    });
  return cache.popularRequest;
}

/** Gets a fresh list for the next start only. Swapping it now would move the rows. */
export function renewSavedPopular(api: Api) {
  const cache = getDiscoverCache(api);
  if (!cache.popularIsSaved) return;
  cache.popularIsSaved = false;
  api.popular(0).then(
    (page) => savePopular(dedupeSkills(page)),
    () => {},
  );
}

function* seenSkills(cache: DiscoverCache) {
  yield* cache.popular?.items ?? [];
  for (const { skills } of cache.searches.values()) yield* skills;
}

export function seenSkill(cache: DiscoverCache, ref: SkillRef): SkillSummary | undefined {
  const key = refKey(ref);
  for (const skill of seenSkills(cache)) if (refKey(skill.ref) === key) return skill;
}

const MAX_KNOWN_MATCHES = 4;
/** Lower case, with a space before every word, so " rust" is in "rust-tips" but not in "crust". */
const wordsOf = (text: string) => ` ${text.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, " ").trim()}`;

/**
 * Skills seen earlier that fit `query`, to show while the directories are still searching. Only a
 * few, so that the best real result is still on screen when it arrives below them.
 */
export function knownMatches(cache: DiscoverCache, query: string): SkillSummary[] {
  const words = wordsOf(query).split(/(?= )/);
  if (words.join("").length < 3) return [];
  const found = new Map<string, SkillSummary>();
  for (const skill of seenSkills(cache)) {
    const name = wordsOf(`${skill.name} ${skill.ref.slug}`);
    const source = wordsOf(skill.ref.source);
    // The source only narrows it down: "agent" should not find everything in "agent-skills".
    const fits = words.every((word) => name.includes(word) || source.includes(word));
    if (fits && words.some((word) => name.includes(word))) found.set(refKey(skill.ref), skill);
  }
  const isExact = (skill: SkillSummary) => Number(skill.name.toLowerCase() === query.toLowerCase());
  return [...found.values()]
    .sort((a, b) => isExact(b) - isExact(a) || (b.installs ?? 0) - (a.installs ?? 0))
    .slice(0, MAX_KNOWN_MATCHES);
}

/** Searches the directories, or joins the search for the same words that is still running. */
export function startSearch(api: Api, query: string): RunningSearch {
  const cache = getDiscoverCache(api);
  const running = cache.running.get(query);
  if (running) return running;

  // An earlier answer is here only when a directory was missing from it. Its rows stay.
  const partial = cache.searches.get(query);
  let changedAt = partial ? 0 : Date.now();
  let finished = false;
  const state: Omit<RunningSearch, "done"> = {
    results: partial ?? { skills: knownMatches(cache, query), failures: [] },
    fixed: 0,
    viewer: null,
  };
  const add = (found: SkillSummary[]) => {
    if (state.viewer && Date.now() - changedAt > READING_MS) state.fixed = state.viewer.rowsOnScreen();
    changedAt = Date.now();
    const { skills, failures } = state.results;
    state.results = { skills: dedupeSkills([...skills.slice(0, state.fixed), ...found, ...skills]), failures };
  };
  const done = api
    .search(query, (early) => {
      if (finished) return;
      add(early.skills);
      state.viewer?.show(state.results);
    })
    .then(({ skills, failures }) => {
      if (skills.length === 0 && failures.length > 0) {
        throw new Error([...new Set(failures.map((failure) => failure.message))].join(" "));
      }
      add(skills);
      const results = { skills: state.results.skills, failures };
      rememberSearch(cache, query, results);
      return results;
    })
    .finally(() => {
      finished = true;
      cache.running.delete(query);
    });
  const search = Object.assign(state, { done });
  cache.running.set(query, search);
  return search;
}

function rememberSearch(cache: DiscoverCache, query: string, results: SearchResults) {
  if (cache.searches.has(query)) cache.searches.delete(query);
  cache.searches.set(query, results);
  if (cache.searches.size > MAX_SEARCH_CACHE) {
    const oldest = cache.searches.keys().next().value;
    if (oldest !== undefined) cache.searches.delete(oldest);
  }
}

export function isDescribePaused(cache: DiscoverCache): boolean {
  return Date.now() < cache.describePausedUntil;
}

export function fetchDescription(api: Api, skill: SkillRef): Promise<string | null> {
  const cache = getDiscoverCache(api);
  const key = refKey(skill);
  if (cache.descriptions.has(key)) {
    return Promise.resolve(cache.descriptions.get(key) ?? null);
  }
  if (isDescribePaused(cache)) {
    return Promise.resolve(null);
  }
  const pending = cache.describeInFlight.get(key);
  if (pending) return pending;

  const request = api
    .describe(skill)
    .then((text) => {
      const cleaned = text?.trim() ? text.trim() : null;
      cache.descriptions.set(key, cleaned);
      return cleaned;
    })
    .catch((error) => {
      if (toSkillError(error).kind === "rateLimited") {
        cache.describePausedUntil = Date.now() + RATE_LIMIT_PAUSE_MS;
      }
      return null;
    })
    .finally(() => {
      cache.describeInFlight.delete(key);
    });

  cache.describeInFlight.set(key, request);
  return request;
}
