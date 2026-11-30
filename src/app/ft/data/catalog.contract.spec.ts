import { TestBed } from "@angular/core/testing";
import { Item, MEDIA_KINDS, MediaKind, kindOf } from "../models";
import { describe as describeItem, titleOf } from "../ui/describe";
import { REAL_REPLIES } from "./catalog.contract.fixture";
import { CatalogService } from "./catalog.service";

/**
 * Feeds replies captured from the real backend through the catalogue's
 * mapping code, and checks the requests it sends against the ones the Rust
 * contract test (src-tauri/src/ipc_contract_tests.rs) proves the backend
 * accepts. Tauri is replaced at its lowest point, so `ipc.ts` runs as in the app.
 */
describe("CatalogService against real backend replies", () => {
  const MEDIA_TYPE: Record<MediaKind, number> = { live: 0, movie: 1, series: 2 };
  const BROWSE_REPLY = ["browse_live", "browse_movie", "browse_series"];
  let calls: { cmd: string; args: any }[];
  let catalog: CatalogService;
  const sent = (cmd: string) => calls.filter((call) => call.cmd === cmd).map((call) => call.args);
  const reply = <T>(key: string) => structuredClone(REAL_REPLIES[key]) as T;

  beforeEach(() => {
    calls = [];
    (window as any).__TAURI_INTERNALS__ = {
      invoke: async (cmd: string, args: any) => {
        // What crosses the bridge is JSON: undefined fields do not exist.
        args = args === undefined ? {} : JSON.parse(JSON.stringify(args));
        calls.push({ cmd, args });
        switch (cmd) {
          case "is_container":
            return false;
          case "get_settings":
            return { zoom: null, enable_tray_icon: null, always_ask_save: null, refresh_on_start: null };
          case "get_sources":
            // Not captured: the sources table holds the provider's credentials.
            return [
              { id: 1, name: "Provider", source_type: 2, enabled: true, use_tvg_id: null, user_agent: null, max_streams: null, stream_user_agent: null },
              { id: 2, name: "Off", source_type: 3, enabled: false, use_tvg_id: null, user_agent: null, max_streams: null, stream_user_agent: null },
            ];
          case "browse":
            return reply(args.request.include_facets ? "browse_facets" : BROWSE_REPLY[args.request.media_types[0]]);
          case "list_categories":
            return reply(`list_categories_${args.request.media_type}`);
          default:
            if (!(cmd in REAL_REPLIES)) throw new Error(`no captured reply for ${cmd}`);
            return reply(cmd);
        }
      },
    };
    TestBed.configureTestingModule({});
    catalog = TestBed.inject(CatalogService);
  });

  afterEach(() => delete (window as any).__TAURI_INTERNALS__);

  /** A line can be drawn for the item: it has a kind, a title and a description. */
  function expectDrawable(item: Item) {
    expect(kindOf(item)).withContext(item.name ?? "").toBeDefined();
    expect(titleOf(item).length).withContext(item.name ?? "").toBeGreaterThan(0);
    const description = describeItem(item, item.event?.starts_at ?? 0, "Category");
    expect(description).toBeDefined();
    expect(item.variant_count).toBeGreaterThanOrEqual(1);
  }

  it("maps a grouped search", async () => {
    const result = await catalog.searchGrouped("espn");
    expect(sent("search_grouped")).toEqual([
      { request: { query: "espn", source_ids: [1], scope: null, limit: null, collapse_variants: true } },
    ]);
    expect(result.query).toBe("espn");
    expect(result.correctedFrom).toBeUndefined();
    expect(result.indexReady).toBeTrue();
    expectDrawable(result.top!);
    for (const kind of MEDIA_KINDS) {
      const group = result.groups[kind];
      expect(group.total).toBeGreaterThanOrEqual(group.items.length);
      group.items.forEach(expectDrawable);
      for (const item of group.items) expect(kindOf(item)).toBe(kind);
    }
    expect(result.groups.live.items.length).toBeGreaterThan(0);
    for (const category of result.categories) {
      expect(category.kind).toBeDefined();
      expect(category.count).toEqual(jasmine.any(Number));
      expect(category.name.length).toBeGreaterThan(0);
    }
  });

  it("maps section lists, their totals and their filters", async () => {
    for (const kind of MEDIA_KINDS) {
      const range = await catalog.browseRange(kind, "*", 0, 120, true);
      expect(range.total).toBeGreaterThan(range.items.length);
      expect(range.items.length).toBe(3);
      range.items.forEach(expectDrawable);
      for (const item of range.items) expect(kindOf(item)).toBe(kind);
    }
    expect(sent("browse")[1]).toEqual({
      request: {
        source_ids: [1],
        media_types: [1],
        view: 0,
        group_id: null,
        sort: 0,
        offset: 0,
        limit: 120,
        include_total: true,
        collapse_variants: true,
      },
    });
    await catalog.browseRange("live", "fav", 120, 120, false, { prefixes: ["US"], uhd: true, liveNow: true });
    expect(sent("browse")[3]).toEqual({
      request: {
        prefixes: ["US"],
        quality: ["4K"],
        event_states: ["live"],
        source_ids: [1],
        media_types: [0],
        view: 1,
        group_id: null,
        sort: 2,
        offset: 120,
        limit: 120,
        include_total: false,
        collapse_variants: true,
      },
    });
    await catalog.searchRange("joker", "movie", 0, 120, true, { category: 7 });
    expect(sent("browse")[4]).toEqual({
      request: {
        group_id: 7,
        source_ids: [1],
        media_types: [1],
        query: "joker",
        offset: 0,
        limit: 120,
        include_total: true,
        collapse_variants: true,
      },
    });
    // A series keeps its own numeric id in the url field: seasons are asked for by it.
    const series = (await catalog.browseRange("series", "*", 0, 120, true)).items[0];
    expect(parseInt(series.url ?? "", 10)).toEqual(jasmine.any(Number));
    expect(Number.isNaN(parseInt(series.url ?? "", 10))).toBeFalse();
  });

  it("maps facets", async () => {
    const facets = await catalog.facets("movie");
    expect(sent("browse")).toEqual([
      {
        request: {
          source_ids: [1],
          media_types: [1],
          query: null,
          offset: 0,
          limit: 1,
          include_total: false,
          collapse_variants: true,
          include_facets: true,
        },
      },
    ]);
    expect(facets.has4k).toEqual(jasmine.any(Boolean));
    expect(facets.prefixes.length).toBeGreaterThan(0);
    for (const prefix of facets.prefixes) expect(prefix).toEqual(jasmine.any(String));
    expect(facets.categories.length).toBeGreaterThan(0);
    for (const category of facets.categories) {
      expect(category).toEqual({ id: jasmine.any(Number), name: jasmine.any(String) });
    }
  });

  it("maps categories and remembers their names", async () => {
    for (const kind of MEDIA_KINDS) {
      const categories = await catalog.categories(kind);
      expect(categories.length).toBeGreaterThan(0);
      for (const category of categories) {
        expect(category.count).toEqual(jasmine.any(Number));
        expect(catalog.categoryNames().get(category.id)).toBe(category.name);
      }
      expect(sent("list_categories").at(-1)).toEqual({
        request: { source_ids: [1], media_type: MEDIA_TYPE[kind], collapse_variants: true },
      });
    }
  });

  it("maps the events on air and coming up", async () => {
    const page = await catalog.liveNow(6, 12);
    expect(sent("list_events")).toEqual([
      {
        request: {
          source_ids: [1],
          states: ["live", "upcoming"],
          upcoming_hours: 12,
          family: null,
          prefixes: [],
          personalise: true,
          only_preferred: false,
          offset: 0,
          limit: 6,
          collapse_variants: true,
        },
      },
    ]);
    expect(page.total).toBeGreaterThanOrEqual(page.items.length);
    expect(page.items.length).toBeGreaterThan(0);
    for (const item of page.items) {
      expectDrawable(item);
      expect(item.event).toBeDefined();
      expect(["live", "upcoming"]).toContain(item.event!.state);
      expect(item.event!.starts_at).toEqual(jasmine.any(Number));
      if (item.reason) expect(["team", "family", "history", "country", "big_event"]).toContain(item.reason);
    }
    for (const family of page.families) {
      expect(family).toEqual({ name: jasmine.any(String), live: jasmine.any(Number), upcoming: jasmine.any(Number) });
    }
  });

  it("maps the versions of a title and the home rows", async () => {
    const film = (await catalog.browseRange("movie", "*", 0, 120, true)).items[0];
    const variants = await catalog.variants(film);
    expect(sent("get_variants")).toEqual([{ channelId: film.id }]);
    expect(variants.length).toBeGreaterThan(1);
    variants.forEach(expectDrawable);
    for (const variant of variants) expect(variant.variant_label).toEqual(jasmine.any(String));

    const rows = await catalog.homeRows();
    expect(Array.isArray(rows)).toBeTrue();
    for (const row of rows) {
      expect(["continue", "favorites", "usual", "most_watched", "category"]).toContain(row.kind);
      row.channels.forEach(expectDrawable);
      if (row.progress) expect(row.progress.length).toBe(row.channels.length);
    }
  });

  it("sends favourites under the channel's id", async () => {
    await catalog.setFavorite({ id: 5 }, true).catch(() => undefined);
    await catalog.setFavorite({ id: 5 }, false).catch(() => undefined);
    expect(calls.filter((call) => call.cmd.endsWith("favorite_channel"))).toEqual([
      { cmd: "favorite_channel", args: { channelId: 5 } },
      { cmd: "unfavorite_channel", args: { channelId: 5 } },
    ]);
  });
});
