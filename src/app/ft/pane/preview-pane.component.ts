import { ChangeDetectionStrategy, Component, computed, inject } from "@angular/core";
import { CatalogService } from "../data/catalog.service";
import { ItemDetailsComponent } from "../details/item-details.component";
import { NowService } from "../now.service";
import { kindOf } from "../models";
import { describe, tidyCategory } from "../ui/describe";
import { ThumbComponent } from "../ui/items";
import { PaneService } from "./pane.service";

/**
 * The pane beside the list on wide windows. It follows the focused or
 * hovered line and shows what a line has no room for: large artwork, the
 * whole name, every fact, the versions or feeds, and the actions as
 * labelled buttons.
 */
@Component({
  selector: "ft-preview-pane",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ThumbComponent, ItemDetailsComponent],
  template: `
    @if (pane.shown(); as shown) {
      <div class="ft-pv-head">
        <ft-thumb [item]="shown.item" [large]="true" />
        <div class="ft-pv-text">
          <div class="ft-kd">{{ info().marker }}</div>
          <h2 class="ft-pv-title">{{ info().title }}</h2>
          @if (info().status?.text; as status) {
            <p class="ft-st" [attr.data-state]="info().status!.state">{{ status }}</p>
          }
        </div>
      </div>
      @if (facts().length || info().chips.length) {
        <p class="ft-pv-facts">
          @for (fact of facts(); track $index) {
            <span class="ft-fa">{{ fact }}</span>
          }
          @for (chip of info().chips; track chip) {
            <span class="ft-q">{{ chip }}</span>
          }
        </p>
      }
      @if (pane.settled(); as settled) {
        @if (settled.key === shown.key) {
          <ft-item-details [opened]="settled.item" [lineKey]="settled.key" [history]="settled.history" [pane]="true" [engaged]="pane.engaged()" />
        }
      }
    } @else {
      <p class="ft-fix">Move to an item to see it here: its versions, its times and what you can do with it.</p>
    }
  `,
  host: { class: "ft-pane", "data-zone": "pane", "(focusin)": "pane.engaged.set(true)" },
})
export class PreviewPaneComponent {
  protected pane = inject(PaneService);
  private catalog = inject(CatalogService);
  private clock = inject(NowService);

  /** The line's facts, and the category when the line had no room for it. */
  protected readonly facts = computed(() => {
    const facts = this.info().facts;
    const item = this.pane.shown()!.item;
    const place = tidyCategory(this.catalog.categoryNames().get(item.group_id ?? -1), kindOf(item) !== "live");
    if (!place || facts.includes(place)) return facts;
    // "US" alone says nothing beside "US · NBA".
    return [...facts.filter((fact) => !(fact === item.prefix && place.startsWith(fact))), place];
  });

  protected readonly info = computed(() => {
    const item = this.pane.shown()!.item;
    const now = item.event ? this.clock.now() : 0;
    return describe(item, now, this.catalog.categoryNames().get(item.group_id ?? -1));
  });
}
