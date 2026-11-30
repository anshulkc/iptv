import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, inject, input, signal, untracked } from "@angular/core";
import { LatestGuard } from "../../home/search-pipeline";
import { CustomChanelExtraData } from "../../models/customChannelExtraData";
import { ToastService } from "../../toast/toast.service";
import { DetailsService } from "../details/details.service";
import { FocusService } from "../focus/focus.service";
import { Item } from "../models";
import { NoticeComponent } from "../ui/basics";
import { titleOf } from "../ui/describe";
import { ChannelFormComponent } from "./channel-form.component";
import { messageOf } from "./custom-panel";
import { CustomListsService } from "./custom-lists.service";

/** Editing a custom channel, expanded under its line. */
@Component({
  selector: "ft-edit-channel-panel",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ChannelFormComponent, NoticeComponent],
  template: `
    <p class="ft-lbl ft-lbl-first">Edit channel</p>
    @if (loading()) {
      <p class="ft-fix" role="status">Loading…</p>
    } @else if (failed()) {
      <ft-notice [message]="'The channel could not be read: ' + failed()" k="ec-retry" (retry)="load()" />
      <div class="ft-acts">
        <button type="button" data-f data-k="x" class="ft-act" (click)="close()">Close</button>
      </div>
    } @else if (sourceId() != null) {
      <ft-channel-form [sourceId]="sourceId()!" [channel]="opened()" [extra]="extra()" k="ec-" (saved)="close()" (cancelled)="close()" />
    }
  `,
  styles: `
    .ft-lbl-first {
      margin-top: 0;
    }
  `,
  host: { class: "ft-ex block", "data-expansion": "" },
})
export class EditChannelPanelComponent {
  private lists = inject(CustomListsService);
  private details = inject(DetailsService);
  private focus = inject(FocusService);
  private guard = new LatestGuard();

  readonly opened = input.required<Item>();
  readonly lineKey = input.required<string>();
  protected readonly sourceId = computed(() => this.opened().source_id ?? null);
  protected readonly extra = signal<CustomChanelExtraData | undefined>(undefined);
  protected readonly loading = signal(true);
  protected readonly failed = signal("");

  constructor() {
    effect(() => {
      this.opened();
      untracked(() => this.load());
    });
  }

  protected async load() {
    const token = this.guard.next();
    this.loading.set(true);
    this.failed.set("");
    try {
      const extra = await this.lists.extraData(this.opened());
      if (this.guard.isCurrent(token)) this.extra.set(extra);
    } catch (e) {
      if (this.guard.isCurrent(token)) this.failed.set(messageOf(e));
    }
    if (this.guard.isCurrent(token)) this.loading.set(false);
  }

  protected close() {
    const key = this.lineKey();
    this.details.close();
    requestAnimationFrame(() => this.focus.focus(this.focus.byKey(key)));
  }
}

/** Asking before a custom channel is deleted, under its line. */
@Component({
  selector: "ft-delete-channel-panel",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <p class="ft-ask" role="alert">Delete “{{ name() }}” from this list?</p>
    @if (failure()) {
      <p class="ft-err" role="alert">It was not deleted: {{ failure() }}</p>
    }
    <div class="ft-acts">
      <button type="button" data-f data-k="dc-yes" class="ft-act ft-act-warn" [attr.aria-disabled]="busy() ? true : null" (click)="remove()">{{ busy() ? "Deleting…" : "Delete" }}</button>
      <button type="button" data-f data-k="dc-no" class="ft-act" (click)="close()">Cancel</button>
    </div>
  `,
  host: { class: "ft-ex block", "data-expansion": "" },
})
export class DeleteChannelPanelComponent {
  private lists = inject(CustomListsService);
  private details = inject(DetailsService);
  private focus = inject(FocusService);
  private toast = inject(ToastService);
  private host = inject<ElementRef<HTMLElement>>(ElementRef);

  readonly opened = input.required<Item>();
  readonly lineKey = input.required<string>();
  protected readonly name = computed(() => titleOf(this.opened()));
  protected readonly busy = signal(false);
  protected readonly failure = signal("");

  constructor() {
    // Cancel is the first choice: a stray Enter deletes nothing.
    requestAnimationFrame(() => this.focus.focus(this.focus.byKey("dc-no", this.host.nativeElement)));
  }

  protected async remove() {
    const id = this.opened().id;
    if (id == null || this.busy()) return;
    this.busy.set(true);
    this.failure.set("");
    try {
      await this.lists.deleteChannel(id);
      this.toast.success("Channel deleted");
      this.close();
    } catch (e) {
      this.failure.set(messageOf(e));
      this.busy.set(false);
    }
  }

  protected close() {
    const key = this.lineKey();
    this.details.close();
    requestAnimationFrame(() => this.focus.focus(this.focus.byKey(key)));
  }
}
