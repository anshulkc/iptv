import { Injectable, inject } from "@angular/core";
import { invoke } from "../../ipc";
import { CatalogService, ItemRange } from "../data/catalog.service";
import { Item } from "../models";

const BROWSE_VIEW_HISTORY = 3;
const EVERY_KIND = [0, 1, 2];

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
}
