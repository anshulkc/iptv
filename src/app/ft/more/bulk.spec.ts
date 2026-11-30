import { BulkActionType } from "../../models/bulkActionType";
import { BULK_ACTION_CODE, bulkFilters, confirmLabel, doneText, selectionQuestion, wholeListAllowed, wholeListQuestion } from "./bulk";

describe("bulk actions", () => {
  it("names a category of one kind the way bulk_update expects", () => {
    expect(bulkFilters([1, 2], "live", 1004)).toEqual({ source_ids: [1, 2], media_types: [0], view_type: 0, page: 1, group_id: 1004, use_keywords: false, sort: 2 });
  });

  it("names the favourites of one kind", () => {
    expect(bulkFilters([1], "movie", "fav")).toEqual({ source_ids: [1], media_types: [1], view_type: 1, page: 1, use_keywords: false, sort: 2 });
  });

  it("uses the classic screen's action codes", () => {
    expect(BULK_ACTION_CODE).toEqual({ hide: BulkActionType.Hide, favorite: BulkActionType.Favorite, unfavorite: BulkActionType.Unfavorite });
    expect([BULK_ACTION_CODE.hide, BULK_ACTION_CODE.favorite, BULK_ACTION_CODE.unfavorite]).toEqual([0, 2, 3]);
  });

  it("offers a whole list only where the filters can say exactly that list", () => {
    expect(wholeListAllowed(1004, {})).toBe(true);
    expect(wholeListAllowed("fav", { prefixes: [], uhd: false, liveNow: false })).toBe(true);
    expect(wholeListAllowed("*", {})).toBe(false);
    expect(wholeListAllowed(1004, { prefixes: ["US"] })).toBe(false);
    expect(wholeListAllowed(1004, { uhd: true })).toBe(false);
    expect(wholeListAllowed(1004, { liveNow: true })).toBe(false);
  });

  it("asks with the count, and says there is no undo", () => {
    expect(selectionQuestion("hide", 3, "live")).toBe("Hide 3 channels? There is no undo here; each can be shown again from Hidden.");
    expect(selectionQuestion("favorite", 1, "movie")).toBe("Add 1 film to My list? There is no undo here; each can be removed again from its menu.");
    expect(selectionQuestion("unfavorite", 2, "live")).toBe("Remove 2 channels from favourites? There is no undo here.");
    expect(wholeListQuestion("hide", 1204, "live", "US · Sports")).toBe(
      "Hide everything in “US · Sports” (1,204 channels, every version of each)? There is no undo here; each can be shown again from Hidden.",
    );
  });

  it("labels the confirming button and the outcome", () => {
    expect(confirmLabel("hide", 3, "live", false)).toBe("Hide 3");
    expect(confirmLabel("favorite", 3, "series", true)).toBe("Add all to My list");
    expect(doneText("hide", 3, 0, "live")).toBe("3 channels hidden.");
    expect(doneText("favorite", 2, 1, "movie")).toBe("2 films added to My list. 1 could not be changed.");
  });
});
