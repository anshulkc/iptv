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
  GroupedSearch,
  HomeRow,
  Item,
  KIND_TO_MEDIA_TYPE,
  MEDIA_KINDS,
  MediaKind,
  SearchGroup,
} from "../models";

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

/** A slice of a list, with the size of the whole list when it was asked for. */
export interface ItemRange {
  items: Item[];
  total?: number;
}

const BROWSE_VIEW_ALL = 0;
const BROWSE_VIEW_FAVORITES = 1;
/** Most items the backend returns for one `browse` call. */
export const BROWSE_MAX_LIMIT = 200;

/** `browse` request and response, as the backend defines them. */
interface BrowseRequest {
  source_ids: number[];
  media_types: number[];
  view?: number;
  group_id?: number | null;
  query?: string | null;
  sort?: number;
  offset?: number;
  limit?: number | null;
  include_total?: boolean;
  collapse_variants?: boolean;
}

interface BrowsePage {
  total?: number;
  offset: number;
  items: Item[];
}

/** `search_grouped` request and response, as the backend defines them. */
interface GroupedSearchRequest {
  query: string;
  source_ids: number[];
  scope?: number | null;
  limit?: number | null;
  collapse_variants?: boolean;
}

interface GroupedSearchResult {
  query: string;
  corrected_from?: string;
  mode: "empty" | "prefix" | "words" | "literal";
  index_ready: boolean;
  top?: Item;
  groups: { media_type: number; total: number; items: Item[] }[];
  categories: {
    id: number;
    name: string;
    media_type?: number;
    image?: string;
    source_id: number;
    item_count: number;
  }[];
}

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

  /**
   * Everything the search page shows for a query: the best match across
   * kinds, a group per kind with its real total, and matching categories.
   * Versions of the same title are collapsed into one entry.
   *
   * @param scope limit the search to one kind (for the scoped result list)
   * @param limit items per kind (backend default 12, at most 200)
   */
  async searchGrouped(query: string, scope?: MediaKind, limit?: number): Promise<GroupedSearch> {
    const request: GroupedSearchRequest = {
      query,
      source_ids: await this.enabledSourceIds(),
      scope: scope ? KIND_TO_MEDIA_TYPE[scope] : null,
      limit: limit ?? null,
      collapse_variants: true,
    };
    const result = await invoke<GroupedSearchResult>("search_grouped", { request });
    const groups: Record<MediaKind, SearchGroup> = {
      live: { items: [], total: 0 },
      movie: { items: [], total: 0 },
      series: { items: [], total: 0 },
    };
    for (const group of result.groups ?? []) {
      const kind = MEDIA_KINDS.find((k) => KIND_TO_MEDIA_TYPE[k] === group.media_type);
      if (kind) groups[kind] = { items: group.items ?? [], total: group.total ?? group.items?.length ?? 0 };
    }
    return {
      requested: query,
      query: result.query ?? query,
      correctedFrom: result.corrected_from || undefined,
      indexReady: result.index_ready !== false,
      top: result.top,
      groups,
      categories: (result.categories ?? []).map((category) => ({
        id: category.id,
        name: category.name,
        kind: MEDIA_KINDS.find((k) => KIND_TO_MEDIA_TYPE[k] === category.media_type),
        count: category.item_count,
      })),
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

  /**
   * A range of a section list, with versions of a title collapsed into one
   * entry. Films and series are listed by name, channels in provider order.
   * Ask for the total with the first range only; it costs a count.
   */
  async browseRange(
    kind: MediaKind,
    selection: BrowseSelection,
    offset: number,
    limit: number,
    includeTotal: boolean,
  ): Promise<ItemRange> {
    const request: BrowseRequest = {
      source_ids: await this.enabledSourceIds(),
      media_types: [KIND_TO_MEDIA_TYPE[kind]],
      view: selection === "fav" ? BROWSE_VIEW_FAVORITES : BROWSE_VIEW_ALL,
      group_id: typeof selection === "number" ? selection : null,
      sort: kind === "live" ? SortType.provider : SortType.alphabeticalAscending,
      offset,
      limit,
      include_total: includeTotal,
      collapse_variants: true,
    };
    const page = await invoke<BrowsePage>("browse", { request });
    return { items: page.items ?? [], total: page.total };
  }

  /** Every version of a title (qualities, languages), the given one included. */
  async variants(item: Item): Promise<Item[]> {
    const result = await invoke<{ channel_id: number; variants: Item[] }>("get_variants", {
      channelId: item.id,
    });
    return result.variants ?? [];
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
