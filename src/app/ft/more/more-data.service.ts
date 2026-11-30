import { Injectable, inject } from "@angular/core";
import { invoke } from "../../ipc";
import { Channel } from "../../models/channel";
import { MediaType } from "../../models/mediaType";
import { SortType } from "../../models/sortType";
import { ViewMode } from "../../models/viewMode";
import { CatalogService, ItemRange, PAGE_SIZE } from "../data/catalog.service";
import { Item } from "../models";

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
}
