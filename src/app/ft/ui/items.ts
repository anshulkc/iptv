import { ChangeDetectionStrategy, Component, ElementRef, computed, inject, input, linkedSignal, output } from "@angular/core";
import { TMDB_POSTER_SIZE, TMDB_TILE_SIZE, nameInitials, tileImageUrl } from "../../channel-tile/tile-image";
import { ActionMenuService } from "../actions/action-menu.service";
import { ActivationService } from "../activation.service";
import { DetailsService } from "../details/details.service";
import { ItemDetailsComponent } from "../details/item-details.component";
import { CustomPanelComponent } from "../custom/custom-panel.component";
import { GuidePanelComponent } from "../guide/guide-panel.component";
import { LibraryService } from "../data/library.service";
import { CatalogService } from "../data/catalog.service";
import { Item, displayName, kindOf } from "../models";
import { DownloadMarkComponent } from "../downloads/download-bits";
import { NowService } from "../now.service";
import { PaneService } from "../pane/pane.service";
import { describe, slotPlate, titleOf } from "./describe";
import { HlComponent } from "./hl.component";

/**
 * The presentational pieces of the Quiet look that show one thing: the mark
 * at the start of a line, an item's line, and a line that leads somewhere.
 * How they look is here and in tailwind.css; what they show is decided by
 * the feature components.
 */

/**
 * An item's artwork: a film's poster, or a channel's logo on a plate (so
 * transparent logos read). Without an image it still looks intended: a
 * channel shows a two-letter mark, an event its slot ("NBA" over "09"), a
 * film or series its title set small on the plate.
 */
@Component({
  selector: "ft-thumb",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (src(); as url) {
      <img [src]="url" alt="" loading="lazy" decoding="async" (error)="onError()" />
    } @else if (plate(); as plate) {
      <span class="ft-th-slot" aria-hidden="true"><b>{{ plate.family }}</b><i>{{ plate.number }}</i></span>
    } @else if (live()) {
      <span class="ft-th-mark" aria-hidden="true">{{ letters() }}</span>
    } @else {
      <span class="ft-th-title" aria-hidden="true">{{ title() }}</span>
    }
  `,
  host: {
    class: "ft-th",
    "[class.ft-th-sq]": "live() && !tall()",
    "[class.ft-th-logo]": "live()",
    "[class.ft-th-none]": "!src()",
    "[class.ft-th-large]": "large()",
  },
})
export class ThumbComponent {
  readonly item = input.required<Item>();
  /** For the preview pane: drawn large, from a larger image. */
  readonly large = input(false);
  /** For cards: a channel takes the poster's shape too, its logo centred on the plate. */
  readonly tall = input(false);
  protected readonly live = computed(() => kindOf(this.item()) === "live");
  protected readonly title = computed(() => titleOf(this.item()));
  protected readonly letters = computed(() => nameInitials(this.title()).slice(0, 2));
  protected readonly plate = computed(() => {
    const slot = this.item().event?.slot;
    return slot ? slotPlate(slot) : null;
  });
  /** 0: resized URL, 1: the provider's own URL, 2: no image. Starts over for a new image. */
  private readonly stage = linkedSignal({ source: () => this.item().image, computation: () => 0 });
  protected readonly src = computed(() => {
    const original = this.item().image?.trim() || undefined;
    if (!original || this.stage() >= 2) return undefined;
    const resized = tileImageUrl(original, this.large() || this.tall() ? TMDB_POSTER_SIZE : TMDB_TILE_SIZE);
    if (this.stage() === 0) return resized;
    return resized === original ? undefined : original;
  });

  protected onError() {
    this.stage.update((stage) => stage + 1);
  }
}

/**
 * One item as a line: mark, serif title, quiet meta at the right.
 * Enter or a click plays a channel and opens a film or series; right-click,
 * the Menu key or a held Enter opens its action menu.
 */
@Component({
  selector: "ft-line",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ThumbComponent, HlComponent, ItemDetailsComponent, GuidePanelComponent, CustomPanelComponent, DownloadMarkComponent],
  template: `
    <button
      type="button"
      class="ft-ln"
      [class.ft-gone]="change() === 'hidden'"
      [class.ft-ln-muted]="info().muted"
      [class.ft-cur]="previewed()"
      data-f
      data-menu
      [attr.data-k]="key()"
      [attr.data-top]="top() ? '' : null"
      [attr.aria-expanded]="expandable() ? !!panel() : null"
      (click)="activation.activate(item(), key())"
    >
      <ft-thumb [item]="item()" />
      <span class="ft-tx">
        <span class="ft-tt"><ft-hl [text]="info().title" /></span>
        <span class="ft-r2">
          @if (info().status?.text; as status) {
            <span class="ft-st" [attr.data-tone]="info().status!.tone">{{ status }}</span>
          }
          @if (row()) {
            <span class="ft-x">{{ row() }}</span>
          }
          @for (chip of info().chips; track chip) {
            <span class="ft-q">{{ chip }}</span>
          }
        </span>
      </span>
      <span class="ft-rt">
        <span class="ft-kd" [attr.data-kind]="info().marker"><i></i>{{ info().marker }}</span>
        @if (info().note) {
          <span>{{ info().note }}</span>
        }
        <ft-dl-mark [item]="item()" />
      </span>
    </button>
    @if (panel(); as open) {
      @switch (open.panel) {
        @case ("details") {
          <ft-item-details [opened]="open.item" [lineKey]="key()" [history]="history()" />
        }
        @case ("guide") {
          <ft-guide-panel [opened]="open.item" [lineKey]="key()" />
        }
        @default {
          <ft-custom-panel [panel]="$any(open.panel)" [opened]="open.item" [lineKey]="key()" />
        }
      }
    }
  `,
  host: { class: "block", "(contextmenu)": "openMenu($event)", "(focusin)": "preview()", "(mouseenter)": "preview(true)" },
})
export class LineComponent {
  private pane = inject(PaneService);
  /** This line is what the preview pane shows. */
  protected readonly previewed = computed(() => this.pane.enabled() && this.pane.shown()?.key === this.key());

  protected preview(pointer = false) {
    if (pointer) this.pane.hover(this.item(), this.key(), this.history());
    else this.pane.show(this.item(), this.key(), this.history());
  }

  protected activation = inject(ActivationService);
  private menu = inject(ActionMenuService);
  private details = inject(DetailsService);
  private element = inject<ElementRef<HTMLElement>>(ElementRef);

  readonly item = input.required<Item>();
  /** Focus key prefix; with the item's id it must be unique on the page. */
  readonly k = input.required<string>();
  /** Said first in the second row: why it is listed ("Following Warriors"), or where it was left. */
  readonly meta = input("");
  /** The best match of a search: Enter in the search line activates it. */
  readonly top = input(false);
  /** Listed because it was watched: its menu offers removing it from the history. */
  readonly history = input(false);
  private library = inject(LibraryService);
  /** Hidden or shown again since this list was loaded. */
  protected readonly change = computed(() => this.library.changeOf(this.item()));

  protected readonly key = computed(() => this.k() + this.item().id);
  private catalog = inject(CatalogService);
  private clock = inject(NowService);
  /** What the line says. Only an event's line follows the clock. */
  protected readonly info = computed(() => {
    const item = this.item();
    const now = item.event ? this.clock.now() : 0;
    return describe(item, now, this.catalog.categoryNames().get(item.group_id ?? -1));
  });
  /** The second row's text: why it is listed, then its facts. */
  protected readonly row = computed(() => {
    const change = this.change();
    // Why it is here comes before what it is.
    const parts = [change ? (change === "hidden" ? "Hidden" : "Shown again") : "", this.info().reason ?? "", this.meta(), ...this.info().facts].filter(Boolean);
    const text = parts.join(" · ");
    return text && this.info().status?.text ? "· " + text : text;
  });
  /** Films and series expand on Enter; a channel plays, and expands only from its menu. */
  protected readonly expandable = computed(() => kindOf(this.item()) !== "live" || !!this.panel());
  /** What is expanded under this line, if anything. */
  protected readonly panel = computed(() => {
    const open = this.details.open();
    return open && open.key === this.key() ? open : null;
  });

  protected openMenu(event: MouseEvent) {
    event.preventDefault();
    this.menu.open(this.item(), this.element.nativeElement, event, { history: this.history() });
  }
}

/**
 * A line that leads somewhere: "Browse films by category", "All 15 films",
 * "← Films". With `name` it reads like an item (a category's name).
 * Usage: <button ftNav k="brfilms" meta="1,204">Browse films by category</button>
 */
@Component({
  selector: "button[ftNav]",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <span class="ft-tt" [class.ft-tt-name]="name()"><ng-content /></span>
    @if (meta()) {
      <span class="ft-mm">{{ meta() }}</span>
    }
  `,
  host: { type: "button", class: "ft-ln ft-ln-more", "data-f": "", "[attr.data-k]": "k()" },
})
export class NavLineComponent {
  readonly k = input.required<string>();
  readonly meta = input<string | number>("");
  /** Draw the text as a name (serif, ink) rather than as an instruction. */
  readonly name = input(false);
}

/**
 * A film or series as a poster card, for the poster view. Its details are
 * shown by the list, under the card's row.
 */
@Component({
  selector: "ft-poster",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [HlComponent, ThumbComponent, DownloadMarkComponent],
  template: `
    <button
      type="button"
      class="ft-cd"
      [class.ft-gone]="library.changeOf(item()) === 'hidden'"
      [class.ft-cur]="previewed()"
      data-f
      data-menu
      [attr.data-k]="key()"
      [attr.aria-expanded]="open()"
      (click)="activation.activate(item(), key())"
    >
      <ft-thumb [item]="item()" [tall]="true" />
      <span class="ft-ct"><ft-hl [text]="name()" /></span>
      <span class="ft-cs">
        @if (info().status?.text; as status) {
          <span class="ft-st" [attr.data-tone]="info().status!.tone">{{ status }}</span>
        } @else {
          {{ meta() || facts() }}
        }
      </span>
      @if (percent(); as done) {
        <span class="ft-pb"><i [style.width.%]="done"></i></span>
      }
      <ft-dl-mark [item]="item()" />
    </button>
  `,
  host: { class: "block min-w-0", "(contextmenu)": "openMenu($event)", "(focusin)": "preview()", "(mouseenter)": "preview(true)" },
})
export class PosterComponent {
  private pane = inject(PaneService);
  protected readonly previewed = computed(() => this.pane.enabled() && this.pane.shown()?.key === this.key());

  protected preview(pointer = false) {
    if (pointer) this.pane.hover(this.item(), this.key(), this.history());
    else this.pane.show(this.item(), this.key(), this.history());
  }

  protected activation = inject(ActivationService);
  private menu = inject(ActionMenuService);
  private details = inject(DetailsService);
  protected library = inject(LibraryService);
  private element = inject<ElementRef<HTMLElement>>(ElementRef);

  readonly item = input.required<Item>();
  readonly k = input.required<string>();
  /** Text under the title, instead of the item's own facts ("52 min left"). */
  readonly meta = input("");
  /** Listed because it was watched. */
  readonly history = input(false);
  /** How far through it was left, 1 to 100: drawn as a rule under the card. */
  readonly percent = input<number | null>(null);
  private catalog = inject(CatalogService);
  private clock = inject(NowService);

  protected readonly key = computed(() => this.k() + this.item().id);
  protected readonly name = computed(() => titleOf(this.item()));
  protected readonly live = computed(() => kindOf(this.item()) === "live");
  protected readonly info = computed(() => {
    const item = this.item();
    return describe(item, item.event ? this.clock.now() : 0, this.catalog.categoryNames().get(item.group_id ?? -1));
  });
  /** The first telling fact: a film's year, a channel's place. */
  protected readonly facts = computed(() => this.info().facts[0] ?? "");
  protected readonly open = computed(() => this.details.open()?.key === this.key());
  protected openMenu(event: MouseEvent) {
    event.preventDefault();
    this.menu.open(this.item(), this.element.nativeElement, event, { history: this.history() });
  }
}
