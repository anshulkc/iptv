import { ChangeDetectionStrategy, Component, ElementRef, inject, input, output, signal } from "@angular/core";
import { LatestGuard } from "../../home/search-pipeline";
import { Channel } from "../../models/channel";
import { ToastService } from "../../toast/toast.service";
import { FocusService } from "../focus/focus.service";
import { NoticeComponent } from "../ui/basics";
import { CategoryFormComponent } from "./category-form.component";
import { messageOf } from "./custom-panel";
import { CustomListsService } from "./custom-lists.service";

/** What is happening to a category of the list, if anything. */
type Doing =
  | { kind: "add" }
  | { kind: "edit"; group: Channel }
  | { kind: "delete"; group: Channel; notEmpty: boolean; moveTo: number | null };

/**
 * The categories of one custom list, in Settings: add, edit, share and
 * delete, each as a short inline step under the category it concerns.
 */
@Component({
  selector: "ft-categories-panel",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [CategoryFormComponent, NoticeComponent],
  template: `
    <div class="ft-acts">
      <button type="button" data-f [attr.data-k]="'cn' + sourceId()" class="ft-act ft-act-pri" [attr.aria-expanded]="doing()?.kind === 'add'" (click)="doing.set({ kind: 'add' })">New category</button>
      <button type="button" data-f [attr.data-k]="'cx' + sourceId()" class="ft-act" (click)="closed.emit()">Done</button>
    </div>
    @if (doing()?.kind === "add") {
      <div class="cat-step">
        <ft-category-form [sourceId]="sourceId()" [k]="'cn' + sourceId() + '-'" (saved)="saved()" (cancelled)="stop('cn' + sourceId())" />
      </div>
    }
    @if (loadFailed()) {
      <ft-notice [message]="'The categories could not be loaded: ' + loadFailed()" [k]="'cr' + sourceId()" (retry)="load()" />
    } @else if (groups() === null) {
      <p class="ft-fix ft-fix-below" role="status">Loading…</p>
    } @else if (groups()!.length === 0) {
      <p class="ft-fix ft-fix-below">No categories yet. Channels can be filed under one when they are added or edited.</p>
    } @else {
      <ul class="cat-list">
        @for (group of groups(); track group.id) {
          <li class="cat-row">
            <div class="cat-head">
              <span class="ft-tt">{{ group.name }}</span>
              <span class="cat-acts">
                <button type="button" data-f [attr.data-k]="'ce' + group.id" class="ft-act" (click)="doing.set({ kind: 'edit', group })">Edit</button>
                <button type="button" data-f [attr.data-k]="'cs' + group.id" class="ft-act" (click)="lists.shareGroup(group)">Share</button>
                <button type="button" data-f [attr.data-k]="'cd' + group.id" class="ft-act ft-act-warn" [attr.aria-disabled]="checking() ? true : null" (click)="askDelete(group)">Delete</button>
              </span>
            </div>
            @let step = doing();
            @if (problem() && problemFor() === group.id && step?.kind !== "delete") {
              <p class="ft-err" role="alert">{{ problem() }}</p>
            }
            @if (step?.kind === "edit" && $any(step).group.id === group.id) {
              <div class="cat-step">
                <ft-category-form [sourceId]="sourceId()" [group]="group" [k]="'ce' + group.id + '-'" (saved)="saved()" (cancelled)="stop('ce' + group.id)" />
              </div>
            }
            @if (step?.kind === "delete" && $any(step).group.id === group.id) {
              <div class="cat-step" role="alert">
                @if ($any(step).notEmpty) {
                  <p class="ft-ask">Delete “{{ group.name }}”? Its channels stay in the list. Where should they go?</p>
                  <div class="ft-opts" role="radiogroup" aria-label="Move the channels to">
                    <button type="button" role="radio" data-f [attr.data-k]="'cm-none' + group.id" class="ft-pick" [attr.aria-checked]="$any(step).moveTo === null" (click)="moveTo(null)"><u></u>No category</button>
                    @for (other of others(group); track other.id) {
                      <button type="button" role="radio" data-f [attr.data-k]="'cm' + other.id" class="ft-pick" [attr.aria-checked]="$any(step).moveTo === other.id" (click)="moveTo(other.id!)"><u></u>{{ other.name }}</button>
                    }
                  </div>
                } @else {
                  <p class="ft-ask">Delete “{{ group.name }}”? It has no channels.</p>
                }
                @if (problem() && problemFor() === group.id) {
                  <p class="ft-err">{{ problem() }}</p>
                }
                <div class="ft-acts">
                  <button type="button" data-f [attr.data-k]="'cy' + group.id" class="ft-act ft-act-warn" [attr.aria-disabled]="busy() ? true : null" (click)="remove()">{{ busy() ? "Deleting…" : "Delete" }}</button>
                  <button type="button" data-f [attr.data-k]="'cc' + group.id" class="ft-act" (click)="stop('cd' + group.id)">Cancel</button>
                </div>
              </div>
            }
          </li>
        }
      </ul>
    }
  `,
  styles: `
    .cat-list {
      margin: 0.5rem 0 0;
      padding: 0;
      list-style: none;
      max-width: 34rem;
    }
    .cat-row {
      border-bottom: 1px solid var(--ft-rule);
      padding: 0.35rem 0;
    }
    .cat-head {
      display: flex;
      flex-wrap: wrap;
      align-items: baseline;
      justify-content: space-between;
      gap: 0.2rem 1rem;
    }
    .cat-acts {
      display: flex;
      gap: 1.1rem;
      font-size: 0.86rem;
    }
    .cat-acts .ft-act {
      font-weight: 400;
    }
    .cat-step {
      margin: 0.4rem 0 0.4rem;
      border-left: 0.14rem solid var(--ft-accent);
      padding: 0.2rem 0 0.2rem 1rem;
    }
  `,
  host: { class: "block" },
})
export class CategoriesPanelComponent {
  protected lists = inject(CustomListsService);
  private toast = inject(ToastService);
  private focus = inject(FocusService);
  private host = inject<ElementRef<HTMLElement>>(ElementRef);
  private guard = new LatestGuard();

  readonly sourceId = input.required<number>();
  readonly closed = output<void>();

  protected readonly groups = signal<Channel[] | null>(null);
  protected readonly loadFailed = signal("");
  protected readonly doing = signal<Doing | null>(null);
  protected readonly busy = signal(false);
  protected readonly checking = signal(false);
  protected readonly problem = signal("");
  protected readonly problemFor = signal<number | null>(null);

  constructor() {
    queueMicrotask(() => this.load());
  }

  protected async load() {
    const token = this.guard.next();
    this.loadFailed.set("");
    try {
      const groups = await this.lists.categories(this.sourceId());
      if (this.guard.isCurrent(token)) this.groups.set(groups);
    } catch (e) {
      if (this.guard.isCurrent(token)) this.loadFailed.set(messageOf(e));
    }
  }

  protected others(group: Channel): Channel[] {
    return (this.groups() ?? []).filter((other) => other.id !== group.id);
  }

  /** A form saved: the list is read again. */
  protected async saved() {
    const step = this.doing();
    this.doing.set(null);
    await this.load();
    const key = step?.kind === "edit" ? "ce" + step.group.id : "cn" + this.sourceId();
    this.focusLater(key);
  }

  protected stop(focusKey: string) {
    this.doing.set(null);
    this.problem.set("");
    this.focusLater(focusKey);
  }

  private focusLater(key: string) {
    requestAnimationFrame(() => this.focus.focus(this.focus.byKey(key, this.host.nativeElement)));
  }

  /** Looks whether the category has channels, then asks what to do about them. */
  protected async askDelete(group: Channel) {
    if (this.checking() || group.id == null) return;
    this.checking.set(true);
    this.problem.set("");
    this.problemFor.set(group.id);
    try {
      const notEmpty = await this.lists.groupNotEmpty(group.id);
      this.doing.set({ kind: "delete", group, notEmpty, moveTo: null });
      this.focusLater("cc" + group.id);
    } catch (e) {
      this.problem.set(messageOf(e));
    }
    this.checking.set(false);
  }

  protected moveTo(id: number | null) {
    const step = this.doing();
    if (step?.kind === "delete") this.doing.set({ ...step, moveTo: id });
  }

  protected async remove() {
    const step = this.doing();
    if (step?.kind !== "delete" || step.group.id == null || this.busy()) return;
    this.busy.set(true);
    this.problem.set("");
    this.problemFor.set(step.group.id);
    try {
      await this.lists.deleteGroup(step.group.id, step.moveTo, step.notEmpty);
      this.toast.success("Category deleted");
      this.doing.set(null);
      await this.load();
      this.focusLater("cn" + this.sourceId());
    } catch (e) {
      this.problem.set("The category was not deleted: " + messageOf(e));
    }
    this.busy.set(false);
  }
}
