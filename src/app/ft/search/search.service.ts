import { Injectable, computed, effect, inject, signal, untracked } from "@angular/core";
import { LatestGuard, searchDebounceMs } from "../../home/search-pipeline";
import { CatalogService } from "../data/catalog.service";
import { FT_OPTIONS } from "../ft-options";
import { GroupedSearch, MediaKind, TAB_KIND, TabId } from "../models";
import { queryTokens } from "./highlight";

const RECENTS_KEY = "ft.recentSearches";
/** Most results the backend returns for one kind in one call. */
export const SCOPED_LIMIT = 200;
/** Queries this short match a large part of the catalogue and are the slow case. */
const SHORT_QUERY = 2;
const SHORT_QUERY_DEBOUNCE_MS = 250;

function loadRecents(): string[] {
  try {
    const stored = JSON.parse(localStorage.getItem(RECENTS_KEY) ?? "[]");
    return Array.isArray(stored) ? stored.filter((q) => typeof q === "string") : [];
  } catch {
    return [];
  }
}

/** How long to wait after a keystroke; one- and two-letter queries wait longer. */
export function debounceFor(query: string, lastQueryMs?: number): number {
  const base = searchDebounceMs(query, lastQueryMs);
  return query.length > 0 && query.length <= SHORT_QUERY ? Math.max(base, SHORT_QUERY_DEBOUNCE_MS) : base;
}

/**
 * The state of the search box and its results. Typing anywhere in the shell
 * ends up here; the search page only renders what these signals hold.
 */
@Injectable({ providedIn: "root" })
export class SearchService {
  private catalog = inject(CatalogService);
  private guard = new LatestGuard();
  private scopeGuard = new LatestGuard();
  private timer?: ReturnType<typeof setTimeout>;
  private lastQueryMs?: number;
  private scopedDone = new Set<string>();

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
  /** The kind whose longer, scoped list is being fetched. */
  readonly loadingScope = signal<MediaKind | null>(null);
  readonly recents = signal<string[]>(loadRecents());
  /** Words to highlight in result names. Empty when no search is shown. */
  readonly tokens = computed(() => {
    const result = this.active() ? this.result() : null;
    return result ? queryTokens(result.query) : [];
  });

  constructor() {
    // Limiting the results to one kind shows more of that kind than the
    // grouped view holds: fetch the longer list once per query and kind.
    effect(() => {
      const scope = this.scope();
      const result = this.result();
      if (!result || scope === "home" || !this.active()) return;
      const kind = TAB_KIND[scope];
      const group = result.groups[kind];
      if (group.items.length >= Math.min(group.total, SCOPED_LIMIT)) return;
      // Once per query and kind, whatever comes back.
      const key = `${result.requested}\n${kind}`;
      if (this.scopedDone.has(key)) return;
      this.scopedDone.add(key);
      untracked(() => this.loadScope(result, kind));
    });
  }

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
    if (query === this.result()?.requested && !this.failed()) {
      this.guard.next();
      this.pending.set(false);
      return;
    }
    this.pending.set(true);
    this.timer = setTimeout(() => this.run(query), debounceFor(query, this.lastQueryMs));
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
      this.scopedDone.clear();
      this.result.set(result);
      this.failed.set(null);
    } catch (e) {
      if (!this.guard.isCurrent(token)) return;
      console.error(e);
      this.failed.set(e);
    }
    this.pending.set(false);
  }

  private async loadScope(base: GroupedSearch, kind: MediaKind) {
    const token = this.scopeGuard.next();
    this.loadingScope.set(kind);
    try {
      const scoped = await this.catalog.searchGrouped(base.requested, kind, SCOPED_LIMIT);
      // Only if the same results are still on screen.
      if (this.scopeGuard.isCurrent(token) && this.result() === base) {
        this.result.set({ ...base, groups: { ...base.groups, [kind]: scoped.groups[kind] } });
      }
    } catch (e) {
      console.error(e);
      if (this.scopeGuard.isCurrent(token)) this.failed.set(e);
    }
    if (this.scopeGuard.isCurrent(token)) this.loadingScope.set(null);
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
