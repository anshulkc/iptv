/**
 * Keeps a bounded number of pages of a long list in memory and says which
 * pages a visible range needs. Pure bookkeeping; fetching is the caller's.
 */
export class PagedWindow<T> {
  private pages = new Map<number, T[]>();
  private loading = new Set<number>();

  constructor(
    readonly pageSize: number,
    /** Most pages kept; the ones farthest from the latest range go first. */
    readonly maxPages: number,
  ) {}

  /** The item at an index, or undefined while its page is not loaded. */
  get(index: number): T | undefined {
    return this.pages.get(Math.floor(index / this.pageSize))?.[index % this.pageSize];
  }

  /** Pages covering [start, end) that are neither loaded nor being loaded. */
  missing(start: number, end: number): number[] {
    const first = Math.floor(Math.max(0, start) / this.pageSize);
    const last = Math.floor(Math.max(0, end - 1) / this.pageSize);
    const pages: number[] = [];
    for (let page = first; page <= last; page++) {
      if (!this.pages.has(page) && !this.loading.has(page)) pages.push(page);
    }
    return pages;
  }

  markLoading(page: number) {
    this.loading.add(page);
  }

  /** A page failed: forget that it was being loaded so it can be asked for again. */
  markFailed(page: number) {
    this.loading.delete(page);
  }

  /** Stores a page and drops the pages farthest from it when over the limit. */
  store(page: number, items: T[]) {
    this.loading.delete(page);
    this.pages.set(page, items);
    while (this.pages.size > this.maxPages) {
      let farthest = page;
      for (const key of this.pages.keys()) {
        if (Math.abs(key - page) > Math.abs(farthest - page)) farthest = key;
      }
      if (farthest === page) break;
      this.pages.delete(farthest);
    }
  }

  get loadedPages(): number {
    return this.pages.size;
  }

  offsetOf(page: number): number {
    return page * this.pageSize;
  }
}
