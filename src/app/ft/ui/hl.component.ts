import { ChangeDetectionStrategy, Component, computed, inject, input } from "@angular/core";
import { highlight } from "../search/highlight";
import { SearchService } from "../search/search.service";

/** A name with the parts that match the current search marked. */
@Component({
  selector: "ft-hl",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `@for (part of parts(); track $index) {
    @if (part.mark) {<mark>{{ part.text }}</mark>} @else {{{ part.text }}}
  }`,
})
export class HlComponent {
  private search = inject(SearchService);
  readonly text = input<string | undefined | null>("");
  readonly parts = computed(() => highlight(this.text() ?? "", this.search.tokens()));
}
