import {
  LatestGuard,
  SEARCH_DEBOUNCE_DEFAULT_MS,
  SEARCH_DEBOUNCE_MAX_MS,
  SEARCH_DEBOUNCE_MIN_MS,
  searchDebounceMs,
} from "./search-pipeline";

describe("LatestGuard", () => {
  it("accepts only the most recent token", () => {
    const guard = new LatestGuard();
    const first = guard.next();
    expect(guard.isCurrent(first)).toBeTrue();
    const second = guard.next();
    expect(guard.isCurrent(first)).toBeFalse();
    expect(guard.isCurrent(second)).toBeTrue();
  });

  it("drops a slow earlier response that resolves after a newer one", async () => {
    const guard = new LatestGuard();
    const applied: string[] = [];
    const request = async (label: string, delayMs: number) => {
      const token = guard.next();
      await new Promise((resolve) => setTimeout(resolve, delayMs));
      if (guard.isCurrent(token)) applied.push(label);
    };
    await Promise.all([request("old", 30), request("new", 5)]);
    expect(applied).toEqual(["new"]);
  });
});

describe("searchDebounceMs", () => {
  it("applies an emptied search box immediately", () => {
    expect(searchDebounceMs("", 500)).toBe(0);
  });

  it("uses the default before any query has been timed", () => {
    expect(searchDebounceMs("a")).toBe(SEARCH_DEBOUNCE_DEFAULT_MS);
    expect(searchDebounceMs("a", NaN)).toBe(SEARCH_DEBOUNCE_DEFAULT_MS);
  });

  it("is short when the backend is fast and capped when it is slow", () => {
    expect(searchDebounceMs("abc", 4)).toBe(SEARCH_DEBOUNCE_MIN_MS);
    expect(searchDebounceMs("abc", 150)).toBe(150);
    expect(searchDebounceMs("abc", 5000)).toBe(SEARCH_DEBOUNCE_MAX_MS);
  });
});
