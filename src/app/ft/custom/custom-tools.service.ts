import { Injectable, signal } from "@angular/core";

export type ToolMode = "add-channel" | "categories" | "import";

/** Which tool of a custom list's card in Settings is open. One at a time. */
@Injectable({ providedIn: "root" })
export class CustomToolsService {
  readonly active = signal<{ sourceId: number; mode: ToolMode } | null>(null);

  isOpen(sourceId: number, mode: ToolMode): boolean {
    const open = this.active();
    return open?.sourceId === sourceId && open.mode === mode;
  }

  toggle(sourceId: number, mode: ToolMode) {
    this.active.set(this.isOpen(sourceId, mode) ? null : { sourceId, mode });
  }

  close() {
    this.active.set(null);
  }

  /** Escape in Settings: closes the open tool. False when none was open. */
  dismiss(): boolean {
    if (!this.active()) return false;
    this.active.set(null);
    return true;
  }
}
