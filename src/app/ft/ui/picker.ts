import { ChangeDetectionStrategy, Component, ElementRef, computed, inject, input, output, signal, viewChild } from "@angular/core";
import { FocusService } from "../focus/focus.service";

export interface PickerOption {
  key: string;
  label: string;
  on?: boolean;
  /** Small print after the label: a count, "live now". */
  note?: string;
}

/** How many matches are drawn; the rest are reached by typing more. */
const SHOWN = 36;

/**
 * "More…": a field to type in and the matching choices as chips. Used where
 * there are too many countries, categories or families to list. It opens in
 * place, under the row it belongs to; it is not a dialog.
 *
 * Usage: <ft-picker placeholder="Find a country" [options]="all()" (pick)="toggle($event)" (done)="close()" />
 */
@Component({
  selector: "ft-picker",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <input
      #field
      class="ft-field"
      data-f
      data-k="pkq"
      type="text"
      autocomplete="off"
      spellcheck="false"
      [placeholder]="placeholder()"
      [attr.aria-label]="placeholder()"
      (input)="onInput(field.value)"
      (keydown)="onKey($event)"
    />
    <div class="ft-nar">
      @for (option of shown(); track option.key) {
        <button type="button" data-f [attr.data-k]="'pk' + option.key" class="ft-fc" [attr.aria-pressed]="!!option.on" (click)="pick.emit(option.key)">
          {{ option.label }}
          @if (option.note) {
            <small>{{ option.note }}</small>
          }
        </button>
      } @empty {
        <span class="ft-help">{{ empty() }}</span>
      }
      @if (hidden() > 0) {
        <span class="ft-help">and {{ hidden().toLocaleString() }} more: keep typing</span>
      }
      <button type="button" data-f data-k="pkdone" class="ft-fc ft-fc-plain" (click)="done.emit()">Done</button>
    </div>
  `,
  host: { class: "ft-pk", "data-picker": "" },
})
export class PickerComponent {
  private focus = inject(FocusService);
  private host = inject<ElementRef<HTMLElement>>(ElementRef);
  readonly placeholder = input("Type to find");
  readonly options = input.required<readonly PickerOption[]>();
  /** Said when nothing matches. */
  readonly empty = input("Nothing matches.");
  /** True when the options already answer the typed text (a search done elsewhere); they are then not filtered here. */
  readonly remote = input(false);
  readonly pick = output<string>();
  readonly done = output<void>();
  /** The typed text, for options that are looked up as the user types. */
  readonly queryChange = output<string>();

  private readonly field = viewChild.required<ElementRef<HTMLInputElement>>("field");
  private readonly query = signal("");
  private readonly matching = computed(() => {
    const words = this.query().toLowerCase().split(/\s+/).filter(Boolean);
    const options = this.options();
    if (this.remote() || !words.length) return options;
    return options.filter((option) => {
      const label = option.label.toLowerCase();
      return words.every((word) => label.includes(word));
    });
  });
  /** Chosen ones first, so they can be seen and removed. */
  protected readonly shown = computed(() => {
    const all = this.matching();
    return [...all.filter((option) => option.on), ...all.filter((option) => !option.on)].slice(0, SHOWN);
  });
  protected readonly hidden = computed(() => Math.max(0, this.matching().length - SHOWN));

  constructor() {
    requestAnimationFrame(() => this.field().nativeElement.focus({ preventScroll: true }));
  }

  protected onInput(value: string) {
    this.query.set(value);
    this.queryChange.emit(value);
  }

  /** Down leaves the field for the choices; Enter takes the first. The page's own keys do not act on a text field. */
  protected onKey(event: KeyboardEvent) {
    if (event.key === "ArrowDown") {
      // To the first choice, wherever it sits under the field.
      event.preventDefault();
      event.stopPropagation();
      const choices = this.focus.focusables(this.host.nativeElement).filter((element) => element !== this.field().nativeElement);
      this.focus.focus(choices[0]);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      event.stopPropagation();
      this.focus.move("up");
    } else if (event.key === "Enter") {
      event.preventDefault();
      const first = this.shown()[0];
      if (first) this.pick.emit(first.key);
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      this.done.emit();
    }
  }
}
