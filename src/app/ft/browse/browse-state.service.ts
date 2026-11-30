import { Injectable } from "@angular/core";
import { BrowseSelection } from "../data/catalog.service";
import { MediaKind } from "../models";

/** Remembers which category each section was on, for coming back to it. */
@Injectable({ providedIn: "root" })
export class BrowseStateService {
  private readonly selection = new Map<MediaKind, BrowseSelection>();

  get(kind: MediaKind): BrowseSelection {
    return this.selection.get(kind) ?? "*";
  }

  set(kind: MediaKind, selection: BrowseSelection) {
    this.selection.set(kind, selection);
  }
}

/** Reads a `cat` query parameter: "fav", a category id, or everything. */
export function parseSelection(param: string | null | undefined): BrowseSelection | undefined {
  if (param == null || param === "") return undefined;
  if (param === "fav" || param === "*") return param;
  const id = Number(param);
  return Number.isInteger(id) ? id : undefined;
}
