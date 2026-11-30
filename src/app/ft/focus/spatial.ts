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
