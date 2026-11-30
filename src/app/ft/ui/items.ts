import { ChangeDetectionStrategy, Component, ElementRef, computed, inject, input } from "@angular/core";
import { MemoryService } from "../../memory.service";
import { Channel } from "../../models/channel";
import { ActionMenuService } from "../actions/action-menu.service";
import { ActivationService } from "../activation.service";
import { FavoritesService } from "../data/favorites.service";
import { Item, displayName, kindOf } from "../models";
import { ArtComponent } from "./art.component";
import { HlComponent } from "./hl.component";

/** Second line for an item when nothing better is known: its source, if there are several. */
function sourceLine(memory: MemoryService, channel: Channel): string {
  if (memory.Sources.size < 2 || channel.source_id == null) return "";
  return memory.Sources.get(channel.source_id)?.name ?? "";
}

/** "2019 · 3 versions", "4K · HDR": what is known about a title besides its name. */
export function titleFacts(item: Item): string {
  const versions = (item.variant_count ?? 1) > 1 ? `${item.variant_count} versions` : (item.quality ?? []).join(" ");
  return [item.year, versions].filter(Boolean).join(" · ");
}

/** "US · FHD", "US · 2 versions": the same for a live channel. */
export function channelFacts(item: Item): string {
  const versions = (item.variant_count ?? 1) > 1 ? `${item.variant_count} versions` : (item.quality ?? []).join(" ");
  return [item.prefix, versions].filter(Boolean).join(" · ");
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
      <span class="ft-t">{{ name() }}</span>
      @if (sub() || facts()) {
        <span class="ft-s">{{ sub() || facts() }}</span>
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
    "data-menu": "",
    "(contextmenu)": "openMenu($event)",
  },
})
export class TileComponent {
  protected activation = inject(ActivationService);
  private menu = inject(ActionMenuService);
  private element = inject<ElementRef<HTMLElement>>(ElementRef);

  /** Right-click, the Menu key or a held Enter: the item's action menu. */
  protected openMenu(event: MouseEvent) {
    event.preventDefault();
    this.menu.open(this.channel(), this.element.nativeElement, event);
  }
  readonly channel = input.required<Item>();
  /** Key prefix; keys must be unique on the page. */
  readonly k = input.required<string>();
  readonly sub = input<string>("");
  readonly percent = input<number | null>(null);
  /** Draw the art as a poster (films and series) instead of a square logo. */
  readonly poster = input(false);
  protected readonly name = computed(() => displayName(this.channel()));
  /** Shown when the row gives no line of its own (time left, next episode). */
  protected readonly facts = computed(() =>
    kindOf(this.channel()) === "live" ? channelFacts(this.channel()) : titleFacts(this.channel()),
  );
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
    <span class="ft-t"><ft-hl [text]="name()" /></span>
    @if (sub() || facts() || source()) {
      <span class="ft-s">{{ sub() || facts() || source() }}</span>
    }
  `,
  host: {
    type: "button",
    "data-f": "",
    "[attr.data-k]": "k() + channel().id",
    class: "group flex min-w-0 flex-col gap-[.15rem] text-left hover:brightness-115",
    "(click)": "activation.activate(channel())",
    "data-menu": "",
    "(contextmenu)": "openMenu($event)",
  },
})
export class PosterComponent {
  protected activation = inject(ActivationService);
  private menu = inject(ActionMenuService);
  private element = inject<ElementRef<HTMLElement>>(ElementRef);

  /** Right-click, the Menu key or a held Enter: the item's action menu. */
  protected openMenu(event: MouseEvent) {
    event.preventDefault();
    this.menu.open(this.channel(), this.element.nativeElement, event);
  }
  private memory = inject(MemoryService);
  readonly channel = input.required<Item>();
  readonly k = input.required<string>();
  readonly sub = input<string>("");
  readonly source = computed(() => sourceLine(this.memory, this.channel()));
  protected readonly name = computed(() => displayName(this.channel()));
  protected readonly facts = computed(() => titleFacts(this.channel()));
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
      data-menu
      class="flex min-w-0 flex-1 items-center gap-[.8rem] px-[.55rem] py-2 text-left hover:brightness-115"
      (click)="activation.activate(channel())"
    >
      <ft-art [image]="channel().image" [name]="channel().name" class="size-[2.6rem]" />
      <span class="min-w-0 flex-1">
        <span class="ft-t"><ft-hl [text]="name()" /></span>
        @if (sub() || source()) {
          <span class="ft-s">{{ sub() || source() }}</span>
        }
      </span>
      @if (prefix() || qualities()) {
        <span class="ft-tags">
          @if (prefix()) {
            <span class="ft-tag-box">{{ prefix() }}</span>
          }
          @if (qualities()) {
            <span>{{ qualities() }}</span>
          }
        </span>
      }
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
  host: { class: "flex min-w-0 items-center gap-[.2rem]", "(contextmenu)": "openMenu($event)" },
})
export class ChannelRowComponent {
  protected activation = inject(ActivationService);
  private menu = inject(ActionMenuService);
  private element = inject<ElementRef<HTMLElement>>(ElementRef);

  protected openMenu(event: MouseEvent) {
    event.preventDefault();
    this.menu.open(this.channel(), this.element.nativeElement, event);
  }
  protected favorites = inject(FavoritesService);
  private memory = inject(MemoryService);
  readonly channel = input.required<Item>();
  readonly k = input.required<string>();
  readonly sub = input<string>("");
  readonly source = computed(() => sourceLine(this.memory, this.channel()));
  readonly favorite = computed(() => this.favorites.isFavorite(this.channel()));
  protected readonly name = computed(() => displayName(this.channel()));
  protected readonly prefix = computed(() => (this.channel() as Item).prefix ?? "");
  /** "HD · 4K", or how many versions there are when the list is collapsed. */
  protected readonly qualities = computed(() => {
    const item = this.channel() as Item;
    const quality = (item.quality ?? []).join(" · ");
    const versions = (item.variant_count ?? 1) > 1 ? `${item.variant_count} versions` : "";
    return [quality, versions].filter(Boolean).join(" · ");
  });
}

/**
 * The single best match of a search, drawn larger than the rest.
 * Usage: <button ftTopResult [channel]="c" line="Movie"></button>
 */
@Component({
  selector: "button[ftTopResult]",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ArtComponent, HlComponent],
  template: `
    <ft-art
      [image]="channel().image"
      [name]="channel().name"
      [shape]="live() ? 'logo' : 'poster'"
      [class]="live() ? 'size-[3.6rem] text-[1.1rem]' : 'w-[3.6rem] text-[1.1rem]'"
    />
    <span class="min-w-0 flex-1">
      <span class="ft-t text-[1.15rem]"><ft-hl [text]="name()" /></span>
      <span class="ft-s">{{ [line(), facts()].filter(nonEmpty).join(" · ") }}</span>
    </span>
    <span class="ml-auto flex flex-none items-center gap-2 text-[.85rem] text-ft-mut">
      <kbd class="ft-kbd">Enter</kbd>{{ live() ? "Play" : "Open" }}
    </span>
  `,
  host: {
    type: "button",
    "data-f": "",
    "data-k": "top",
    class:
      "flex w-full max-w-[44rem] items-center gap-4 border border-ft-line bg-ft-raise p-[.8rem] text-left hover:brightness-115",
    "(click)": "activation.activate(channel())",
    "data-menu": "",
    "(contextmenu)": "openMenu($event)",
  },
})
export class TopResultComponent {
  protected activation = inject(ActivationService);
  private menu = inject(ActionMenuService);
  private element = inject<ElementRef<HTMLElement>>(ElementRef);

  /** Right-click, the Menu key or a held Enter: the item's action menu. */
  protected openMenu(event: MouseEvent) {
    event.preventDefault();
    this.menu.open(this.channel(), this.element.nativeElement, event);
  }
  readonly channel = input.required<Item>();
  readonly line = input("");
  protected readonly live = computed(() => kindOf(this.channel()) === "live");
  protected readonly name = computed(() => displayName(this.channel()));
  protected readonly facts = computed(() => titleFacts(this.channel()));
  protected readonly nonEmpty = Boolean;
}
