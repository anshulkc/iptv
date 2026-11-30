import { ChangeDetectionStrategy, Component, inject } from "@angular/core";
import { displayName } from "../models";
import { PlayerService } from "../player/player.service";

/** One quiet line above the search line while something plays in the external player. */
@Component({
  selector: "ft-now-playing",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (player.nowPlaying(); as playing) {
      <div class="ft-np" data-zone="np">
        <span>{{ playing.recording ? "Recording in mpv" : "Playing in mpv" }}</span>
        <b>{{ playing.title ?? name(playing.channel) }}</b>
        @if (playing.detail || playing.title) {
          <span>{{ playing.detail ?? name(playing.channel) }}</span>
        }
        <button type="button" data-f data-k="stop" class="ft-act" (click)="player.stop()">Stop</button>
      </div>
    }
  `,
})
export class NowPlayingComponent {
  protected player = inject(PlayerService);
  protected name = displayName;
}
