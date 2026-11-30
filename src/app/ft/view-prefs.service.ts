import { Injectable, signal } from "@angular/core";
import { CollectionLayout } from "./ui/blocks";

const KEY = "ft.titleLayout";

function stored(): CollectionLayout {
  try {
    return localStorage.getItem(KEY) === "posters" ? "posters" : "lines";
  } catch {
    return "lines";
  }
}

/**
 * How lists of films and series are drawn: one line each (the default) or a
 * grid of posters. Remembered between sessions. Channels are always lines.
 */
@Injectable({ providedIn: "root" })
export class ViewPrefsService {
  readonly titleLayout = signal<CollectionLayout>(stored());
  /** True while a page shows posters, so the column can widen for them. */
  readonly wide = signal(false);

  setTitleLayout(layout: CollectionLayout) {
    this.titleLayout.set(layout);
    try {
      localStorage.setItem(KEY, layout);
    } catch {
      // Without storage the choice lasts for the session.
    }
  }
}
