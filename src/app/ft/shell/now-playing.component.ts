import { ChangeDetectionStrategy, Component, inject } from "@angular/core";
import { displayName, kindOf } from "../models";
import { PlayerService } from "../player/player.service";
import { ArtComponent } from "../ui/art.component";

/** Bar at the bottom of the shell while something is playing in the external player. */
@Component({
  selector: "ft-now-playing",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ArtComponent],
  template: `
    @if (player.nowPlaying(); as playing) {
      <footer
        data-zone="np"
        class="relative z-[11] flex items-center gap-[.8rem] border-t border-ft-line bg-ft-panel px-[1.15rem] py-[.55rem]"
      >
        <span class="size-2 flex-none rounded-full bg-ft-live" aria-hidden="true"></span>
        <ft-art
          [image]="playing.channel.image"
          [name]="playing.channel.name"
          [shape]="kind(playing.channel) === 'live' ? 'logo' : 'poster'"
          [class]="kind(playing.channel) === 'live' ? 'size-[2.2rem]' : 'w-[1.8rem]'"
        />
        <span class="min-w-0 flex-1">
          <span class="ft-t">{{ playing.title ?? name(playing.channel) }}{{ playing.detail ? " · " + playing.detail : "" }}</span>
          <span class="ft-s !text-[.8rem]">Playing in mpv{{ playing.title ? " · " + playing.channel.name : "" }}</span>
        </span>
        <button type="button" data-f data-k="stop" class="ft-btn px-[.9rem] py-[.4rem] text-[.9rem]" (click)="player.stop()">
          Stop
        </button>
      </footer>
    }
  `,
})
export class NowPlayingComponent {
  protected player = inject(PlayerService);
  protected kind = kindOf;
  protected name = displayName;
}
