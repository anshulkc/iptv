import { Injectable, inject } from "@angular/core";
import { Channel } from "../models/channel";
import { DetailsService } from "./details/details.service";
import { FT_OPTIONS } from "./ft-options";
import { kindOf } from "./models";
import { PlayerService } from "./player/player.service";
import { SearchService } from "./search/search.service";

/** What happens when a channel, film or series is chosen with Enter or a click. */
@Injectable({ providedIn: "root" })
export class ActivationService {
  private player = inject(PlayerService);
  private details = inject(DetailsService);
  private search = inject(SearchService);

  activate(channel: Channel) {
    this.search.remember();
    const kind = kindOf(channel);
    if (kind === "live") {
      this.player.play(channel);
      return;
    }
    if (kind === "movie" && FT_OPTIONS.enterOnTitle === "play") {
      this.player.play(channel);
      return;
    }
    this.details.open(channel);
  }
}
