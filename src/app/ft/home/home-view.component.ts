import { ChangeDetectionStrategy, Component } from "@angular/core";

/** Home. Placeholder until the rows are built. */
@Component({
  selector: "ft-home-view",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div data-zone="content" class="flex-1 overflow-auto px-[1.15rem] pt-6 pb-12">
      <div class="mx-auto max-w-[86rem]">
        <div class="ft-hd"><h1>Home</h1></div>
        <p class="text-ft-mut">Your rows will appear here. Start typing to search everything.</p>
      </div>
    </div>
  `,
  host: { class: "flex min-w-0 flex-1" },
})
export class HomeViewComponent {}
