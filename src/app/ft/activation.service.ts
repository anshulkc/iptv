import { Injectable, inject } from "@angular/core";
import { DetailsService } from "./details/details.service";
import { FT_OPTIONS } from "./ft-options";
import { Item, kindOf } from "./models";
import { PaneService } from "./pane/pane.service";
import { PlayerService } from "./player/player.service";

/** What happens when a channel, film or series is chosen with Enter or a click. */
@Injectable({ providedIn: "root" })
export class ActivationService {
  private player = inject(PlayerService);
  private details = inject(DetailsService);
  private pane = inject(PaneService);

  /** @param key focus key of the line that was chosen, where its details expand */
  activate(item: Item, key?: string) {
    const kind = kindOf(item);
    if (kind === "live" || (kind === "movie" && FT_OPTIONS.enterOnTitle === "play")) {
      this.player.play(item);
      return;
    }
    if (!key) return;
    // Beside the list when there is room, else under the line.
    if (this.pane.enabled()) this.pane.engage(item, key);
    else this.details.toggle(item, key);
  }
}
