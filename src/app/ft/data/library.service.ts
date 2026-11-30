import { Injectable, inject, signal } from "@angular/core";
import { ErrorService } from "../../error.service";
import { invoke } from "../../ipc";
import { Channel } from "../../models/channel";
import { CatalogService } from "./catalog.service";

/**
 * What the user has put out of sight: hidden items, and entries removed
 * from the watch history.
 *
 * Hiding shows at once and is confirmed by the backend afterwards. A line
 * whose state was changed stays where it is, marked, until its list is
 * loaded again; that keeps long lists from jumping and makes undo one step.
 */
@Injectable({ providedIn: "root" })
export class LibraryService {
  private catalog = inject(CatalogService);
  private error = inject(ErrorService);
  /** Changes made in this session, by id, over what the lists returned. */
  private readonly hiddenChanges = signal<ReadonlyMap<number, boolean>>(new Map());
  /** Bumped when the watch history changes, so lists built from it reload. */
  readonly historyRevision = signal(0);

  isHidden(item: Channel): boolean {
    return this.hiddenChanges().get(item.id!) ?? !!item.hidden;
  }

  /** "hidden" or "shown" when that was changed since the item's list was loaded. */
  changeOf(item: Channel): "hidden" | "shown" | null {
    const now = this.hiddenChanges().get(item.id!);
    if (now == null || now === !!item.hidden) return null;
    return now ? "hidden" : "shown";
  }

  async setHidden(item: Channel, hidden: boolean): Promise<void> {
    const id = item.id;
    if (id == null) return;
    const before = this.isHidden(item);
    this.mark(id, hidden);
    try {
      await invoke("hide_channel", { id, hidden });
      // Counts and categories no longer match what was cached.
      this.catalog.invalidate();
    } catch (e) {
      this.mark(id, before);
      this.error.handleError(e, `Could not ${hidden ? "hide" : "unhide"} "${item.name}"`);
    }
  }

  async removeFromHistory(item: Channel): Promise<void> {
    try {
      await invoke("remove_from_history", { id: item.id });
      this.historyRevision.update((revision) => revision + 1);
    } catch (e) {
      this.error.handleError(e, `Could not remove "${item.name}" from the history`);
    }
  }

  private mark(id: number, hidden: boolean) {
    const next = new Map(this.hiddenChanges());
    next.set(id, hidden);
    this.hiddenChanges.set(next);
  }
}
