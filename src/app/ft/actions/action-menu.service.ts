import { Injectable, signal } from "@angular/core";
import { Item } from "../models";

/** Where the item is shown, when that adds actions. */
export interface ItemContext {
  /** It is listed because it was watched: it can be removed from the history. */
  history?: boolean;
}

export interface OpenMenu {
  item: Item;
  context: ItemContext;
  /** Viewport position the menu opens at. */
  x: number;
  y: number;
  /** `data-k` of the control to return focus to. */
  openerKey: string | null;
  /** Focus key of the item's line, where panels expand; the opener itself when the menu was opened on the line. */
  lineKey: string | null;
}

/** Which item's action menu is open, if any. */
@Injectable({ providedIn: "root" })
export class ActionMenuService {
  private readonly current = signal<OpenMenu | null>(null);
  readonly state = this.current.asReadonly();

  /**
   * Opens the menu for an item. With a pointer event it opens at the pointer,
   * otherwise (keyboard, remote) just inside the element.
   */
  open(item: Item, element: HTMLElement, event?: MouseEvent, context: ItemContext = {}, lineKey?: string) {
    const rect = element.getBoundingClientRect();
    const pointer = !!event && (event.clientX !== 0 || event.clientY !== 0) && event.isTrusted;
    const focusable = element.matches("[data-f]") ? element : element.querySelector<HTMLElement>("[data-f]");
    this.current.set({
      item,
      context,
      x: pointer ? event!.clientX : rect.left + Math.min(32, rect.width / 2),
      y: pointer ? event!.clientY : rect.top + Math.min(rect.height - 8, 48),
      openerKey: focusable?.dataset["k"] ?? null,
      lineKey: lineKey ?? focusable?.dataset["k"] ?? null,
    });
  }

  close() {
    this.current.set(null);
  }
}
