import { Injectable, inject } from "@angular/core";
import { ErrorService } from "../../error.service";
import { writeText } from "../../ipc";
import { ToastService } from "../../toast/toast.service";
import { ActivationService } from "../activation.service";
import { DownloadsService } from "../data/downloads.service";
import { FavoritesService } from "../data/favorites.service";
import { Item, displayName, kindOf } from "../models";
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

  /** @param key focus key of the item's line, where panels expand */
  actionsFor(item: Item, key: string | null): ItemAction[] {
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
      actions.push({ id: "record", label: "Record", run: () => this.player.record(item) });
    }
    if (kind === "movie" && item.id != null && item.url) {
      const id = String(item.id);
      if (this.downloads.isDownloading(id)) {
        actions.push({ id: "cancel-download", label: "Cancel download", run: () => this.downloads.cancel(id) });
      } else {
        actions.push({ id: "download", label: "Download", run: () => this.downloads.start(id, displayName(item), item) });
      }
    }
    // A series has no address of its own; its episodes do.
    if (kind !== "series" && item.url) {
      actions.push({ id: "copy-url", label: "Copy stream address", run: () => this.copyUrl(item) });
    }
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
