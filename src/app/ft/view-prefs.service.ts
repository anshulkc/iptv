import { Injectable, signal } from "@angular/core";
import { CollectionLayout } from "./ui/blocks";

const KEY = "ft.titleLayout";

function stored(): CollectionLayout {
  try {
    return localStorage.getItem(KEY) === "lines" ? "lines" : "posters";
  } catch {
    return "posters";
  }
}

/**
 * How lists of films and series are drawn: a grid of posters (the default)
 * or one line each. Remembered between sessions. Channels are always lines.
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
