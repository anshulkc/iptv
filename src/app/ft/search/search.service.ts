import { Injectable, computed, inject, signal } from "@angular/core";
import { LatestGuard, searchDebounceMs } from "../../home/search-pipeline";
import { CatalogService, PAGE_SIZE } from "../data/catalog.service";
import { FT_OPTIONS } from "../ft-options";
import { GroupedSearch, MediaKind, TabId } from "../models";
import { queryTokens } from "./highlight";

const RECENTS_KEY = "ft.recentSearches";

function loadRecents(): string[] {
  try {
    const stored = JSON.parse(localStorage.getItem(RECENTS_KEY) ?? "[]");
    return Array.isArray(stored) ? stored.filter((q) => typeof q === "string") : [];
  } catch {
    return [];
  }
}

/**
 * The state of the search box and its results. Typing anywhere in the shell
 * ends up here; the search page only renders what these signals hold.
 */
@Injectable({ providedIn: "root" })
export class SearchService {
  private catalog = inject(CatalogService);
  private guard = new LatestGuard();
  private timer?: ReturnType<typeof setTimeout>;
  private lastQueryMs?: number;
  private pages: Record<MediaKind, number> = { live: 1, movie: 1, series: 1 };

  /** The text in the search box, exactly as typed. */
  readonly query = signal("");
  /** True while there is something to search for; the results then replace the page. */
  readonly active = computed(() => this.query().trim().length > 0);
  /** Which results are shown: "home" means all kinds. */
  readonly scope = signal<TabId>("home");
  /** Results for the latest query that has answered. Kept while a newer one is running. */
  readonly result = signal<GroupedSearch | null>(null);
  readonly pending = signal(false);
  readonly failed = signal<unknown>(null);
  readonly loadingMore = signal<MediaKind | null>(null);
  readonly recents = signal<string[]>(loadRecents());
  /** Words to highlight in result names. Empty when no search is shown. */
  readonly tokens = computed(() => {
    const result = this.active() ? this.result() : null;
    return result ? queryTokens(result.correctedQuery ?? result.query) : [];
  });

  setQuery(text: string) {
    const wasActive = this.active();
    this.query.set(text);
    if (!wasActive && this.active()) this.scope.set("home");
    clearTimeout(this.timer);
    const query = text.trim();
    if (!query) {
      this.guard.next();
      this.result.set(null);
      this.pending.set(false);
      this.failed.set(null);
      return;
    }
    if (query === this.result()?.query && !this.failed()) {
      this.guard.next();
      this.pending.set(false);
      return;
    }
    this.pending.set(true);
    this.timer = setTimeout(() => this.run(query), searchDebounceMs(query, this.lastQueryMs));
  }

  clear() {
    this.setQuery("");
  }

  retry() {
    const query = this.query().trim();
    if (!query) return;
    this.pending.set(true);
    this.run(query);
  }

  private async run(query: string) {
    const token = this.guard.next();
    const started = performance.now();
    try {
      const result = await this.catalog.searchGrouped(query);
      if (!this.guard.isCurrent(token)) return;
      this.lastQueryMs = performance.now() - started;
      this.pages = { live: 1, movie: 1, series: 1 };
      this.result.set(result);
      this.failed.set(null);
    } catch (e) {
      if (!this.guard.isCurrent(token)) return;
      console.error(e);
      this.failed.set(e);
    }
    this.pending.set(false);
  }

  /** Fetches the next page of one kind, for the scoped result list. */
  async loadMore(kind: MediaKind) {
    const current = this.result();
    if (!current || this.loadingMore() || !current.groups[kind].totalIsLowerBound) return;
    const token = this.guard.next();
    const page = this.pages[kind] + 1;
    this.loadingMore.set(kind);
    try {
      const items = await this.catalog.searchPage(current.query, kind, page);
      if (this.guard.isCurrent(token)) {
        this.pages[kind] = page;
        const group = current.groups[kind];
        const merged = [...group.items, ...items];
        this.result.set({
          ...current,
          groups: {
            ...current.groups,
            [kind]: {
              items: merged,
              total: merged.length,
              totalIsLowerBound: items.length >= PAGE_SIZE,
            },
          },
        });
      }
    } catch (e) {
      console.error(e);
      if (this.guard.isCurrent(token)) this.failed.set(e);
    }
    this.loadingMore.set(null);
  }

  /** Remembers the current query; called when a result is played or opened. */
  remember() {
    const query = this.query().trim();
    if (!query) return;
    this.saveRecents([query, ...this.recents().filter((q) => q !== query)]);
  }

  removeRecent(query: string) {
    this.saveRecents(this.recents().filter((q) => q !== query));
  }

  private saveRecents(list: string[]) {
    const recents = list.slice(0, FT_OPTIONS.recentSearches);
    this.recents.set(recents);
    try {
      localStorage.setItem(RECENTS_KEY, JSON.stringify(recents));
    } catch {
      // Storage may be unavailable; recents then last for the session only.
    }
  }
}
