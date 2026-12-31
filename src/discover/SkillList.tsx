import {
  type ReactNode,
  type RefObject,
  useCallback,
  useEffect,
  useReducer,
  useRef,
  useState,
} from "react";
import { useApp } from "../lib/app-state";
import { refKey } from "../lib/format";
import { useArrival } from "../lib/motion";
import type { SkillSummary } from "../lib/types";
import { Button } from "../ui/Button";
import { getDiscoverCache } from "./cache";
import { SkillRow, SkillRowSkeleton } from "./SkillRow";

const BATCH = 40;
const SKELETON_DELAY_MS = 150;
const SKELETON_COUNT = 5;

const observes = typeof IntersectionObserver !== "undefined";

/** One observer for all rows, which tells each row once that it is about to be on screen. */
function useRowObserver(list: RefObject<HTMLElement | null>) {
  const observer = useRef<IntersectionObserver | null>(null);
  const callbacks = useRef(new Map<Element, () => void>());

  useEffect(() => {
    if (!observes) return;
    const root = list.current?.closest(".main") ?? null;
    const current = new IntersectionObserver(
      (entries) => {
        for (const { isIntersecting, target } of entries) {
          if (!isIntersecting) continue;
          current.unobserve(target);
          callbacks.current.get(target)?.();
          callbacks.current.delete(target);
        }
      },
      { root, rootMargin: "120px 0px" },
    );
    observer.current = current;
    for (const row of callbacks.current.keys()) current.observe(row);
    return () => {
      current.disconnect();
      observer.current = null;
    };
  }, [list]);

  return useCallback((row: Element, onVisible: () => void) => {
    callbacks.current.set(row, onVisible);
    observer.current?.observe(row);
    return () => {
      callbacks.current.delete(row);
      observer.current?.unobserve(row);
    };
  }, []);
}

interface Props {
  skills: SkillSummary[];
  /** What the list shows. How far it was unrolled is remembered under this name, for Back. */
  name: string;
  /** It has just loaded, so the first rows arrive one after another. */
  fresh?: boolean;
  /** To measure the rows from outside. */
  listRef?: RefObject<HTMLUListElement | null>;
  /** Comes after the last row, once it is drawn. */
  children?: ReactNode;
}

/** Rows of skills. Only the first ones are drawn, and more as the end comes near. */
export function SkillList({ skills, name, fresh = false, listRef, children }: Props) {
  const { api, go } = useApp();
  const { visibleCounts, rowHeights } = getDiscoverCache(api);
  const ownRef = useRef<HTMLUListElement>(null);
  const list = listRef ?? ownRef;
  const [, redraw] = useReducer((times: number) => times + 1, 0);
  const end = useRef<HTMLDivElement>(null);
  const observeRow = useRowObserver(list);
  const count = visibleCounts.get(name) ?? BATCH;
  const hasMore = count < skills.length;

  const showMore = useCallback(() => {
    visibleCounts.set(name, count + BATCH);
    redraw();
  }, [count, name, visibleCounts]);

  useEffect(() => {
    if (!observes || !hasMore || !end.current) return;
    const observer = new IntersectionObserver((entries) => entries.some((entry) => entry.isIntersecting) && showMore(), {
      root: end.current.closest(".main"),
      rootMargin: "600px 0px",
    });
    observer.observe(end.current);
    return () => observer.disconnect();
  }, [hasMore, showMore]);

  useArrival(list, fresh, skills);

  // The browser skips rows that are far away, and forgets how tall they were when the list closes.
  useEffect(() => {
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      for (const { target, contentRect } of entries) {
        const key = (target as HTMLElement).dataset.key;
        if (key && contentRect.height > 0) rowHeights.set(key, contentRect.height);
      }
    });
    for (const row of list.current?.children ?? []) observer.observe(row);
    return () => observer.disconnect();
  }, [count, list, rowHeights, skills]);

  const openSkill = useCallback(
    (skill: SkillSummary) => go({ name: "skill", skill: skill.ref, title: skill.name }),
    [go],
  );

  return (
    <>
      <ul ref={list} className={`discover-list ${fresh ? "discover-list-fresh" : ""}`}>
        {skills.slice(0, count).map((skill) => {
          const key = refKey(skill.ref);
          return (
            <SkillRow
              key={key}
              skill={skill}
              height={rowHeights.get(key)}
              observe={observeRow}
              onOpen={openSkill}
            />
          );
        })}
      </ul>
      {hasMore ? (
        <div ref={end} className="discover-more">
          <Button onClick={showMore}>Show more</Button>
        </div>
      ) : (
        children
      )}
    </>
  );
}

/** Stands in for a list that loads. A list that comes quickly shows without it. */
export function SkillListSkeleton({ label }: { label: string }) {
  const [shown, setShown] = useState(false);
  useEffect(() => {
    const timer = window.setTimeout(() => setShown(true), SKELETON_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, []);
  if (!shown) return null;
  return (
    <ul className="discover-list" aria-label={label}>
      {Array.from({ length: SKELETON_COUNT }, (_, index) => (
        <SkillRowSkeleton key={index} />
      ))}
    </ul>
  );
}
