import { ChangeDetectionStrategy, Component, computed, inject, input } from "@angular/core";
import { Item } from "../models";
import { DetailsService } from "../details/details.service";
import { ItemDetailsComponent } from "../details/item-details.component";
import { LineComponent, PosterComponent } from "./items";

export { GroupComponent, LinesSkeletonComponent, NoticeComponent } from "./basics";

/**
 * The presentational blocks of the Quiet look that arrange things: a group
 * with its hanging label, a set of items, a notice. Feature components say
 * WHAT to show with these; how it looks lives here, in ui/items.ts and in
 * the tokens and classes of tailwind.css.
 */

/** How a set of items is drawn. */
export type CollectionLayout =
  /** One line per item. */
  | "lines"
  /** A grid of poster cards (films and series). */
  | "posters";

export interface CollectionItem {
  item: Item;
  /** Text for the right-hand side of the line, instead of the item's facts. */
  meta?: string;
  /** Listed because it was watched. */
  history?: boolean;
  /** How far through it was left, 1 to 100. */
  percent?: number | null;
}

/** A short set of items, one line each. Long lists use ft-virtual-collection. */
@Component({
  selector: "ft-collection",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [LineComponent],
  template: `
    @for (entry of list(); track entry.item.id) {
      <ft-line [item]="entry.item" [k]="k()" [meta]="entry.meta ?? ''" [history]="!!entry.history" />
    }
  `,
  host: { class: "block" },
})
export class CollectionComponent {
  readonly items = input.required<readonly (Item | CollectionItem)[]>();
  /** Focus key prefix; keys must be unique on the page. */
  readonly k = input.required<string>();
  protected readonly list = computed<CollectionItem[]>(() =>
    this.items().map((entry) => ("item" in entry ? (entry as CollectionItem) : { item: entry as Item })),
  );
}

/**
 * A short set of items as cards: artwork, title and a line of meta, wrapping
 * onto as many rows as it needs. Where there is no preview pane, a card's
 * details open under the cards.
 */
@Component({
  selector: "ft-cards",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [PosterComponent, ItemDetailsComponent],
  template: `
    @for (entry of list(); track entry.item.id) {
      <ft-poster [item]="entry.item" [k]="k()" [meta]="entry.meta ?? ''" [history]="!!entry.history" [percent]="entry.percent ?? null" />
    }
    @if (open(); as open) {
      <ft-item-details class="ft-ex-row" [opened]="open.item" [lineKey]="open.key" [history]="open.history" />
    }
  `,
  host: { class: "ft-cards" },
})
export class CardsComponent {
  private details = inject(DetailsService);
  readonly items = input.required<readonly (Item | CollectionItem)[]>();
  /** Focus key prefix; keys must be unique on the page. */
  readonly k = input.required<string>();
  protected readonly list = computed<CollectionItem[]>(() =>
    this.items().map((entry) => ("item" in entry ? (entry as CollectionItem) : { item: entry as Item })),
  );
  /** The card of this set whose details are open, if any. */
  protected readonly open = computed(() => {
    const open = this.details.open();
    if (!open || open.panel !== "details") return null;
    const entry = this.list().find((e) => this.k() + e.item.id === open.key);
    return entry ? { item: open.item, key: open.key, history: !!entry.history } : null;
  });
}

