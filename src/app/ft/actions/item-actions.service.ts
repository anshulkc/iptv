import { Injectable, inject } from "@angular/core";
import { titleOf } from "../ui/describe";
import { ErrorService } from "../../error.service";
import { writeText } from "../../ipc";
import { ToastService } from "../../toast/toast.service";
import { ActivationService } from "../activation.service";
import { Router } from "@angular/router";
import { DownloadsStore } from "../downloads/downloads.store";
import { FavoritesService } from "../data/favorites.service";
import { LibraryService } from "../data/library.service";
import { LivePrefsService, teamsOf } from "../data/live-prefs.service";
import { familyLabel, tidyCase } from "../ui/describe";
import { DetailsService } from "../details/details.service";
import { MemoryService } from "../../memory.service";
import { MoreActionsService } from "../more/more-actions.service";
import { CustomListsService } from "../custom/custom-lists.service";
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
  private downloads = inject(DownloadsStore);
  private router = inject(Router);
  private library = inject(LibraryService);
  private livePrefs = inject(LivePrefsService);
  private details = inject(DetailsService);
  private memory = inject(MemoryService);
  private more = inject(MoreActionsService);
  private customLists = inject(CustomListsService);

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
        actions.push({ id: "guide", label: "Guide", run: () => this.details.show(item, key, "guide") });
      }
      actions.push({ id: "record", label: "Record", run: () => this.player.record(item) });
      if (key) actions.push({ id: "restream", label: "Re-stream", run: () => this.details.show(item, key, "restream") });
    }
    // Films are saved for offline watching through the download queue. (Episodes have their own link in a series' details.)
    if (kind === "movie" && item.id != null && item.url) {
      const download = this.downloads.of(item);
      if (!download) {
        actions.push({ id: "download", label: "Download", run: () => this.downloads.enqueue(item) });
      } else if (download.state === "failed") {
        actions.push({ id: "retry-download", label: "Retry download", run: () => this.downloads.retry(download) });
      } else if (download.state === "done" || download.state === "missing") {
        actions.push({ id: "show-download", label: "Show in Downloads", run: () => void this.router.navigateByUrl("/downloads") });
      } else {
        actions.push({ id: "cancel-download", label: "Cancel download", run: () => this.downloads.cancel(download) });
      }
    }
    // A series has no address of its own; its episodes do.
    if (kind !== "series" && item.url) {
      actions.push({ id: "copy-url", label: "Copy address", run: () => this.copyUrl(item) });
    }
    // Following, from anywhere an event is shown.
    const event = kind === "live" ? item.event : undefined;
    if (event?.title) {
      for (const side of teamsOf(event.title)) {
        const followed = this.livePrefs.followsTeam(side);
        actions.push(
          followed
            ? { id: "unfollow-" + side, label: `Unfollow ${tidyCase(followed)}`, run: () => this.livePrefs.unfollowTeam(followed) }
            : { id: "follow-" + side, label: `Follow ${tidyCase(side)}`, run: () => this.livePrefs.followTeam(side) },
        );
      }
    }
    // The backend's rule: the slot without its all-digit words ("UFC 310 PRELIMS" is "UFC PRELIMS").
    const family = event?.slot
      .split(/\s+/)
      .filter((word) => word && !/^\d+$/.test(word))
      .join(" ");
    if (family) {
      const followed = this.livePrefs.followsFamily(family);
      actions.push({
        id: "family",
        label: `${followed ? "Unfollow" : "Follow"} ${familyLabel(family)}`,
        run: () => this.livePrefs.setFamily(family, !followed),
      });
    }
    if (context.history) {
      actions.push({ id: "unwatch", label: "Remove from history", warn: true, run: () => this.library.removeFromHistory(item) });
    }
    actions.push(...this.more.actionsFor(item, key, context));
    if (kind !== "series" && this.memory.CustomSourceIds.has(item.source_id!)) {
      if (key) actions.push({ id: "edit-channel", label: "Edit", run: () => this.details.show(item, key, "edit-channel") });
      actions.push({ id: "share-channel", label: "Share", run: () => this.customLists.shareChannel(item) });
      if (key) actions.push({ id: "delete-channel", label: "Delete", warn: true, run: () => this.details.show(item, key, "delete-channel") });
    }
    const hidden = this.library.isHidden(item);
    actions.push({ id: "hide", label: hidden ? "Unhide" : "Hide", run: () => this.library.setHidden(item, !hidden) });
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
