import { ChangeDetectionStrategy, Component, ElementRef, inject, input, output, signal } from "@angular/core";
import { FocusService } from "../focus/focus.service";
import { messageOf } from "./custom-panel";
import { CustomListsService } from "./custom-lists.service";

/**
 * Importing a channel or a category file into a custom list: an optional
 * new name, then the file to read. Says what happened where it happens.
 */
@Component({
  selector: "ft-import-panel",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <p class="ft-fix">
      Add a channel or a category that someone shared with you, from a Fred TV export file (.otv or .otvg).
    </p>
    <form class="ft-form" novalidate (submit)="$event.preventDefault(); run()" (keydown.escape)="$event.stopPropagation(); closed.emit()">
      <div>
        <label class="ft-lbl" [for]="'in' + sourceId()">Name (optional)</label>
        <input
          class="ft-field"
          data-f
          [attr.data-k]="'in' + sourceId()"
          [id]="'in' + sourceId()"
          autocomplete="off"
          placeholder="Keep the name in the file"
          [value]="name()"
          (input)="name.set($any($event.target).value)"
        />
        <p class="ft-help">Give it a new name to avoid a duplicate, for example.</p>
      </div>
      @if (failure()) {
        <p class="ft-err" role="alert">Nothing was imported: {{ failure() }}</p>
      }
      @if (done()) {
        <p class="ft-ok" role="status">Imported from {{ done() }}.</p>
      }
      <div class="ft-acts ft-acts-end">
        <button type="submit" data-f [attr.data-k]="'ir' + sourceId()" class="ft-act ft-act-pri" [attr.aria-disabled]="busy() ? true : null">
          {{ busy() ? "Importing…" : failure() ? "Choose a file to try again…" : "Choose a file…" }}
        </button>
        <button type="button" data-f [attr.data-k]="'ix' + sourceId()" class="ft-act" (click)="closed.emit()">{{ done() ? "Done" : "Cancel" }}</button>
      </div>
    </form>
  `,
  styles: `
    .ft-ok {
      margin-top: 0.3rem;
      color: var(--ft-accent);
      font-size: 0.86rem;
    }
  `,
  host: { class: "block" },
})
export class ImportPanelComponent {
  private lists = inject(CustomListsService);
  private focus = inject(FocusService);
  private host = inject<ElementRef<HTMLElement>>(ElementRef);

  readonly sourceId = input.required<number>();
  readonly closed = output<void>();

  protected readonly name = signal("");
  protected readonly busy = signal(false);
  protected readonly failure = signal("");
  /** File name of the last successful import. */
  protected readonly done = signal("");

  constructor() {
    requestAnimationFrame(() => this.focus.focus(this.host.nativeElement.querySelector<HTMLElement>("input")));
  }

  protected async run() {
    if (this.busy()) return;
    this.busy.set(true);
    this.failure.set("");
    this.done.set("");
    try {
      const path = await this.lists.chooseImportFile();
      // A cancelled file dialog is not a failure: nothing happens.
      if (path) {
        await this.lists.importFile(this.sourceId(), path, this.name());
        this.done.set(path.split(/[\\/]/).pop() ?? path);
        this.name.set("");
      }
    } catch (e) {
      this.failure.set(messageOf(e));
    }
    this.busy.set(false);
  }
}
