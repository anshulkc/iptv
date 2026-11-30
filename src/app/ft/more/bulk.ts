import { BulkActionType } from "../../models/bulkActionType";
import { Filters } from "../../models/filters";
import { SortType } from "../../models/sortType";
import { ViewMode } from "../../models/viewMode";
import { BrowseSelection, ItemFilters } from "../data/catalog.service";
import { KIND_TO_MEDIA_TYPE, MediaKind } from "../models";

/** What can be done to many items at once. */
export type BulkAction = "hide" | "favorite" | "unfavorite";

/** The backend's code for each action (`bulk_update`). */
export const BULK_ACTION_CODE: Record<BulkAction, BulkActionType> = {
  hide: BulkActionType.Hide,
  favorite: BulkActionType.Favorite,
  unfavorite: BulkActionType.Unfavorite,
};

/**
 * `bulk_update` acts on everything a set of filters matches, not on chosen
 * items. It can stand for a whole list only when the list is exactly a
 * category or the favourites of one kind: not narrowed by country, 4K or
 * "live now", which those filters cannot say. All of a kind is left out on
 * purpose; nobody means to hide every channel they have.
 */
export function wholeListAllowed(selection: BrowseSelection, filters: ItemFilters | undefined): boolean {
  if (selection === "*") return false;
  return !(filters?.prefixes?.length || filters?.uhd || filters?.liveNow);
}

/** The filters that name a whole browse list, as the classic screen sent them. */
export function bulkFilters(sourceIds: number[], kind: MediaKind, selection: BrowseSelection): Filters {
  return {
    source_ids: sourceIds,
    media_types: [KIND_TO_MEDIA_TYPE[kind]],
    view_type: selection === "fav" ? ViewMode.Favorites : ViewMode.All,
    page: 1,
    ...(typeof selection === "number" ? { group_id: selection } : {}),
    use_keywords: false,
    sort: SortType.provider,
  };
}

const things = (count: number, kind: MediaKind) => {
  const one = kind === "live" ? "channel" : kind === "movie" ? "film" : "series";
  const many = kind === "live" ? "channels" : kind === "movie" ? "films" : "series";
  return `${count.toLocaleString()} ${count === 1 ? one : many}`;
};

const listName = (kind: MediaKind) => (kind === "live" ? "favourites" : "My list");

/** The sentence that asks before acting on chosen items. It says there is no undo, and the way back. */
export function selectionQuestion(action: BulkAction, count: number, kind: MediaKind): string {
  const what = things(count, kind);
  switch (action) {
    case "hide":
      return `Hide ${what}? There is no undo here; each can be shown again from Hidden.`;
    case "favorite":
      return `Add ${what} to ${listName(kind)}? There is no undo here; each can be removed again from its menu.`;
    case "unfavorite":
      return `Remove ${what} from ${listName(kind)}? There is no undo here.`;
  }
}

/** The same for a whole list, which also takes every version of each title. */
export function wholeListQuestion(action: BulkAction, total: number, kind: MediaKind, listTitle: string): string {
  const all = `everything in “${listTitle}” (${things(total, kind)}, every version of each)`;
  switch (action) {
    case "hide":
      return `Hide ${all}? There is no undo here; each can be shown again from Hidden.`;
    case "favorite":
      return `Add ${all} to ${listName(kind)}? There is no undo here.`;
    case "unfavorite":
      return `Remove ${all} from ${listName(kind)}? There is no undo here.`;
  }
}

/** The button that confirms it. */
export function confirmLabel(action: BulkAction, count: number, kind: MediaKind, whole: boolean): string {
  const n = whole ? "all" : count.toLocaleString();
  switch (action) {
    case "hide":
      return `Hide ${n}`;
    case "favorite":
      return `Add ${n} to ${listName(kind)}`;
    case "unfavorite":
      return `Remove ${n} from ${listName(kind)}`;
  }
}

/** What is said once it is done. `failed` of them could not be changed. */
export function doneText(action: BulkAction, done: number, failed: number, kind: MediaKind): string {
  const what = things(done, kind);
  const said = action === "hide" ? `${what} hidden.` : action === "favorite" ? `${what} added to ${listName(kind)}.` : `${what} removed from ${listName(kind)}.`;
  return failed ? `${said} ${failed.toLocaleString()} could not be changed.` : said;
}
