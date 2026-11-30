import { ChangeDetectionStrategy, Component, computed, input, output } from "@angular/core";
import { Item } from "../models";
import { LineComponent } from "./items";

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
}

/** A group of lines with its label hanging in the left margin. */
@Component({
  selector: "ft-group",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (label()) {
      <div class="ft-gl">{{ label() }}</div>
    }
    <ng-content />
  `,
  host: { class: "ft-grp" },
})
export class GroupComponent {
  readonly label = input("");
}

/** A short set of items, one line each. Long lists use ft-virtual-collection. */
@Component({
  selector: "ft-collection",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [LineComponent],
  template: `
    @for (entry of list(); track entry.item.id) {
      <ft-line [item]="entry.item" [k]="k()" [meta]="entry.meta ?? ''" />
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

/** Placeholder lines while a list loads. */
@Component({
  selector: "ft-lines-skeleton",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @for (_ of slots(); track $index) {
      <div class="ft-ln ft-ln-skeleton"><span class="ft-th ft-th-ident"></span><span class="ft-skeleton-text"></span></div>
    }
  `,
  host: { class: "block", "aria-hidden": "true" },
})
export class LinesSkeletonComponent {
  readonly count = input(3);
  protected readonly slots = computed(() => Array.from({ length: this.count() }));
}

/** Something failed: a quiet sentence, a way to try again and optionally the details. */
@Component({
  selector: "ft-notice",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <span>{{ message() }}</span>
    @if (retryLabel()) {
      <button type="button" data-f [attr.data-k]="k()" class="ft-act" (click)="retry.emit()">{{ retryLabel() }}</button>
    }
    @if (detailsLabel()) {
      <button type="button" data-f [attr.data-k]="k() + 'details'" class="ft-act" (click)="details.emit()">{{ detailsLabel() }}</button>
    }
  `,
  host: { class: "ft-notice", role: "alert" },
})
export class NoticeComponent {
  readonly message = input.required<string>();
  readonly retryLabel = input("Try again");
  readonly detailsLabel = input("");
  readonly k = input("retry");
  readonly retry = output<void>();
  readonly details = output<void>();
}
