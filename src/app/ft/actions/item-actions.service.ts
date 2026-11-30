import { Injectable, inject } from "@angular/core";
import { titleOf } from "../ui/describe";
import { ErrorService } from "../../error.service";
import { writeText } from "../../ipc";
import { ToastService } from "../../toast/toast.service";
import { ActivationService } from "../activation.service";
import { DownloadsService } from "../data/downloads.service";
import { FavoritesService } from "../data/favorites.service";
import { LibraryService } from "../data/library.service";
import { DetailsService } from "../details/details.service";
import { MemoryService } from "../../memory.service";
import { ItemContext } from "./action-menu.service";
import { Item, kindOf } from "../models";
import { PlayerService } from "../player/player.service";

export interface ItemAction {
  id: string;
  label: string;
  /** Drawn in the warning colour: it removes or hides something. */
  warn?: boolean;
  run: () => void | Promise<void>;
}

/**
 * What can be done with a channel, film or series besides opening it.
 * This is the home for per-item features: add an entry here and it appears
 * in the action menu everywhere an item is shown.
 */
@Injectable({ providedIn: "root" })
export class ItemActionsService {
  private activation = inject(ActivationService);
  private favorites = inject(FavoritesService);
  private toast = inject(ToastService);
  private error = inject(ErrorService);
  private player = inject(PlayerService);
  private downloads = inject(DownloadsService);
  private library = inject(LibraryService);
  private details = inject(DetailsService);
  private memory = inject(MemoryService);

  /** @param key focus key of the item's line, where panels expand */
  actionsFor(item: Item, key: string | null, context: ItemContext = {}): ItemAction[] {
    const kind = kindOf(item);
    const favorite = this.favorites.isFavorite(item);
    const actions: ItemAction[] = [
      {
        id: "open",
        label: kind === "live" ? "Play" : "Open",
        run: () => this.activation.activate(item, key ?? undefined),
      },
      {
        id: "favorite",
        label:
          kind === "live"
            ? favorite
              ? "Remove from favourites"
              : "Add to favourites"
            : favorite
              ? "Remove from My list"
              : "Add to My list",
        run: () => this.favorites.toggle(item),
      },
    ];
    if (kind === "live") {
      // Only Xtream sources carry a guide.
      if (key && this.memory.XtreamSourceIds.has(item.source_id!)) {
        actions.push({ id: "guide", label: "Programme guide", run: () => this.details.show(item, key, "guide") });
      }
      actions.push({ id: "record", label: "Record", run: () => this.player.record(item) });
    }
    if (kind === "movie" && item.id != null && item.url) {
      const id = String(item.id);
      if (this.downloads.isDownloading(id)) {
        actions.push({ id: "cancel-download", label: "Cancel download", run: () => this.downloads.cancel(id) });
      } else {
        actions.push({ id: "download", label: "Download", run: () => this.downloads.start(id, titleOf(item), item) });
      }
    }
    // A series has no address of its own; its episodes do.
    if (kind !== "series" && item.url) {
      actions.push({ id: "copy-url", label: "Copy stream address", run: () => this.copyUrl(item) });
    }
    if (context.history) {
      actions.push({ id: "unwatch", label: "Remove from history", warn: true, run: () => this.library.removeFromHistory(item) });
    }
    const hidden = this.library.isHidden(item);
    actions.push({ id: "hide", label: hidden ? "Unhide" : "Hide", warn: !hidden, run: () => this.library.setHidden(item, !hidden) });
    return actions;
  }

  private async copyUrl(item: Item) {
    try {
      await writeText(item.url ?? "");
      this.toast.success("Stream address copied");
    } catch (e) {
      this.error.handleError(e, "Could not copy the address");
    }
  }
}
