export type Direction = "up" | "down" | "left" | "right";

export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export interface Candidate<T> {
  item: T;
  box: Box;
  /** Whether it sits in the same zone as the focused element. */
  sameZone: boolean;
}

const gap = (a1: number, a2: number, b1: number, b2: number) => Math.max(0, b1 - a2, a1 - b2);

/**
 * Picks where focus goes for an arrow key: the nearest element in that
 * direction, strongly preferring ones lined up with the current element.
 * Returns the best candidate inside the current zone and the best outside
 * it; the caller prefers the first and applies zone rules to the second.
 */
export function pickTargets<T>(
  current: Box,
  candidates: Candidate<T>[],
  direction: Direction,
): { inZone?: T; outOfZone?: T } {
  const horizontal = direction === "left" || direction === "right";
  let inZone: T | undefined;
  let inScore = Infinity;
  let outOfZone: T | undefined;
  let outScore = Infinity;
  for (const { item, box, sameZone } of candidates) {
    const distance =
      direction === "right"
        ? box.left - current.right
        : direction === "left"
          ? current.left - box.right
          : direction === "down"
            ? box.top - current.bottom
            : current.top - box.bottom;
    // Not in that direction (2px of overlap is tolerated).
    if (distance < -2) continue;
    const offAxis = horizontal
      ? gap(current.top, current.bottom, box.top, box.bottom)
      : gap(current.left, current.right, box.left, box.right);
    const centre = horizontal
      ? Math.abs(box.top + box.bottom - current.top - current.bottom)
      : Math.abs(box.left + box.right - current.left - current.right);
    const score = distance + offAxis * 4 + centre * 0.02;
    if (sameZone) {
      if (score < inScore) {
        inScore = score;
        inZone = item;
      }
    } else if (score < outScore) {
      outScore = score;
      outOfZone = item;
    }
  }
  return { inZone, outOfZone };
}

/**
 * Picks where focus goes for Up or Down on a page laid out as rows (a form,
 * a list of settings): the nearest row in that direction, and in it the
 * element closest sideways. Unlike pickTargets it never skips a row because
 * its control sits at the other side of the page.
 */
export function pickByRow<T>(current: Box, candidates: { item: T; box: Box }[], direction: "up" | "down"): T | undefined {
  const distanceOf = (box: Box) => (direction === "down" ? box.top - current.bottom : current.top - box.bottom);
  const ahead = candidates.filter(({ box }) => distanceOf(box) >= -2);
  if (!ahead.length) return undefined;
  const nearest = ahead.reduce((a, b) => (distanceOf(b.box) < distanceOf(a.box) ? b : a));
  // The row of the nearest one: everything whose middle is level with it.
  const row = ahead.filter(({ box }) => {
    const middle = (box.top + box.bottom) / 2;
    return middle >= nearest.box.top - 2 && middle <= nearest.box.bottom + 2;
  });
  // Of several that are level with the current element, the first in reading order.
  const sideways = (box: Box) => gap(current.left, current.right, box.left, box.right);
  return row.reduce((a, b) => (sideways(b.box) < sideways(a.box) ? b : a)).item;
}
