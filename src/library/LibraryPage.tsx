import { Search, Trash2, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { useApp } from "../lib/app-state";
import { agents, toolName } from "../lib/format";
import { useListGlide, usePillGlide } from "../lib/motion";
import type { Agent, InstalledSkill } from "../lib/types";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { Notice } from "../ui/Notice";

const SKELETON_DELAY_MS = 150;

function skillAgents(skill: InstalledSkill): Agent[] {
  const seen = new Set(skill.placements.map((place) => place.agent));
  return agents.filter((agent) => seen.has(agent));
}

function skillCountLabel(name: string, count: number): string {
  return `${name}, ${count} ${count === 1 ? "skill" : "skills"}`;
}

export function LibraryPage() {
  const { view, installed, installedError, refreshInstalled, go, remove } = useApp();
  // The filters live in the view so that going back restores them.
  const { filter: query, tool } = view.name === "library" ? view : { filter: "", tool: undefined };
  const setFilters = (filter: string, tool?: Agent) => go({ name: "library", filter, tool }, { replace: true });
  const setQuery = (filter: string) => setFilters(filter, tool);
  const [showSkeleton, setShowSkeleton] = useState(false);
  const list = useRef<HTMLUListElement>(null);

  useEffect(() => {
    if (installed !== null || installedError) {
      setShowSkeleton(false);
      return;
    }
    const timer = setTimeout(() => setShowSkeleton(true), SKELETON_DELAY_MS);
    return () => clearTimeout(timer);
  }, [installed, installedError]);

  const presentAgents = useMemo(() => {
    if (!installed) return [];
    const seen = new Set(installed.flatMap((skill) => skill.placements.map((place) => place.agent)));
    return agents.filter((agent) => seen.has(agent));
  }, [installed]);

  const activeAgent = tool && presentAgents.includes(tool) ? tool : "all";
  const filters = useRef<HTMLDivElement>(null);
  usePillGlide(filters, ".library-filter-active", activeAgent);
  const glideKey = useMemo(() => ({ installed, activeAgent }), [installed, activeAgent]);
  useListGlide(list, glideKey);

  const textFiltered = useMemo(() => {
    if (!installed) return [];
    const needle = query.trim().toLowerCase();
    if (!needle) return installed;
    return installed.filter((skill) => `${skill.name} ${skill.description}`.toLowerCase().includes(needle));
  }, [installed, query]);

  const toolCounts = useMemo(() => {
    const counts = new Map<Agent | "all", number>();
    counts.set("all", textFiltered.length);
    for (const agent of presentAgents) counts.set(agent, 0);
    for (const skill of textFiltered) {
      const seen = new Set(skill.placements.map((place) => place.agent));
      for (const agent of seen) {
        counts.set(agent, (counts.get(agent) ?? 0) + 1);
      }
    }
    return counts;
  }, [textFiltered, presentAgents]);

  const filtered = useMemo(() => {
    if (activeAgent === "all") return textFiltered;
    return textFiltered.filter((skill) => skill.placements.some((place) => place.agent === activeAgent));
  }, [textFiltered, activeAgent]);

  const clearFilters = () => setFilters("");

  return (
    <div className="page library-page">
      <header className="library-header">
        <div className="library-title-row">
          <h1>My skills</h1>
          {installed !== null && (
            <span
              key={activeAgent}
              className="library-count"
              aria-label={
                filtered.length === installed.length
                  ? `${installed.length} installed`
                  : `${filtered.length} of ${installed.length} installed`
              }
            >
              {filtered.length}
            </span>
          )}
        </div>
      </header>

      {installed === null && installedError ? (
        <Notice
          title="Could not load your skills"
          alert
          action={<Button onClick={() => void refreshInstalled()}>Retry</Button>}
        >
          {installedError.message}
        </Notice>
      ) : installed === null ? (
        showSkeleton ? (
          <ul className="library-list library-skeleton" aria-busy="true" aria-label="Loading skills">
            {[0, 1, 2, 3].map((item) => (
              <li key={item} className="library-row library-skel-row">
                <div className="library-skel-bar library-skel-title" />
                <div className="library-skel-bar library-skel-desc" />
                <div className="library-skel-bar library-skel-meta" />
              </li>
            ))}
          </ul>
        ) : null
      ) : installed.length === 0 ? (
        <Notice
          title="No skills yet"
          action={
            <Button variant="primary" onClick={() => go({ name: "discover", query: "" })}>
              Discover skills
            </Button>
          }
        >
          Skills you install appear here.
        </Notice>
      ) : (
        <>
          {installedError && (
            <div className="library-inline-error" role="alert">
              <span>Could not refresh your skills. {installedError.message}</span>
              <Button variant="ghost" size="small" onClick={() => void refreshInstalled()}>
                Retry
              </Button>
            </div>
          )}

          <div className="library-controls">
            <div className="library-search">
              <Search size={16} aria-hidden className="library-search-icon" />
              <input
                type="search"
                className="library-search-input"
                placeholder="Filter skills"
                aria-label="Filter skills"
                value={query}
                onChange={(event) => setQuery(event.target.value)}
              />
              {query && (
                <Button
                  variant="ghost"
                  size="small"
                  icon
                  className="library-search-clear"
                  aria-label="Clear search"
                  onClick={() => setQuery("")}
                >
                  <X size={15} aria-hidden />
                </Button>
              )}
            </div>

            {presentAgents.length > 1 && (
              <div ref={filters} className="library-filters" role="group" aria-label="Filter by tool">
                <button
                  type="button"
                  className={`library-filter${activeAgent === "all" ? " library-filter-active" : ""}`}
                  aria-pressed={activeAgent === "all"}
                  aria-label={skillCountLabel("All", toolCounts.get("all") ?? 0)}
                  onClick={() => setFilters(query)}
                >
                  <span>All</span>
                  <span className="library-filter-count" aria-hidden>
                    {toolCounts.get("all") ?? 0}
                  </span>
                </button>
                {presentAgents.map((agent) => {
                  const count = toolCounts.get(agent) ?? 0;
                  return (
                    <button
                      key={agent}
                      type="button"
                      className={`library-filter${activeAgent === agent ? " library-filter-active" : ""}`}
                      aria-pressed={activeAgent === agent}
                      aria-label={skillCountLabel(toolName[agent], count)}
                      onClick={() => setFilters(query, agent)}
                    >
                      <span>{toolName[agent]}</span>
                      <span className="library-filter-count" aria-hidden>
                        {count}
                      </span>
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          {filtered.length === 0 ? (
            <Notice title="No matching skills" action={<Button onClick={clearFilters}>Clear filter</Button>}>
              No installed skills match what you searched for.
            </Notice>
          ) : (
            <ul ref={list} className="library-list">
              {filtered.map((skill) => (
                <li key={skill.id} className="library-row">
                  <div className="library-row-main">
                    <button
                      type="button"
                      className="library-row-trigger"
                      onClick={() => go({ name: "installed", id: skill.id, title: skill.name })}
                    >
                      {skill.name}
                    </button>
                    {skill.description && <p className="library-row-desc">{skill.description}</p>}
                    <div className="library-row-meta">
                      {skillAgents(skill).map((agent) => (
                        <Badge key={agent}>{toolName[agent]}</Badge>
                      ))}
                      <span className="library-row-origin">
                        {skill.origin ? skill.origin.source : "Added outside this app"}
                      </span>
                    </div>
                  </div>
                  <div className="library-row-actions">
                    <Button
                      variant="ghost"
                      size="small"
                      icon
                      aria-label={`Remove ${skill.name}`}
                      onClick={() => void remove(skill)}
                    >
                      <Trash2 size={15} aria-hidden />
                    </Button>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </>
      )}
    </div>
  );
}
