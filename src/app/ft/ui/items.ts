import { ChangeDetectionStrategy, Component, computed, inject, input } from "@angular/core";
import { MemoryService } from "../../memory.service";
import { Channel } from "../../models/channel";
import { ActivationService } from "../activation.service";
import { FavoritesService } from "../data/favorites.service";
import { ArtComponent } from "./art.component";
import { HlComponent } from "./hl.component";

/** Second line for an item when nothing better is known: its source, if there are several. */
function sourceLine(memory: MemoryService, channel: Channel): string {
  if (memory.Sources.size < 2 || channel.source_id == null) return "";
  return memory.Sources.get(channel.source_id)?.name ?? "";
}

/**
 * Compact tile: art, name, one line of context and an optional progress bar.
 * Usage: <button ftTile [channel]="c" k="h" sub="52 min left" [percent]="55"></button>
 */
@Component({
  selector: "button[ftTile]",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ArtComponent],
  template: `
    <ft-art
      [image]="channel().image"
      [name]="channel().name"
      [shape]="poster() ? 'poster' : 'logo'"
      [class]="poster() ? 'w-[2.2rem]' : 'size-[2.6rem]'"
    />
    <span class="min-w-0 flex-1">
      <span class="ft-t">{{ channel().name }}</span>
      @if (sub()) {
        <span class="ft-s">{{ sub() }}</span>
      }
    </span>
    @if (percent(); as pct) {
      <span class="absolute bottom-0 left-0 h-[.16rem] bg-ft-acc" [style.width.%]="pct"></span>
    }
  `,
  host: {
    type: "button",
    "data-f": "",
    "[attr.data-k]": "k() + channel().id",
    class:
      "relative flex min-w-0 items-center gap-3 overflow-hidden bg-ft-raise p-[.55rem] text-left hover:brightness-115",
    "(click)": "activation.activate(channel())",
  },
})
export class TileComponent {
  protected activation = inject(ActivationService);
  readonly channel = input.required<Channel>();
  /** Key prefix; keys must be unique on the page. */
  readonly k = input.required<string>();
  readonly sub = input<string>("");
  readonly percent = input<number | null>(null);
  /** Draw the art as a poster (films and series) instead of a square logo. */
  readonly poster = input(false);
}

/**
 * Poster card for a film or a series.
 * Usage: <button ftPoster [channel]="c" k="p"></button>
 */
@Component({
  selector: "button[ftPoster]",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ArtComponent, HlComponent],
  template: `
    <ft-art
      [image]="channel().image"
      [name]="channel().name"
      shape="poster"
      class="mb-[.4rem] w-full !rounded-ft-card text-[1.7rem]"
    />
    <span class="ft-t"><ft-hl [text]="channel().name" /></span>
    @if (sub() || source()) {
      <span class="ft-s">{{ sub() || source() }}</span>
    }
  `,
  host: {
    type: "button",
    "data-f": "",
    "[attr.data-k]": "k() + channel().id",
    class: "group flex min-w-0 flex-col gap-[.15rem] text-left hover:brightness-115",
    "(click)": "activation.activate(channel())",
  },
})
export class PosterComponent {
  protected activation = inject(ActivationService);
  private memory = inject(MemoryService);
  readonly channel = input.required<Channel>();
  readonly k = input.required<string>();
  readonly sub = input<string>("");
  readonly source = computed(() => sourceLine(this.memory, this.channel()));
}

/**
 * A live channel in a list: the row plays it, the star toggles favourite.
 * Usage: <ft-channel-row [channel]="c" k="c" />
 */
@Component({
  selector: "ft-channel-row",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ArtComponent, HlComponent],
  template: `
    <button
      type="button"
      data-f
      [attr.data-k]="k() + channel().id"
      class="flex min-w-0 flex-1 items-center gap-[.8rem] px-[.55rem] py-2 text-left hover:brightness-115"
      (click)="activation.activate(channel())"
    >
      <ft-art [image]="channel().image" [name]="channel().name" class="size-[2.6rem]" />
      <span class="min-w-0 flex-1">
        <span class="ft-t"><ft-hl [text]="channel().name" /></span>
        @if (sub() || source()) {
          <span class="ft-s">{{ sub() || source() }}</span>
        }
      </span>
    </button>
    <button
      type="button"
      data-f
      [attr.data-k]="'s' + k() + channel().id"
      class="grid size-[2.2rem] flex-none place-items-center text-[1.05rem]"
      [class]="favorite() ? 'text-ft-acc' : 'text-ft-dim'"
      [attr.aria-pressed]="favorite()"
      [attr.aria-label]="'Favourite ' + (channel().name ?? '')"
      (click)="favorites.toggle(channel())"
    >
      {{ favorite() ? "★" : "☆" }}
    </button>
  `,
  host: { class: "flex min-w-0 items-center gap-[.2rem]" },
})
export class ChannelRowComponent {
  protected activation = inject(ActivationService);
  protected favorites = inject(FavoritesService);
  private memory = inject(MemoryService);
  readonly channel = input.required<Channel>();
  readonly k = input.required<string>();
  readonly sub = input<string>("");
  readonly source = computed(() => sourceLine(this.memory, this.channel()));
  readonly favorite = computed(() => this.favorites.isFavorite(this.channel()));
}
