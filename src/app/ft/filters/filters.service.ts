import { Injectable, computed, inject, signal } from "@angular/core";
import { NavigationEnd, Router } from "@angular/router";
import { ItemFilters } from "../data/catalog.service";
import { LivePrefsService } from "../data/live-prefs.service";
import { MediaKind, isMediaKind } from "../models";
import { SearchService } from "../search/search.service";

/** The category part of a browse path. */
export type PathCategory = number | "fav" | null;

function sameList(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && a.every((value, index) => value === b[index]);
}

/**
 * How the list is narrowed: one kind, and within it a category, country
 * prefixes, "live events now", "4K only".
 *
 * The address holds all of it, so a place can be returned to. While
 * browsing, the kind and category are the path (/browse/live/12); while
 * searching they are parameters (k, c). The rest are parameters in both
 * cases (p, ev, uhd), and q is the query once it has settled.
 */
@Injectable({ providedIn: "root" })
export class FiltersService {
  private router = inject(Router);
  private search = inject(SearchService);

  private readonly path = signal<string[]>([]);
  readonly prefixes = signal<readonly string[]>([]);
  readonly uhd = signal(false);
  readonly liveNow = signal(false);
  private readonly searchCategory = signal<number | null>(null);
  /** The user switched from their own countries to all of them (browsing Live). */
  readonly allCountries = signal(false);
  private livePrefs = inject(LivePrefsService);

  /**
   * Browsing Live starts on the user's countries when they have named any.
   * A text search is never limited this way.
   */
  readonly yourCountries = computed(() => {
    const mine = this.livePrefs.preferences().preferred_prefixes;
    const applies = !this.search.active() && this.kind() === "live" && mine.length > 0 && this.prefixes().length === 0;
    return applies && !this.allCountries() ? mine : null;
  });
  /** Whether that default is on offer at all here. */
  readonly canUseYourCountries = computed(
    () => !this.search.active() && this.kind() === "live" && this.livePrefs.preferences().preferred_prefixes.length > 0 && this.prefixes().length === 0,
  );

  /** The kind the list is limited to, or null for everything. */
  readonly kind = computed<MediaKind | null>(() => {
    if (this.search.active()) return this.search.scope();
    const [section, kind] = this.path();
    return section === "browse" && isMediaKind(kind) ? kind : null;
  });

  readonly category = computed<PathCategory>(() => {
    if (this.search.active()) return this.searchCategory();
    const [section, , category] = this.path();
    if (section !== "browse" || !category || category === "all") return null;
    if (category === "fav") return "fav";
    const id = Number(category);
    return Number.isInteger(id) ? id : null;
  });

  /** What list requests take, besides the kind and the browse selection. */
  readonly itemFilters = computed<ItemFilters>(() => ({
    prefixes: this.yourCountries() ?? this.prefixes(),
    uhd: this.uhd(),
    liveNow: this.liveNow(),
    category: this.searchCategory(),
  }));

  /** Changes whenever the narrowing does; lists restart on it. */
  readonly key = computed(() => JSON.stringify(this.itemFilters()));

  readonly narrowed = computed(
    () => this.prefixes().length > 0 || this.uhd() || this.liveNow() || this.category() != null,
  );

  constructor() {
    this.readAddress();
    this.router.events.subscribe((event) => {
      if (event instanceof NavigationEnd) this.readAddress();
    });
  }

  /** The address is the truth after any navigation (a link, Back, a reload). */
  private readAddress() {
    const tree = this.router.parseUrl(this.router.url);
    const segments = tree.root.children["primary"]?.segments.map((segment) => segment.path) ?? [];
    if (!sameList(segments, this.path())) this.path.set(segments);
    const params = tree.queryParamMap;
    const prefixes = (params.get("p") ?? "").split(",").filter(Boolean);
    if (!sameList(prefixes, this.prefixes())) this.prefixes.set(prefixes);
    this.uhd.set(params.get("uhd") === "1");
    this.liveNow.set(params.get("ev") === "live");
    this.allCountries.set(params.get("cc") === "all");
    const category = Number(params.get("c"));
    this.searchCategory.set(params.get("c") && Number.isInteger(category) ? category : null);
  }

  /** The search to restore from the address at start: its text and kind. */
  initialSearch(): { query: string; kind: MediaKind | null } {
    const params = this.router.parseUrl(this.router.url).queryParamMap;
    const kind = params.get("k");
    return { query: params.get("q") ?? "", kind: isMediaKind(kind) ? kind : null };
  }

  /** Writes the narrowing (and the settled search) into the address, without a history entry. */
  private write(path?: string) {
    const tree = this.router.parseUrl(path ?? this.router.url.split(/[?#]/)[0]);
    const searching = this.search.active();
    const params: Record<string, string> = {};
    if (searching) {
      params["q"] = this.search.query().trim();
      if (this.search.scope()) params["k"] = this.search.scope()!;
      if (this.searchCategory() != null) params["c"] = String(this.searchCategory());
    }
    if (this.prefixes().length) params["p"] = this.prefixes().join(",");
    if (this.uhd()) params["uhd"] = "1";
    if (this.liveNow()) params["ev"] = "live";
    if (this.allCountries() && !searching) params["cc"] = "all";
    tree.queryParams = params;
    return this.router.navigateByUrl(tree, { replaceUrl: path == null });
  }

  /** Keeps q and k in the address in step with the search (called when it settles). */
  syncSearch() {
    this.write();
  }

  /** Search started or ended: what narrowed the other list does not carry over. */
  searchToggled() {
    this.clearNarrowing();
    this.write();
  }

  private clearNarrowing() {
    this.allCountries.set(false);
    this.prefixes.set([]);
    this.uhd.set(false);
    this.liveNow.set(false);
    this.searchCategory.set(null);
  }

  /** Limits the list to one kind, or to none. What narrowed the previous kind does not carry over. */
  setKind(kind: MediaKind | null) {
    if (kind === this.kind()) return;
    this.clearNarrowing();
    if (this.search.active()) {
      this.search.scope.set(kind);
      this.write();
    } else {
      this.write(kind ? `/browse/${kind}/all` : "/");
    }
  }

  setCategory(category: number | null) {
    if (this.search.active()) {
      this.searchCategory.set(category);
      this.write();
    } else {
      const kind = this.kind();
      if (kind) this.write(`/browse/${kind}/${category ?? "all"}`);
    }
  }

  togglePrefix(prefix: string) {
    const now = this.prefixes();
    this.prefixes.set(now.includes(prefix) ? now.filter((p) => p !== prefix) : [...now, prefix]);
    this.write();
  }

  /** Between the user's countries and all of them. */
  toggleYourCountries() {
    this.allCountries.update((all) => !all);
    this.write();
  }

  setPrefixes(prefixes: readonly string[]) {
    this.prefixes.set(prefixes);
    this.write();
  }

  toggleUhd() {
    this.uhd.update((on) => !on);
    this.write();
  }

  toggleLiveNow() {
    this.liveNow.update((on) => !on);
    this.write();
  }

  /** Removes everything that narrows the current kind. */
  clear() {
    const hadCategory = this.category() != null;
    this.clearNarrowing();
    if (!this.search.active() && hadCategory) this.write(`/browse/${this.kind()}/all`);
    else this.write();
  }
}
