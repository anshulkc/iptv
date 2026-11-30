import { Injectable, inject, signal } from "@angular/core";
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
/** Upper bound on pages walked for a season or episode list (36 each). */
const MAX_PAGES = 60;

/** A category of one kind, with how many items of that kind it holds. */
export interface Category {
  id: number;
  name: string;
  count: number | null;
}

/** A family of event streams as the provider spells it ("NBA GAME", "ESPN+"), with how many are on. */
export interface EventFamily {
  name: string;
  live: number;
  upcoming: number;
}

export interface EventsPage {
  items: Item[];
  total: number;
  families: EventFamily[];
}

export interface EventOptions {
  upcomingHours?: number;
  /** Only this family, in the provider's spelling. */
  family?: string | null;
  prefixes?: readonly string[];
  /** Order by the user's preferences and history (the backend's default). */
  personalise?: boolean;
  /** Only the user's countries, families and teams. */
  onlyPreferred?: boolean;
}

/** Ways to narrow a list of one kind, besides its category. */
export interface ItemFilters {
  /** Country or label prefixes: "US", "UK". */
  prefixes?: readonly string[];
  /** Only 4K. */
  uhd?: boolean;
  /** Only events that are on now. */
  liveNow?: boolean;
  /** Only this category (used when searching; browsing has it in the selection). */
  category?: number | null;
}

/**
 * What a list of one kind can be narrowed by. The backend counts rows, not
 * collapsed titles, so the counts are left out: they would not match the list.
 */
export interface Facets {
  prefixes: string[];
  categories: { id: number; name: string }[];
  has4k: boolean;
}

function filterFields(filters: ItemFilters | undefined): Partial<BrowseRequest> {
  if (!filters) return {};
  return {
    ...(filters.prefixes?.length ? { prefixes: [...filters.prefixes] } : {}),
    ...(filters.uhd ? { quality: ["4K"] } : {}),
    ...(filters.liveNow ? { event_states: ["live" as const] } : {}),
  };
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
  prefixes?: string[];
  quality?: string[];
  event_states?: ("live" | "upcoming" | "ended" | "empty")[];
  include_facets?: boolean;
}

interface RawFacets {
  prefixes: { prefix: string; count: number }[];
  categories: { id: number; name: string; count: number }[];
  has_4k: boolean;
}

interface BrowsePage {
  facets?: RawFacets;
  total?: number;
  corrected_from?: string;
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
  private categoryCache = new Map<MediaKind, Promise<Category[]>>();
  /** Category names by id, for saying where an item belongs. Filled as the category lists load. */
  readonly categoryNames = signal<ReadonlyMap<number, string>>(new Map());

  /** Loads the category lists of every kind, so lines can name an item's category. */
  loadCategoryNames() {
    for (const kind of MEDIA_KINDS) this.categories(kind).catch((e) => console.error(e));
  }
  private totalCache = new Map<MediaKind, Promise<number>>();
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
    this.categoryCache.clear();
    this.totalCache.clear();
    this.facetCache.clear();
  }

  async enabledSourceIds(): Promise<number[]> {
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

  /**
   * Events on air and starting soon, live first (most recently started on
   * top), then upcoming by start. Feeds of one event come back as one item.
   */
  async liveNow(limit: number, upcomingHours: number, options: EventOptions = {}): Promise<EventsPage> {
    return this.events(0, limit, { ...options, upcomingHours });
  }

  /** A range of the events on air and coming up, in the backend's order. */
  async events(offset: number, limit: number, options: EventOptions = {}): Promise<EventsPage> {
    const request = {
      source_ids: await this.enabledSourceIds(),
      states: ["live", "upcoming"],
      upcoming_hours: options.upcomingHours ?? null,
      family: options.family ?? null,
      prefixes: options.prefixes ?? [],
      personalise: options.personalise ?? true,
      only_preferred: options.onlyPreferred ?? false,
      offset,
      limit,
      collapse_variants: true,
    };
    const page = await invoke<{ total: number; items: Item[]; families?: EventFamily[] }>("list_events", { request });
    return { items: page.items ?? [], total: page.total ?? 0, families: page.families ?? [] };
  }

  homeRows(): Promise<HomeRow[]> {
    return invoke<HomeRow[]>("get_home_rows");
  }

  /**
   * The categories of one kind in provider order, each with the number of
   * titles it holds (versions collapsed, so it equals the total the list
   * shows for that category). Loaded once per kind and cached: the collapsed
   * film counts are the slow case.
   */
  categories(kind: MediaKind): Promise<Category[]> {
    let cached = this.categoryCache.get(kind);
    if (!cached) {
      cached = this.loadCategories(kind);
      this.categoryCache.set(kind, cached);
      cached.then(
        (categories) => {
          const names = new Map(this.categoryNames());
          for (const category of categories) names.set(category.id, category.name);
          this.categoryNames.set(names);
        },
        () => undefined,
      );
      cached.catch(() => this.categoryCache.delete(kind));
    }
    return cached;
  }

  private async loadCategories(kind: MediaKind): Promise<Category[]> {
    const request = {
      source_ids: await this.enabledSourceIds(),
      media_type: KIND_TO_MEDIA_TYPE[kind],
      collapse_variants: true,
    };
    const list = await invoke<{ id: number; name: string; item_count: number }[]>("list_categories", { request });
    return (list ?? []).map((category) => ({
      id: category.id,
      name: category.name ?? "",
      count: category.item_count ?? null,
    }));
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
    filters?: ItemFilters,
  ): Promise<ItemRange> {
    const request: BrowseRequest = {
      ...filterFields(filters),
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

  /**
   * A range of the results of a query for one kind, in the same order as
   * the grouped search and with no limit on how far it goes.
   */
  async searchRange(
    query: string,
    kind: MediaKind,
    offset: number,
    limit: number,
    includeTotal: boolean,
    filters?: ItemFilters,
  ): Promise<ItemRange> {
    const request: BrowseRequest = {
      ...filterFields(filters),
      group_id: filters?.category ?? null,
      source_ids: await this.enabledSourceIds(),
      media_types: [KIND_TO_MEDIA_TYPE[kind]],
      query,
      offset,
      limit,
      include_total: includeTotal,
      collapse_variants: true,
    };
    const page = await invoke<BrowsePage>("browse", { request });
    return { items: page.items ?? [], total: page.total };
  }

  /**
   * Where titles starting with `letter` begin in a list sorted by name: found
   * by halving the list, one row per step (about a dozen small requests),
   * since the backend has no command for it yet.
   */
  async letterOffset(kind: MediaKind, selection: BrowseSelection, letter: string, total: number, filters?: ItemFilters): Promise<number> {
    const key = (title: string) =>
      title
        .normalize("NFD")
        .replace(/[\u0300-\u036f]/g, "")
        .trim()
        .toUpperCase();
    let low = 0;
    let high = total;
    while (low < high) {
      const middle = (low + high) >> 1;
      const { items } = await this.browseRange(kind, selection, middle, 1, false, filters);
      const title = key(items[0]?.title ?? items[0]?.name ?? "");
      if (!title || title.localeCompare(letter, undefined, { sensitivity: "base" }) < 0) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  private facetCache = new Map<string, Promise<Facets>>();

  /**
   * What a kind (or the results of a query in it) can be narrowed by. Not
   * cheap on a whole kind, so it is asked once per kind and once per query,
   * never per page.
   */
  facets(kind: MediaKind, query = ""): Promise<Facets> {
    const key = `${kind}\n${query}`;
    let cached = this.facetCache.get(key);
    if (!cached) {
      cached = this.loadFacets(kind, query);
      // Whole-kind answers are kept; of the queries only the latest few.
      const queries = [...this.facetCache.keys()].filter((k) => !k.endsWith("\n"));
      if (query && queries.length >= 6) this.facetCache.delete(queries[0]);
      this.facetCache.set(key, cached);
      cached.catch(() => this.facetCache.delete(key));
    }
    return cached;
  }

  private async loadFacets(kind: MediaKind, query: string): Promise<Facets> {
    const request: BrowseRequest = {
      source_ids: await this.enabledSourceIds(),
      media_types: [KIND_TO_MEDIA_TYPE[kind]],
      query: query || null,
      offset: 0,
      limit: 1,
      include_total: false,
      collapse_variants: true,
      include_facets: true,
    };
    const facets = (await invoke<BrowsePage>("browse", { request })).facets;
    return {
      prefixes: (facets?.prefixes ?? []).map((entry) => entry.prefix),
      categories: (facets?.categories ?? []).map(({ id, name }) => ({ id, name })),
      has4k: !!facets?.has_4k,
    };
  }

  /** How many titles of one kind there are in all (versions collapsed). Counted once. */
  total(kind: MediaKind): Promise<number> {
    let cached = this.totalCache.get(kind);
    if (!cached) {
      cached = this.browseRange(kind, "*", 0, 1, true).then((range) => range.total ?? 0);
      this.totalCache.set(kind, cached);
      cached.catch(() => this.totalCache.delete(kind));
    }
    return cached;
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
    for (let page = 1; page <= MAX_PAGES; page++) {
      const batch = await fetch(page);
      all.push(...batch);
      if (batch.length < PAGE_SIZE) break;
    }
    return all;
  }

  /** Everything the user has hidden, of any kind. */
  hiddenItems(): Promise<Channel[]> {
    return this.allPages((page) => this.search({ view_type: ViewMode.Hidden, page }));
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
