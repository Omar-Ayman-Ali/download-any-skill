import { type RefObject, useEffect, useLayoutEffect, useRef } from "react";

// Movement that needs measuring. Everything else is CSS, with the motion tokens in tokens.css.

interface Spot {
  left: number;
  top: number;
  width: number;
}

type Frames = (was: Spot, now: Spot) => Keyframe[];

const GLIDE_MS = 240;
const FLIGHT_MS = 280;

/** Where an element is in the layout, not counting a glide that is still running. */
const placeOf = (element: HTMLElement): Spot => ({
  left: element.offsetLeft,
  top: element.offsetTop,
  width: element.offsetWidth,
});

/** Where an element is on screen, so that a new glide continues from a running one. */
function spotOf(element: HTMLElement, pseudoElement?: string): Spot {
  const { left, top, width } = placeOf(element);
  const style = getComputedStyle(element, pseudoElement);
  const [x = 0, y = 0] = style.translate.split(" ").map((part) => parseFloat(part) || 0);
  return { left: left + x, top: top + y, width: (pseudoElement && parseFloat(style.width)) || width };
}

const canMove = () =>
  "animate" in document.documentElement && !matchMedia("(prefers-reduced-motion: reduce)").matches;

const easeOf = (element: Element) => getComputedStyle(element).getPropertyValue("--ease").trim();

/**
 * When `when` changes, moves the elements that `find` returns from their last place to the
 * new one. `pair` picks the old spot for an element. One without a spot plays `enter`.
 */
function useGlide(
  find: () => HTMLElement[],
  when: unknown,
  pair: (spots: Map<HTMLElement, Spot>, element: HTMLElement) => Spot | undefined,
  frames: Frames,
  { pseudoElement, enter }: { pseudoElement?: string; enter?: Keyframe[] } = {},
) {
  const last = useRef<{ when: unknown; spots: Map<HTMLElement, Spot> }>({ when, spots: new Map() });
  const running = useRef<Animation[]>([]);
  // While rendering, the page still shows the old layout. This is the last moment to measure it.
  if (last.current.when !== when) {
    last.current = { when, spots: new Map(find().map((element) => [element, spotOf(element, pseudoElement)])) };
  }
  useLayoutEffect(() => {
    const { spots } = last.current;
    if (spots.size === 0 || !canMove()) return;
    for (const animation of running.current) animation.cancel();
    const moves = find().flatMap((element) => {
      const was = pair(spots, element);
      const now = placeOf(element);
      const same = was && was.left === now.left && was.top === now.top && was.width === now.width;
      const move = was ? frames(was, now) : enter;
      return same || !move || element.getBoundingClientRect().top > innerHeight ? [] : [{ element, frames: move }];
    });
    running.current = moves.map((move) =>
      move.element.animate(move.frames, {
        duration: GLIDE_MS,
        easing: easeOf(move.element),
        pseudoElement,
      }),
    );
  }, [when]);
}

/** For a centered box that moves up or down and changes width. */
export function useBoxGlide(box: RefObject<HTMLElement | null>, when: unknown) {
  useGlide(
    () => (box.current ? [box.current] : []),
    when,
    (spots, element) => spots.get(element),
    (was, now) => [
      { translate: `0 ${was.top - now.top}px`, maxWidth: `${was.width}px` },
      { translate: "0 0", maxWidth: `${now.width}px` },
    ],
  );
}

/** For a group of choices where the selected one, found by `selector`, draws a pill in `::before`. */
export function usePillGlide(group: RefObject<HTMLElement | null>, selector: string, selected: unknown) {
  useGlide(
    () => [...(group.current?.querySelectorAll<HTMLElement>(selector) ?? [])],
    selected,
    (spots) => [...spots.values()][0],
    (was, now) => [
      { translate: `${was.left - now.left}px ${was.top - now.top}px`, width: `${was.width}px` },
      { translate: "0 0", width: `${now.width}px` },
    ],
    { pseudoElement: "::before" },
  );
}

/** When `when` changes, rows that stay move to their new place instead of jumping, and new ones fade in. */
export function useListGlide(list: RefObject<HTMLElement | null>, when: unknown) {
  useGlide(
    () => [...(list.current?.children ?? [])] as HTMLElement[],
    when,
    (spots, element) => spots.get(element),
    (was, now) => [{ translate: `0 ${was.top - now.top}px` }, { translate: "0 0" }],
    { enter: [{ opacity: 0 }, { opacity: 1 }] },
  );
}

const ARRIVE_MS = 240;
const ARRIVE_GAP_MS = 40;
const ARRIVE_ROWS = 8;

/**
 * The first rows of a `fresh` list come in one after another. When `rows` changes only the new ones
 * do, so a row that is already there never fades again. That is why this is not CSS.
 */
export function useArrival(list: RefObject<HTMLElement | null>, fresh: boolean, rows: unknown) {
  const seen = useRef(new WeakSet<Element>());
  useLayoutEffect(() => {
    const all = [...(list.current?.children ?? [])];
    const arriving = all.slice(0, ARRIVE_ROWS).filter((row) => !seen.current.has(row));
    for (const row of all) seen.current.add(row);
    if (!fresh || !("animate" in document.documentElement)) return;
    // With reduced motion --shift is 0, so they only fade.
    arriving.forEach((row, index) =>
      row.animate([{ opacity: 0, translate: "0 var(--shift)" }, { opacity: 1, translate: "0 0" }], {
        duration: ARRIVE_MS,
        delay: index * ARRIVE_GAP_MS,
        easing: easeOf(row),
        fill: "backwards",
      }),
    );
  }, [rows]);
}

const middleOf = ({ left, top, width, height }: DOMRect) => ({ x: left + width / 2, y: top + height / 2, width });

/**
 * An icon that is in a list and again in the heading of the page it opens, both marked with
 * `data-flight={name}`, moves from one to the other. `open` is the name of the open page, or
 * undefined while the list shows, so it also moves back.
 */
export function useIconFlight(container: RefObject<HTMLElement | null>, open: string | undefined) {
  const last = useRef<{ open: string | undefined; name?: string; from?: ReturnType<typeof middleOf> }>({ open });
  const find = (name: string | undefined) =>
    name ? container.current?.querySelector(`[data-flight="${name}"]`) : undefined;
  // As in useGlide, the page still shows the old layout here.
  if (last.current.open !== open) {
    const name = open ?? last.current.open;
    const icon = find(name);
    last.current = { open, name, from: icon ? middleOf(icon.getBoundingClientRect()) : undefined };
  }
  // Not a layout effect: the page has to have its new scroll position, which App sets in one.
  useEffect(() => {
    const { name, from } = last.current;
    const icon = find(name);
    // From far outside the window it would only streak across the page.
    if (!from || from.y < 0 || from.y > innerHeight || !icon || !canMove()) return;
    const now = middleOf(icon.getBoundingClientRect());
    icon.animate(
      [
        { translate: `${from.x - now.x}px ${from.y - now.y}px`, scale: from.width / now.width },
        { translate: "0 0", scale: 1 },
      ],
      { duration: FLIGHT_MS, easing: easeOf(icon) },
    );
  }, [open]);
}
