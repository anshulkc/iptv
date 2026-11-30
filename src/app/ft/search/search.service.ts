import { Injectable, computed, inject, signal } from "@angular/core";
import { LatestGuard, searchDebounceMs } from "../../home/search-pipeline";
import { CatalogService } from "../data/catalog.service";
import { GroupedSearch, MediaKind } from "../models";
import { nextEventChange } from "../ui/describe";
import { queryTokens } from "./highlight";

/** Queries this short match a large part of the catalogue and are the slow case. */
const SHORT_QUERY = 2;
const SHORT_QUERY_DEBOUNCE_MS = 250;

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
  private timer?: ReturnType<typeof setTimeout>;
  private lastQueryMs?: number;
  private eventTimer?: ReturnType<typeof setTimeout>;

  /** The text in the search box, exactly as typed. */
  readonly query = signal("");
  /** True while there is something to search for; the results then replace the page. */
  readonly active = computed(() => this.query().trim().length > 0);
  /** The one kind the results are limited to ("All N films"), or null for all kinds. */
  readonly scope = signal<MediaKind | null>(null);
  /** Results for the latest query that has answered. Kept while a newer one is running. */
  readonly result = signal<GroupedSearch | null>(null);
  readonly pending = signal(false);
  readonly failed = signal<unknown>(null);
  /** Words to highlight in result names. Empty when no search is shown. */
  readonly tokens = computed(() => {
    const result = this.active() ? this.result() : null;
    return result ? queryTokens(result.query) : [];
  });

  setQuery(text: string) {
    const wasActive = this.active();
    this.query.set(text);
    if (!wasActive && this.active()) this.scope.set(null);
    clearTimeout(this.timer);
    const query = text.trim();
    if (!query) {
      clearTimeout(this.eventTimer);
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

  /**
   * The order of results depends on what is on air: when an event in them
   * starts or ends, the same search is asked again, quietly.
   */
  private refreshAtNextEventChange(result: GroupedSearch) {
    clearTimeout(this.eventTimer);
    const now = Date.now() / 1000;
    const changes = [result.top, ...result.groups.live.items]
      .map((item) => nextEventChange(item?.event, now))
      .filter((time): time is number => time != null);
    if (!changes.length) return;
    const wait = Math.min((Math.min(...changes) - now + 1) * 1000, 6 * 3_600_000);
    this.eventTimer = setTimeout(() => {
      if (this.query().trim() === result.requested) this.run(result.requested);
    }, wait);
  }

  private async run(query: string) {
    const token = this.guard.next();
    const started = performance.now();
    try {
      const result = await this.catalog.searchGrouped(query);
      if (!this.guard.isCurrent(token)) return;
      this.lastQueryMs = performance.now() - started;
      this.result.set(result);
      this.failed.set(null);
      this.refreshAtNextEventChange(result);
    } catch (e) {
      if (!this.guard.isCurrent(token)) return;
      console.error(e);
      this.failed.set(e);
    }
    this.pending.set(false);
  }
}
