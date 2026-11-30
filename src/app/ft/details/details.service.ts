import { Injectable, signal } from "@angular/core";
import { CustomPanel } from "../custom/custom-panel";
import { Item } from "../models";

/** What an expanded line shows under itself. */
export type Panel =
  /** Play, My list, versions, seasons and episodes. */
  | "details"
  /** A channel's programme guide. */
  | "guide"
  /** Re-streaming, editing and the rest of what custom lists need. */
  | CustomPanel;

export interface OpenPanel {
  item: Item;
  /** Focus key of the line that is expanded. */
  key: string;
  panel: Panel;
}

/** Which line is expanded, if any. One at a time. */
@Injectable({ providedIn: "root" })
export class DetailsService {
  private readonly current = signal<OpenPanel | null>(null);
  readonly open = this.current.asReadonly();

  isOpen(key: string): boolean {
    return this.current()?.key === key;
  }

  /** Expands the line with this key, or closes it if that panel is already open there. */
  toggle(item: Item, key: string, panel: Panel = "details") {
    const now = this.current();
    this.current.set(now?.key === key && now.panel === panel ? null : { item, key, panel });
  }

  show(item: Item, key: string, panel: Panel = "details") {
    this.current.set({ item, key, panel });
  }

  close() {
    this.current.set(null);
  }
}
