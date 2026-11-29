/**
 * Hands out increasing tokens so that only the most recent request may apply
 * its result. Any response whose token is no longer current is stale and must
 * be dropped by the caller.
 */
export class LatestGuard {
  private seq = 0;

  next(): number {
    return ++this.seq;
  }

  isCurrent(token: number): boolean {
    return token === this.seq;
  }
}

export const SEARCH_DEBOUNCE_MIN_MS = 60;
export const SEARCH_DEBOUNCE_DEFAULT_MS = 120;
export const SEARCH_DEBOUNCE_MAX_MS = 250;

/**
 * How long to wait after the last keystroke before querying.
 * - Clearing the box is applied at once.
 * - When the backend answers quickly, wait only briefly.
 * - When it is slow, wait about as long as a query takes (capped), so a burst
 *   of typing does not queue up queries that cannot be cancelled.
 */
export function searchDebounceMs(term: string, lastQueryMs?: number): number {
  if (term.length === 0) return 0;
  if (lastQueryMs === undefined || !isFinite(lastQueryMs) || lastQueryMs < 0)
    return SEARCH_DEBOUNCE_DEFAULT_MS;
  return Math.round(
    Math.min(SEARCH_DEBOUNCE_MAX_MS, Math.max(SEARCH_DEBOUNCE_MIN_MS, lastQueryMs)),
  );
}
