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
