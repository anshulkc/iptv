import { ChangeDetectionStrategy, Component, computed, inject } from "@angular/core";
import { CatalogService } from "../data/catalog.service";
import { ItemDetailsComponent } from "../details/item-details.component";
import { NowService } from "../now.service";
import { kindOf } from "../models";
import { describe, tidyCase, tidyCategory } from "../ui/describe";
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
      <div class="ft-pvh">
        <ft-thumb [item]="shown.item" [large]="true" />
        <div>
          <span class="ft-kd" [attr.data-kind]="info().marker"><i></i>{{ info().marker }}</span>
          <h2>{{ info().title }}</h2>
          <p class="ft-pvm">
            {{ facts().join(" · ") }}
            @for (chip of info().chips; track chip) {
              <span class="ft-q">{{ chip }}</span>
            }
          </p>
        </div>
      </div>
      @if (info().status?.text; as status) {
        <div class="ft-pvs">
          <span class="ft-st" [attr.data-tone]="info().status!.tone">{{ status }}</span>
          @if (slot()) {
            <span>Slot {{ slot() }}</span>
          }
        </div>
      }
      @if (pane.settled(); as settled) {
        @if (settled.key === shown.key) {
          <ft-item-details [opened]="settled.item" [lineKey]="settled.key" [history]="settled.history" [pane]="true" [engaged]="pane.engaged()" />
        }
      }
      <p class="ft-pvhint">→ moves into this pane · ← returns to the list</p>
    } @else {
      <p class="ft-pvhint">Move to a line to preview it here.</p>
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
    // An event's slot and feeds are said below; here, where it belongs.
    if (item.event) return [place || (item.prefix ?? ""), this.info().note].filter(Boolean);
    const all = !place || facts.includes(place) ? facts : [...facts, place];
    return [...all, this.info().note].filter(Boolean);
  });
  protected readonly slot = computed(() => {
    const event = this.pane.shown()!.item.event;
    return event?.title ? tidyCase(event.slot) : "";
  });

  protected readonly info = computed(() => {
    const item = this.pane.shown()!.item;
    const now = item.event ? this.clock.now() : 0;
    return describe(item, now, this.catalog.categoryNames().get(item.group_id ?? -1));
  });
}
