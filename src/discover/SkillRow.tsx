import { useEffect, useRef, useState } from "react";
import { useApp } from "../lib/app-state";
import { formatCount, refKey } from "../lib/format";
import type { SkillSummary } from "../lib/types";
import { Badge } from "../ui/Badge";
import { InstallButton } from "../ui/InstallButton";
import { fetchDescription, getDiscoverCache, isDescribePaused } from "./cache";

interface RowProps {
  skill: SkillSummary;
  /** How tall its content was last time, for when the browser skips it. */
  height?: number;
  observe: (row: Element, onVisible: () => void) => () => void;
  onOpen: (skill: SkillSummary) => void;
}

export function SkillRow({ skill, height, observe, onOpen }: RowProps) {
  const { api } = useApp();
  const cache = getDiscoverCache(api);
  const key = refKey(skill.ref);
  const itemRef = useRef<HTMLLIElement>(null);

  const initialDescription =
    skill.description !== null
      ? skill.description
      : cache.descriptions.has(key)
        ? (cache.descriptions.get(key) ?? null)
        : undefined;

  const [description, setDescription] = useState<string | null | undefined>(initialDescription);
  const [late] = useState(initialDescription === undefined);
  const [visible, setVisible] = useState(() => typeof IntersectionObserver === "undefined");

  useEffect(() => {
    if (skill.description !== null) {
      setDescription(skill.description);
      return;
    }
    if (cache.descriptions.has(key)) {
      setDescription(cache.descriptions.get(key) ?? null);
      return;
    }
    setDescription(undefined);
  }, [cache, key, skill.description]);

  useEffect(() => {
    if (visible || description !== undefined) return;
    return itemRef.current ? observe(itemRef.current, () => setVisible(true)) : undefined;
  }, [visible, description, observe]);

  useEffect(() => {
    if (!visible || description !== undefined) return;
    if (isDescribePaused(cache)) {
      setDescription(null);
      return;
    }
    let active = true;
    void fetchDescription(api, skill.ref).then((text) => {
      if (active) setDescription(text);
    });
    return () => {
      active = false;
    };
  }, [api, cache, description, skill.ref, visible]);

  return (
    <li
      ref={itemRef}
      data-key={key}
      className="discover-row"
      style={height ? { containIntrinsicHeight: `auto ${height}px` } : undefined}
    >
      <div className="discover-row-main">
        <div className="discover-row-head">
          <button
            type="button"
            className="discover-row-trigger"
            onClick={() => onOpen(skill)}
          >
            {skill.name}
          </button>
          {skill.official && <Badge>Official</Badge>}
          {skill.flagged && <Badge tone="bad">Flagged</Badge>}
        </div>

        {description === undefined ? (
          <div className="discover-row-desc-placeholder" aria-hidden="true">
            <span className="discover-row-desc-bar" />
          </div>
        ) : description ? (
          <p className={`discover-row-desc ${late ? "discover-row-desc-late" : ""}`}>{description}</p>
        ) : null}

        <div className="discover-row-meta">
          <span className="discover-row-source" title={skill.ref.source}>
            {skill.ref.source}
          </span>
          {skill.ref.registry === "clawHub" && (
            <span className="discover-row-registry">ClawHub</span>
          )}
          {skill.installs !== null && (
            <span className="discover-row-installs">
              {formatCount(skill.installs)} {skill.installs === 1 ? "install" : "installs"}
            </span>
          )}
        </div>
      </div>

      <div className="discover-row-install">
        <InstallButton skill={skill.ref} name={skill.name} size="small" />
      </div>
    </li>
  );
}

export function SkillRowSkeleton() {
  return (
    <li className="discover-row discover-skeleton-row" aria-hidden="true">
      <div className="discover-row-main">
        <span className="discover-skeleton-line discover-skeleton-title" />
        <span className="discover-skeleton-line discover-skeleton-desc" />
        <span className="discover-skeleton-line discover-skeleton-meta" />
      </div>
      <div className="discover-skeleton-button" />
    </li>
  );
}
