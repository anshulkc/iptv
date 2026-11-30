import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, inject, input, output, signal, untracked } from "@angular/core";
import { LatestGuard } from "../../home/search-pipeline";
import { Channel } from "../../models/channel";
import { ToastService } from "../../toast/toast.service";
import { FocusService } from "../focus/focus.service";
import { messageOf } from "./custom-panel";
import { CustomListsService } from "./custom-lists.service";
import { GROUP_EXISTS, groupPayload, needsGroupCheck, requiredError } from "./validation";

/** The form for one custom category, added to a list or edited. */
@Component({
  selector: "ft-category-form",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <form class="ft-form" novalidate (submit)="$event.preventDefault(); submit()" (keydown.escape)="$event.stopPropagation(); cancelled.emit()">
      <div>
        <label class="ft-lbl" [for]="k() + 'name'">Name</label>
        <input
          class="ft-field"
          data-f
          [attr.data-k]="k() + 'name'"
          [id]="k() + 'name'"
          autocomplete="off"
          placeholder="My cool category"
          [value]="name()"
          [attr.aria-invalid]="error() ? 'true' : null"
          [attr.aria-describedby]="error() ? k() + 'name-err' : null"
          (input)="name.set($any($event.target).value); failure.set('')"
          (blur)="touched.set(true)"
        />
        @if (error(); as message) {
          <p class="ft-err" role="alert" [id]="k() + 'name-err'">{{ message }}</p>
        }
      </div>
      <div>
        <label class="ft-lbl" [for]="k() + 'image'">Picture (link, optional)</label>
        <input
          class="ft-field"
          data-f
          [attr.data-k]="k() + 'image'"
          [id]="k() + 'image'"
          autocomplete="off"
          autocapitalize="none"
          spellcheck="false"
          placeholder="http://mycoolsite.com/image.png"
          [value]="image()"
          (input)="image.set($any($event.target).value)"
        />
      </div>
      @if (failure()) {
        <p class="ft-err" role="alert">The category was not saved: {{ failure() }}</p>
      }
      <div class="ft-acts ft-acts-end">
        <button type="submit" data-f [attr.data-k]="k() + 'save'" class="ft-act ft-act-pri" [attr.aria-disabled]="busy() ? true : null">{{ busy() ? "Saving…" : "Save" }}</button>
        <button type="button" data-f [attr.data-k]="k() + 'cancel'" class="ft-act" (click)="cancelled.emit()">Cancel</button>
      </div>
    </form>
  `,
  host: { class: "block" },
})
export class CategoryFormComponent {
  private lists = inject(CustomListsService);
  private toast = inject(ToastService);
  private focus = inject(FocusService);
  private host = inject<ElementRef<HTMLElement>>(ElementRef);
  private guard = new LatestGuard();

  readonly sourceId = input.required<number>();
  /** The category being edited; none when adding. */
  readonly group = input<Channel>();
  readonly k = input("cg-");
  readonly saved = output<void>();
  readonly cancelled = output<void>();

  protected readonly name = signal("");
  protected readonly image = signal("");
  protected readonly touched = signal(false);
  protected readonly exists = signal(false);
  protected readonly busy = signal(false);
  protected readonly failure = signal("");
  protected readonly error = computed(() => {
    if (this.exists()) return GROUP_EXISTS;
    return this.touched() ? requiredError(this.name()) : null;
  });

  constructor() {
    effect(() => {
      const group = this.group();
      untracked(() => {
        this.name.set(group?.name ?? "");
        this.image.set(group?.image ?? "");
      });
    });
    effect((onCleanup) => {
      const name = this.name();
      const original = this.group()?.name;
      untracked(() => this.exists.set(false));
      if (!needsGroupCheck(name, original)) return;
      const timer = setTimeout(async () => {
        const token = this.guard.next();
        try {
          const exists = await this.lists.groupExists(name.trim(), this.sourceId());
          if (this.guard.isCurrent(token)) this.exists.set(exists);
        } catch (e) {
          console.error(e);
        }
      }, 300);
      onCleanup(() => clearTimeout(timer));
    });
    requestAnimationFrame(() => this.focus.focus(this.host.nativeElement.querySelector<HTMLElement>("input")));
  }

  protected async submit() {
    if (this.busy()) return;
    this.touched.set(true);
    if (requiredError(this.name()) || this.exists()) {
      requestAnimationFrame(() => this.focus.focus(this.host.nativeElement.querySelector<HTMLElement>("input")));
      return;
    }
    this.busy.set(true);
    this.failure.set("");
    const original = this.group();
    try {
      const payload = groupPayload(this.name(), this.image(), this.sourceId(), original?.id);
      if (original) await this.lists.editGroup(payload);
      else await this.lists.addGroup(payload);
      this.toast.success(original ? "Category updated" : "Category added");
      this.saved.emit();
    } catch (e) {
      this.failure.set(messageOf(e));
    }
    this.busy.set(false);
  }
}
