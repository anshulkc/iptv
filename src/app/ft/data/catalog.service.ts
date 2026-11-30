import { Injectable, inject } from "@angular/core";
import { invoke } from "../../ipc";
import { MemoryService } from "../../memory.service";
import { Channel } from "../../models/channel";
import { Filters } from "../../models/filters";
import { MediaType } from "../../models/mediaType";
import { Settings } from "../../models/settings";
import { SortType } from "../../models/sortType";
import { Source } from "../../models/source";
import { SourceType } from "../../models/sourceType";
import { ViewMode } from "../../models/viewMode";
import {
  CategoryCount,
  CategoryMatch,
  GroupedSearch,
  HomeRow,
  KIND_TO_MEDIA_TYPE,
  MEDIA_KINDS,
  MediaKind,
  SearchGroup,
} from "../models";
import { normalize, queryTokens } from "../search/highlight";

/** Size of one page of the backend's `search` command. */
export const PAGE_SIZE = 36;
/** Upper bound on category pages walked per kind (36 each). */
const MAX_CATEGORY_PAGES = 60;

/** A category of one kind, with how many items of that kind it holds. */
export interface Category {
  id: number;
  name: string;
  count: number | null;
}

/** What a section page lists: everything, the favourites, or one category. */
export type BrowseSelection = "*" | "fav" | number;

export interface Library {
  settings: Settings;
  sources: Source[];
}

/**
 * Everything the new screens read from or write to the backend, one method
 * per need. Screens never call `invoke` themselves, so when a backend
 * command changes (for example when `search_grouped` replaces the three
 * `search` calls below) this file is the only one to edit.
 */
@Injectable({ providedIn: "root" })
export class CatalogService {
  private memory = inject(MemoryService);
  private library?: Promise<Library>;
  private categoryCountCache?: Promise<CategoryCount[]>;
  private categoryCache = new Map<MediaKind, Promise<Category[]>>();
  /** Series whose episode list was fetched from the provider in this session. */
  private episodesFetched = new Map<number, Promise<void>>();

  /** Settings and sources, loaded once. Also fills the state the old screens share. */
  loadLibrary(): Promise<Library> {
    this.library ??= Promise.all([
      invoke<Settings>("get_settings"),
      invoke<Source[]>("get_sources"),
    ]).then(([settings, sources]) => {
      this.memory.trayEnabled = settings.enable_tray_icon ?? true;
      this.memory.AlwaysAskSave = settings.always_ask_save ?? false;
      this.memory.Sources = new Map(sources.filter((s) => s.enabled).map((s) => [s.id!, s]));
      this.memory.CustomSourceIds = new Set(
        sources.filter((s) => s.source_type == SourceType.Custom).map((s) => s.id!),
      );
      this.memory.XtreamSourceIds = new Set(
        sources.filter((s) => s.source_type == SourceType.Xtream).map((s) => s.id!),
      );
      return { settings, sources };
    });
    // A failed load must not be remembered.
    this.library.catch(() => (this.library = undefined));
    return this.library;
  }

  /** Forget cached library data, after sources were added, removed or refreshed. */
  invalidate() {
    this.library = undefined;
    this.categoryCountCache = undefined;
    this.categoryCache.clear();
  }

  private async enabledSourceIds(): Promise<number[]> {
    const { sources } = await this.loadLibrary();
    return sources.filter((s) => s.enabled).map((s) => s.id!);
  }

  private async filters(overrides: Partial<Filters>): Promise<Filters> {
    return {
      source_ids: await this.enabledSourceIds(),
      view_type: ViewMode.All,
      media_types: [MediaType.livestream, MediaType.movie, MediaType.serie],
      page: 1,
      use_keywords: false,
      sort: SortType.provider,
      ...overrides,
    };
  }

  private async search(overrides: Partial<Filters>): Promise<Channel[]> {
    return invoke<Channel[]>("search", { filters: await this.filters(overrides) });
  }

  /** One page of results of one kind for a query. */
  searchPage(query: string, kind: MediaKind, page: number): Promise<Channel[]> {
    return this.search({ query, media_types: [KIND_TO_MEDIA_TYPE[kind]], page });
  }

  /**
   * Everything the search page shows for a query.
   *
   * Until the backend's `search_grouped` lands this is composed from one
   * `search` call per kind plus a category search, so totals are lower
   * bounds once a kind fills a page and there is no typo correction.
   */
  async searchGrouped(query: string): Promise<GroupedSearch> {
    const [live, movie, series, categories, counts] = await Promise.all([
      this.searchPage(query, "live", 1),
      this.searchPage(query, "movie", 1),
      this.searchPage(query, "series", 1),
      this.search({ query, view_type: ViewMode.Categories }).catch(() => [] as Channel[]),
      this.categoryCounts().catch(() => [] as CategoryCount[]),
    ]);
    const group = (items: Channel[]): SearchGroup => ({
      items,
      total: items.length,
      totalIsLowerBound: items.length >= PAGE_SIZE,
    });
    const groups = { live: group(live), movie: group(movie), series: group(series) };
    return {
      query,
      top: pickTopResult(query, groups),
      groups,
      categories: categories
        .filter((c) => c.media_type == MediaType.group && c.id != null)
        .slice(0, 8)
        .map((c) => describeCategory(c, counts)),
    };
  }

  homeRows(): Promise<HomeRow[]> {
    return invoke<HomeRow[]>("get_home_rows");
  }

  categoryCounts(): Promise<CategoryCount[]> {
    this.categoryCountCache ??= invoke<CategoryCount[]>("get_category_counts");
    this.categoryCountCache.catch(() => (this.categoryCountCache = undefined));
    return this.categoryCountCache;
  }

  /**
   * The categories that hold items of one kind, in provider order.
   *
   * The backend lists categories 36 at a time through `search`, so this walks
   * the pages once and caches the result. A single "all categories" command
   * would replace the loop.
   */
  categories(kind: MediaKind): Promise<Category[]> {
    let cached = this.categoryCache.get(kind);
    if (!cached) {
      cached = this.loadCategories(kind);
      this.categoryCache.set(kind, cached);
      cached.catch(() => this.categoryCache.delete(kind));
    }
    return cached;
  }

  private async loadCategories(kind: MediaKind): Promise<Category[]> {
    const mediaType = KIND_TO_MEDIA_TYPE[kind];
    const counts = new Map<number, number>();
    for (const entry of await this.categoryCounts().catch(() => [] as CategoryCount[])) {
      if (entry.media_type === mediaType) counts.set(entry.group_id, entry.count);
    }
    const categories: Category[] = [];
    for (let page = 1; page <= MAX_CATEGORY_PAGES; page++) {
      const batch = await this.search({
        view_type: ViewMode.Categories,
        media_types: [mediaType],
        page,
      });
      for (const group of batch) {
        if (group.media_type != MediaType.group || group.id == null) continue;
        categories.push({ id: group.id, name: group.name ?? "", count: counts.get(group.id) ?? null });
      }
      if (batch.length < PAGE_SIZE) break;
    }
    return categories;
  }

  /** One page of a section list. Films and series are listed by name, channels in provider order. */
  browsePage(kind: MediaKind, selection: BrowseSelection, page: number): Promise<Channel[]> {
    const base: Partial<Filters> = {
      media_types: [KIND_TO_MEDIA_TYPE[kind]],
      page,
      sort: kind === "live" ? SortType.provider : SortType.alphabeticalAscending,
    };
    if (selection === "*") return this.search(base);
    if (selection === "fav") return this.search({ ...base, view_type: ViewMode.Favorites });
    return this.search({ ...base, view_type: ViewMode.Categories, group_id: selection });
  }

  /** The seasons of a series. Asks the provider for its episode list first, once per session. */
  async seasons(series: Channel): Promise<Channel[]> {
    await this.fetchEpisodes(series);
    return this.allPages((page) => this.search(this.seriesFilters(series, page)));
  }

  /** The episodes of one season, in order. */
  episodes(series: Channel, seasonId: number): Promise<Channel[]> {
    return this.allPages((page) => this.search({ ...this.seriesFilters(series, page), season: seasonId }));
  }

  private seriesFilters(series: Channel, page: number): Partial<Filters> {
    return {
      // The backend keeps a series' own id in its url field.
      series_id: parseInt(series.url ?? "", 10),
      source_ids: [series.source_id!],
      page,
    };
  }

  private fetchEpisodes(series: Channel): Promise<void> {
    const id = series.id!;
    let fetched = this.episodesFetched.get(id);
    if (!fetched) {
      fetched = invoke<void>("get_episodes", { channel: series });
      this.episodesFetched.set(id, fetched);
      fetched.catch(() => this.episodesFetched.delete(id));
    }
    return fetched;
  }

  private async allPages(fetch: (page: number) => Promise<Channel[]>): Promise<Channel[]> {
    const all: Channel[] = [];
    for (let page = 1; page <= MAX_CATEGORY_PAGES; page++) {
      const batch = await fetch(page);
      all.push(...batch);
      if (batch.length < PAGE_SIZE) break;
    }
    return all;
  }

  /** Whether a source with this name exists already. */
  sourceNameExists(name: string): Promise<boolean> {
    return invoke<boolean>("source_name_exists", { name });
  }

  /**
   * Adds a source and imports its catalogue. Resolves when the import is
   * done, which can take a while for a large playlist.
   */
  async addSource(source: Source): Promise<void> {
    switch (source.source_type) {
      case SourceType.M3U:
        await invoke("get_m3u8", { source });
        break;
      case SourceType.M3ULink:
        await invoke("get_m3u8_from_link", { source });
        break;
      case SourceType.Xtream:
        await invoke("get_xtream", { source });
        break;
      case SourceType.Custom:
        await invoke("add_custom_source", { name: source.name });
        break;
      default:
        throw new Error("Unsupported source type");
    }
    this.invalidate();
  }

  /** Imports a Fred TV export file as a new custom source. */
  async importSource(path: string, nameOverride?: string): Promise<void> {
    await invoke("import", { path, nameOverride });
    this.invalidate();
  }

  /** Marks or unmarks a channel, film or series as a favourite. */
  setFavorite(channel: Channel, favorite: boolean): Promise<void> {
    return invoke<void>(favorite ? "favorite_channel" : "unfavorite_channel", {
      channelId: channel.id,
    });
  }
}

/** The kind and item count of a category, from the per-kind counts. */
export function describeCategory(category: Channel, counts: CategoryCount[]): CategoryMatch {
  const own = counts.filter((c) => c.group_id === category.id);
  const biggest = own.sort((a, b) => b.count - a.count)[0];
  const kind = biggest
    ? MEDIA_KINDS.find((k) => KIND_TO_MEDIA_TYPE[k] === biggest.media_type)
    : undefined;
  return {
    id: category.id!,
    name: category.name ?? "",
    kind,
    count: own.length ? own.reduce((sum, c) => sum + c.count, 0) : undefined,
  };
}

/**
 * Chooses the "top result" among the best hit of each kind: the one whose
 * name matches the query most directly, live channels first on a tie.
 * Temporary: `search_grouped` will rank across kinds on the backend.
 */
export function pickTopResult(
  query: string,
  groups: Record<MediaKind, SearchGroup>,
): Channel | undefined {
  const tokens = queryTokens(query);
  const wanted = tokens.join(" ");
  let best: Channel | undefined;
  let bestScore = -1;
  for (const kind of MEDIA_KINDS) {
    const candidate = groups[kind].items[0];
    if (!candidate) continue;
    const words = queryTokens(candidate.name ?? "");
    const name = words.join(" ");
    let score = 0;
    if (name === wanted) score = 4;
    else if (name.startsWith(wanted)) score = 3;
    else if (words.some((word) => word === tokens[0])) score = 2;
    else if (normalize(candidate.name ?? "").includes(wanted)) score = 1;
    if (score > bestScore) {
      bestScore = score;
      best = candidate;
    }
  }
  return best;
}
