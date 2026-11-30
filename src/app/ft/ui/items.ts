import { ChangeDetectionStrategy, Component, ElementRef, computed, inject, input, linkedSignal, output } from "@angular/core";
import { TMDB_POSTER_SIZE, TMDB_TILE_SIZE, nameInitials, tileImageUrl } from "../../channel-tile/tile-image";
import { ActionMenuService } from "../actions/action-menu.service";
import { ActivationService } from "../activation.service";
import { DetailsService } from "../details/details.service";
import { ItemDetailsComponent } from "../details/item-details.component";
import { GuidePanelComponent } from "../guide/guide-panel.component";
import { LibraryService } from "../data/library.service";
import { CatalogService } from "../data/catalog.service";
import { Item, displayName, kindOf } from "../models";
import { NowService } from "../now.service";
import { PaneService } from "../pane/pane.service";
import { describe, titleOf } from "./describe";
import { HlComponent } from "./hl.component";

/**
 * The presentational pieces of the Quiet look that show one thing: the mark
 * at the start of a line, an item's line, and a line that leads somewhere.
 * How they look is here and in tailwind.css; what they show is decided by
 * the feature components.
 */

/**
 * The artwork at the start of a line: a channel's logo on a neutral plate
 * (so transparent logos read), or a film's poster. Without an image it
 * shows the name's initials, set in the title face.
 */
@Component({
  selector: "ft-thumb",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (src(); as url) {
      <img [src]="url" alt="" loading="lazy" decoding="async" (error)="onError()" />
    } @else {
      <span aria-hidden="true">{{ letters() }}</span>
    }
  `,
  host: { class: "ft-th", "[class.ft-th-ident]": "live()", "[class.ft-th-none]": "!src()", "[class.ft-th-large]": "large()" },
})
export class ThumbComponent {
  readonly item = input.required<Item>();
  /** For the preview pane: drawn large, from a larger image. */
  readonly large = input(false);
  protected readonly live = computed(() => kindOf(this.item()) === "live");
  /** Two letters for a channel's plate, one for a poster. */
  protected readonly letters = computed(() => nameInitials(titleOf(this.item())).slice(0, this.live() ? 2 : 1));
  /** 0: resized URL, 1: the provider's own URL, 2: no image. Starts over for a new image. */
  private readonly stage = linkedSignal({ source: () => this.item().image, computation: () => 0 });
  protected readonly src = computed(() => {
    const original = this.item().image?.trim() || undefined;
    if (!original || this.stage() >= 2) return undefined;
    const resized = tileImageUrl(original, this.large() ? TMDB_POSTER_SIZE : TMDB_TILE_SIZE);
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
  imports: [ThumbComponent, HlComponent, ItemDetailsComponent, GuidePanelComponent],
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
      <span class="ft-lb">
        <span class="ft-l1">
          <span class="ft-tt"><ft-hl [text]="info().title" /></span>
          @if (change() || meta()) {
            <span class="ft-mm">{{ change() ? (change() === "hidden" ? "Hidden" : "Shown again") : meta() }}</span>
          }
        </span>
        <span class="ft-l2">
          <span class="ft-kd" [attr.data-kind]="info().marker">{{ info().marker }}</span>
          @if (info().status?.text; as status) {
            <span class="ft-st" [attr.data-state]="info().status!.state">{{ status }}</span>
          }
          @for (fact of info().facts; track $index) {
            <span class="ft-fa">{{ fact }}</span>
          }
          @for (chip of info().chips; track chip) {
            <span class="ft-q">{{ chip }}</span>
          }
        </span>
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
  /** Text for the right-hand side, instead of the item's own facts. */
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
  imports: [HlComponent],
  template: `
    <button
      type="button"
      class="ft-poster"
      [class.ft-gone]="library.changeOf(item()) === 'hidden'"
      [class.ft-cur]="previewed()"
      data-f
      data-menu
      [attr.data-k]="key()"
      [attr.aria-expanded]="open()"
      (click)="activation.activate(item(), key())"
    >
      <span class="ft-poster-art" [class.ft-poster-logo]="live()">
        @if (src(); as url) {
          <img [src]="url" alt="" loading="lazy" decoding="async" (error)="onError()" />
        } @else {
          <span aria-hidden="true">{{ name() }}</span>
        }
      </span>
      <span class="ft-poster-title"><ft-hl [text]="name()" /></span>
      <span class="ft-poster-meta">
        @if (marked()) {
          <span class="ft-kd">{{ info().marker }}</span>
        }
        @if (info().status?.text; as status) {
          <span class="ft-st" [attr.data-state]="info().status!.state">{{ status }}</span>
        } @else {
          {{ meta() || facts() }}
        }
      </span>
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
  /** Say what kind of thing it is, for rows that mix kinds. */
  readonly marked = input(false);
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
  /** 0: resized URL, 1: the provider's own URL, 2: no image. Starts over for a new image. */
  private readonly stage = linkedSignal({ source: () => this.item().image, computation: () => 0 });
  protected readonly src = computed(() => {
    const original = this.item().image?.trim() || undefined;
    if (!original || this.stage() >= 2) return undefined;
    const resized = tileImageUrl(original, TMDB_POSTER_SIZE);
    if (this.stage() === 0) return resized;
    return resized === original ? undefined : original;
  });

  protected onError() {
    this.stage.update((stage) => stage + 1);
  }

  protected openMenu(event: MouseEvent) {
    event.preventDefault();
    this.menu.open(this.item(), this.element.nativeElement, event, { history: this.history() });
  }
}

/**
 * The small "Lines / Posters" choice above a list of films or series.
 * Usage: <ft-layout-switch [layout]="layout()" (layoutChange)="set($event)" />
 */
@Component({
  selector: "ft-layout-switch",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @for (option of options; track option.id) {
      <button
        type="button"
        data-f
        [attr.data-k]="'view' + option.id"
        class="ft-pick"
        [attr.aria-pressed]="layout() === option.id"
        (click)="layoutChange.emit(option.id)"
      >
        {{ option.label }}
      </button>
    }
  `,
  host: { class: "ft-switch", role: "group", "aria-label": "How the list is drawn" },
})
export class LayoutSwitchComponent {
  readonly layout = input.required<"lines" | "posters">();
  readonly layoutChange = output<"lines" | "posters">();
  protected readonly options = [
    { id: "lines" as const, label: "Lines" },
    { id: "posters" as const, label: "Posters" },
  ];
}

