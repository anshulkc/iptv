import { Injectable, inject } from "@angular/core";
import { invoke, open, save } from "../../ipc";
import { Channel } from "../../models/channel";
import { CustomChannel } from "../../models/customChannel";
import { CustomChanelExtraData } from "../../models/customChannelExtraData";
import { CHANNEL_EXTENSION } from "../../models/extensions";
import { Group } from "../../models/group";
import { MediaType } from "../../models/mediaType";
import { SortType } from "../../models/sortType";
import { ViewMode } from "../../models/viewMode";
import { sanitizeFileName } from "../../utils";
import { BrowseSelection, CatalogService, ItemRange, PAGE_SIZE } from "../data/catalog.service";
import { Item, MediaKind } from "../models";
import { BULK_ACTION_CODE, BulkAction, bulkFilters } from "./bulk";

const BROWSE_VIEW_HISTORY = 3;
const EVERY_KIND = [0, 1, 2];
/** Upper bound on pages walked for a list that is read whole (36 rows each). */
const MAX_PAGES = 60;

/** A category the user has hidden. */
export interface HiddenCategory {
  id: number;
  name: string;
  sourceId?: number;
}

/**
 * Backend access for the pages in this folder, one method per need, so the
 * exact command names and argument shapes are in one place.
 */
@Injectable({ providedIn: "root" })
export class MoreDataService {
  private catalog = inject(CatalogService);

  private async enabledSourceIds(): Promise<number[]> {
    const { sources } = await this.catalog.loadLibrary();
    return sources.filter((s) => s.enabled).map((s) => s.id!);
  }

  // ---- watch history ----

  /** A range of everything watched, of any kind, most recent first. */
  async history(offset: number, limit: number, includeTotal: boolean): Promise<ItemRange> {
    const request = {
      source_ids: await this.enabledSourceIds(),
      media_types: EVERY_KIND,
      view: BROWSE_VIEW_HISTORY,
      offset,
      limit,
      include_total: includeTotal,
    };
    const page = await invoke<{ items: Item[]; total?: number }>("browse", { request });
    return { items: page.items ?? [], total: page.total };
  }

  /** Forgets everything watched, and what was learned from it. */
  clearHistory(): Promise<void> {
    return invoke<void>("clear_history");
  }

  // ---- hidden categories ----

  /** Hides a whole category, or shows it again. */
  async setCategoryHidden(id: number, hidden: boolean): Promise<void> {
    await invoke<void>("hide_group", { id, hidden });
    // Category lists and counts no longer match what was cached.
    this.catalog.invalidate();
  }

  /** The categories the user has hidden, by name. (The hidden view lists hidden items and categories together.) */
  async hiddenCategories(): Promise<HiddenCategory[]> {
    const source_ids = await this.enabledSourceIds();
    const found: HiddenCategory[] = [];
    for (let page = 1; page <= MAX_PAGES; page++) {
      const filters = { source_ids, view_type: ViewMode.Hidden, media_types: EVERY_KIND, page, use_keywords: false, sort: SortType.provider };
      const rows = await invoke<Channel[]>("search", { filters });
      for (const row of rows) {
        if (row.media_type === MediaType.group && row.id != null) found.push({ id: row.id, name: row.name ?? "", sourceId: row.source_id });
      }
      if (rows.length < PAGE_SIZE) break;
    }
    return found;
  }

  // ---- custom lists: the user's own channels and categories ----

  private async wholeList(filters: (page: number) => object): Promise<Channel[]> {
    const all: Channel[] = [];
    for (let page = 1; page <= MAX_PAGES; page++) {
      const rows = await invoke<Channel[]>("search", { filters: filters(page) });
      all.push(...rows);
      if (rows.length < PAGE_SIZE) break;
    }
    return all;
  }

  /** Every channel and film of a custom list, in the order they were added. */
  customChannels(sourceId: number): Promise<Channel[]> {
    return this.wholeList((page) => ({ source_ids: [sourceId], view_type: ViewMode.All, media_types: EVERY_KIND, page, use_keywords: false, sort: SortType.provider }));
  }

  /** The categories of a custom list (those not hidden), with their images. */
  async customCategories(sourceId: number): Promise<Group[]> {
    const rows = await this.wholeList((page) => ({ source_ids: [sourceId], view_type: ViewMode.Categories, media_types: EVERY_KIND, page, use_keywords: false, sort: SortType.provider }));
    return rows.map((row) => ({ id: row.id, name: row.name, image: row.image, source_id: row.source_id ?? sourceId }));
  }

  /** The request headers stored for a custom channel, and its category. */
  customChannelExtra(id: number, groupId: number | undefined): Promise<CustomChanelExtraData> {
    return invoke<CustomChanelExtraData>("get_custom_channel_extra_data", { id, groupId });
  }

  /** Whether the list already has a channel with this name and address. */
  channelExists(name: string, url: string, sourceId: number): Promise<boolean> {
    return invoke<boolean>("channel_exists", { name, url, sourceId });
  }

  async addCustomChannel(channel: CustomChannel): Promise<void> {
    await invoke<void>("add_custom_channel", { channel });
    this.catalog.invalidate();
  }

  async editCustomChannel(channel: CustomChannel): Promise<void> {
    await invoke<void>("edit_custom_channel", { channel });
    this.catalog.invalidate();
  }

  async deleteCustomChannel(id: number): Promise<void> {
    await invoke<void>("delete_custom_channel", { id });
    this.catalog.invalidate();
  }

  /** Asks where to save, then writes a file another Fred TV can import. False when cancelled. */
  async shareCustomChannel(channel: Channel): Promise<string | false> {
    const path = await save({
      canCreateDirectories: true,
      title: "Select where to export channel",
      defaultPath: sanitizeFileName(channel.name ?? "channel") + CHANNEL_EXTENSION,
    });
    if (!path) return false;
    await invoke<void>("share_custom_channel", { channel, path });
    return path;
  }

  /** Whether a custom list already has a category with this name. */
  categoryExists(name: string, sourceId: number): Promise<boolean> {
    return invoke<boolean>("group_exists", { name, sourceId });
  }

  async addCustomCategory(group: Group): Promise<void> {
    await invoke<void>("add_custom_group", { group });
    this.catalog.invalidate();
  }

  async editCustomCategory(group: Group): Promise<void> {
    await invoke<void>("edit_custom_group", { group });
    this.catalog.invalidate();
  }

  /** Whether any channel is in this category. */
  categoryNotEmpty(id: number): Promise<boolean> {
    return invoke<boolean>("group_not_empty", { id });
  }

  /**
   * Deletes a category. Its channels move to `moveTo`, or are left without a
   * category when that is null; `hasChannels` false skips the move.
   */
  async deleteCustomCategory(id: number, hasChannels: boolean, moveTo: number | null): Promise<void> {
    if (hasChannels) await invoke<void>("delete_custom_group", { id, newId: moveTo ?? undefined, doChannelsUpdate: true });
    else await invoke<void>("delete_custom_group", { id, doChannelsUpdate: false });
    this.catalog.invalidate();
  }

  /** Lets the user pick an exported channel or category file. Null when cancelled. */
  pickImportFile(): Promise<string | null> {
    return open({
      multiple: false,
      directory: false,
      canCreateDirectories: false,
      title: "Select Fred TV export file",
      filters: [{ name: "extension", extensions: ["otv", "otvg"] }],
    }) as Promise<string | null>;
  }

  /** Imports an exported channel (.otv) or category (.otvg) into a custom list. */
  async importInto(sourceId: number, path: string, nameOverride: string | undefined): Promise<void> {
    await invoke<void>("import", { sourceId, path, nameOverride });
    this.catalog.invalidate();
  }

  // ---- many items at once ----

  /**
   * Hides or (un)favourites everything in a category, or in the favourites,
   * of one kind: every row the filters match, so every version of a title.
   */
  async bulkUpdate(kind: MediaKind, selection: BrowseSelection, action: BulkAction): Promise<void> {
    const filters = bulkFilters(await this.enabledSourceIds(), kind, selection);
    await invoke<void>("bulk_update", { filters, action: BULK_ACTION_CODE[action] });
    this.catalog.invalidate();
  }
}
