import { ChangeDetectionStrategy, Component, computed, input } from "@angular/core";
import { Item } from "../models";
import { LineComponent } from "./items";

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
