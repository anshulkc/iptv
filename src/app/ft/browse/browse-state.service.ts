import { Injectable, signal } from "@angular/core";
import { BrowseSelection } from "../data/catalog.service";
import { MediaKind } from "../models";

/** Remembers which category each section was on, for coming back to it. */
@Injectable({ providedIn: "root" })
export class BrowseStateService {
  private readonly selection = signal<ReadonlyMap<MediaKind, BrowseSelection>>(new Map());

  /** Reactive: a computed that calls this follows later changes. */
  get(kind: MediaKind): BrowseSelection {
    return this.selection().get(kind) ?? "*";
  }

  set(kind: MediaKind, selection: BrowseSelection) {
    if (this.get(kind) === selection) return;
    const next = new Map(this.selection());
    next.set(kind, selection);
    this.selection.set(next);
  }
}

/** Reads a `cat` query parameter: "fav", a category id, or everything. */
export function parseSelection(param: string | null | undefined): BrowseSelection | undefined {
  if (param == null || param === "") return undefined;
  if (param === "fav" || param === "*") return param;
  const id = Number(param);
  return Number.isInteger(id) ? id : undefined;
}
