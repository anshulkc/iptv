import { ChangeDetectionStrategy, Component, computed, inject } from "@angular/core";
import { toSignal } from "@angular/core/rxjs-interop";
import { ActivatedRoute } from "@angular/router";
import { map } from "rxjs";
import { KIND_LABEL, MediaKind } from "../models";

/** Live, Movies and Series share this page. Placeholder until the lists are built. */
@Component({
  selector: "ft-browse-view",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div data-zone="content" class="flex-1 overflow-auto px-[1.15rem] pt-6 pb-12">
      <div class="mx-auto max-w-[86rem]">
        <div class="ft-hd"><h1>{{ label() }}</h1></div>
        <p class="text-ft-mut">Categories and lists will appear here.</p>
      </div>
    </div>
  `,
  host: { class: "flex min-w-0 flex-1" },
})
export class BrowseViewComponent {
  private route = inject(ActivatedRoute);
  readonly kind = toSignal(this.route.data.pipe(map((data) => data["kind"] as MediaKind)), {
    initialValue: this.route.snapshot.data["kind"] as MediaKind,
  });
  readonly label = computed(() => KIND_LABEL[this.kind()]);
}
