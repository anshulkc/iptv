import { ChangeDetectionStrategy, Component, ElementRef, OnDestroy, computed, effect, inject, input, output, signal, untracked } from "@angular/core";
import { ErrorService } from "../../error.service";
import { Channel } from "../../models/channel";
import { ChannelHeaders } from "../../models/channelHeaders";
import { Group } from "../../models/group";
import { MediaType } from "../../models/mediaType";
import { FocusService } from "../focus/focus.service";
import {
  CategoryDraft,
  ChannelDraft,
  categoryDraftOf,
  categoryNameError,
  channelDraftOf,
  channelErrors,
  customChannelOf,
  emptyChannelDraft,
  groupOf,
  identityChanged,
} from "./custom";
import { MoreDataService } from "./more-data.service";

/** How long typing rests before the backend is asked whether a name is taken. */
const CHECK_AFTER_MS = 300;

let nextFormId = 0;

/**
 * Adding or editing a channel of a custom list: labelled fields one under
 * the other, problems said under the field they are about.
 */
@Component({
  selector: "ft-channel-form",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <form class="ft-form" novalidate (submit)="$event.preventDefault(); save()">
      <div>
        <label class="ft-lbl" [for]="id + 'name'">Name</label>
        <input
          class="ft-field"
          data-f
          data-k="ccname"
          [id]="id + 'name'"
          autocomplete="off"
          spellcheck="false"
          [value]="draft().name"
          [attr.aria-invalid]="shown().name ? true : null"
          [attr.aria-describedby]="shown().name ? id + 'name-error' : null"
          (input)="patch({ name: $any($event.target).value })"
          (blur)="touch('name')"
        />
        @if (shown().name; as message) {
          <p [id]="id + 'name-error'" class="ft-err">{{ message }}</p>
        }
      </div>
      <div>
        <label class="ft-lbl" [for]="id + 'url'">Stream address</label>
        <input
          class="ft-field"
          data-f
          data-k="ccurl"
          [id]="id + 'url'"
          autocomplete="off"
          autocapitalize="none"
          spellcheck="false"
          placeholder="http://…"
          [value]="draft().url"
          [attr.aria-invalid]="shown().url ? true : null"
          [attr.aria-describedby]="shown().url ? id + 'url-error' : null"
          (input)="patch({ url: $any($event.target).value })"
          (blur)="touch('url')"
        />
        @if (shown().url; as message) {
          <p [id]="id + 'url-error'" class="ft-err">{{ message }}</p>
        }
      </div>
      @if (duplicate()) {
        <p class="ft-err" role="alert">This list already has a channel with this name and address.</p>
      }
      <div>
        <span class="ft-lbl" [id]="id + 'kind'">Kind</span>
        <div class="ft-opts" role="radiogroup" [attr.aria-labelledby]="id + 'kind'">
          <button type="button" role="radio" data-f data-k="cckind0" class="ft-pick" [attr.aria-checked]="draft().mediaType === live" (click)="patch({ mediaType: live })">Channel</button>
          <button type="button" role="radio" data-f data-k="cckind1" class="ft-pick" [attr.aria-checked]="draft().mediaType === film" (click)="patch({ mediaType: film })">Film</button>
        </div>
      </div>
      <div>
        <span class="ft-lbl" [id]="id + 'cat'">Category</span>
        <div class="ft-opts" role="radiogroup" [attr.aria-labelledby]="id + 'cat'">
          <button type="button" role="radio" data-f data-k="cccat" class="ft-pick" [attr.aria-checked]="draft().groupId === null" (click)="patch({ groupId: null })">None</button>
          @for (category of categories(); track category.id) {
            <button type="button" role="radio" data-f [attr.data-k]="'cccat' + category.id" class="ft-pick" [attr.aria-checked]="draft().groupId === category.id" (click)="patch({ groupId: category.id! })">
              {{ category.name }}
            </button>
          }
        </div>
        @if (categories().length === 0) {
          <p class="ft-help">This list has no categories yet. Add one with “Add category”.</p>
        }
      </div>
      <div>
        <label class="ft-lbl" [for]="id + 'image'">Image address (optional)</label>
        <input class="ft-field" data-f data-k="ccimage" [id]="id + 'image'" autocomplete="off" autocapitalize="none" spellcheck="false" [value]="draft().image" (input)="patch({ image: $any($event.target).value })" />
      </div>
      <div>
        <label class="ft-lbl" [for]="id + 'ua'">User-Agent (optional)</label>
        <input class="ft-field" data-f data-k="ccua" [id]="id + 'ua'" autocomplete="off" spellcheck="false" [value]="draft().userAgent" (input)="patch({ userAgent: $any($event.target).value })" />
      </div>
      <div>
        <label class="ft-lbl" [for]="id + 'origin'">Origin (optional)</label>
        <input class="ft-field" data-f data-k="ccorigin" [id]="id + 'origin'" autocomplete="off" autocapitalize="none" spellcheck="false" [value]="draft().origin" (input)="patch({ origin: $any($event.target).value })" />
      </div>
      <div>
        <label class="ft-lbl" [for]="id + 'referrer'">Referrer (optional)</label>
        <input class="ft-field" data-f data-k="ccreferrer" [id]="id + 'referrer'" autocomplete="off" autocapitalize="none" spellcheck="false" [value]="draft().referrer" (input)="patch({ referrer: $any($event.target).value })" />
        <p class="ft-help">Sent to the stream's server when this channel plays. Leave them empty unless the stream needs them.</p>
      </div>
      <div>
        <button type="button" role="switch" data-f data-k="ccssl" class="ft-pick" [attr.aria-checked]="draft().ignoreSsl" (click)="patch({ ignoreSsl: !draft().ignoreSsl })">
          Ignore certificate errors <small>{{ draft().ignoreSsl ? "on" : "off" }}</small>
        </button>
      </div>
      <div class="ft-acts ft-acts-end">
        <button type="submit" data-f data-k="ccsave" class="ft-act ft-act-pri" [attr.aria-disabled]="saving() || duplicate() ? true : null">{{ saving() ? "Saving…" : editing() ? "Save" : "Add channel" }}</button>
        <button type="button" data-f data-k="cccancel" class="ft-act" (click)="cancelled.emit()">Cancel</button>
      </div>
    </form>
  `,
  host: { class: "ft-ex block", "data-expansion": "" },
})
export class ChannelFormComponent implements OnDestroy {
  private data = inject(MoreDataService);
  private error = inject(ErrorService);
  private focus = inject(FocusService);
  private host = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;

  /** The list the channel belongs to. */
  readonly sourceId = input.required<number>();
  /** The channel being edited; absent when one is added. */
  readonly channel = input<Channel | null>(null);
  readonly categories = input<Group[]>([]);
  readonly saved = output<void>();
  readonly cancelled = output<void>();

  protected readonly id = `ccf${nextFormId++}-`;
  protected readonly live = MediaType.livestream;
  protected readonly film = MediaType.movie;
  protected readonly draft = signal<ChannelDraft>(emptyChannelDraft());
  protected readonly editing = computed(() => this.channel()?.id != null);
  protected readonly saving = signal(false);
  /** The list has this name and address already. */
  protected readonly duplicate = signal(false);
  private readonly touched = signal<ReadonlySet<string>>(new Set());
  private readonly submitted = signal(false);
  /** The problems the user has earned: of fields they left, or all after a try to save. */
  protected readonly shown = computed(() => {
    const errors = channelErrors(this.draft());
    const touched = this.touched();
    const all = this.submitted();
    return { name: all || touched.has("name") ? errors.name : undefined, url: all || touched.has("url") ? errors.url : undefined };
  });
  private headerIds: Pick<ChannelHeaders, "id" | "channel_id"> | null = null;
  private checkTimer?: ReturnType<typeof setTimeout>;
  private checkToken = 0;

  constructor() {
    effect(() => {
      const channel = this.channel();
      untracked(() => {
        this.draft.set(channel ? channelDraftOf(channel) : emptyChannelDraft());
        this.headerIds = null;
        if (channel?.id != null) this.loadExtra(channel);
        requestAnimationFrame(() => this.focus.focus(this.focus.byKey("ccname", this.host)));
      });
    });
  }

  ngOnDestroy() {
    clearTimeout(this.checkTimer);
  }

  /** The headers and category the list did not carry. */
  private async loadExtra(channel: Channel) {
    try {
      const extra = await this.data.customChannelExtra(channel.id!, channel.group_id ?? undefined);
      if (this.channel() !== channel) return;
      this.headerIds = extra.headers ? { id: extra.headers.id, channel_id: extra.headers.channel_id } : null;
      const stored = channelDraftOf(channel, extra.headers);
      this.draft.update((draft) => ({ ...draft, userAgent: stored.userAgent, origin: stored.origin, referrer: stored.referrer, ignoreSsl: stored.ignoreSsl, groupId: extra.group?.id ?? draft.groupId }));
    } catch (e) {
      this.error.handleError(e, "Could not read the channel's headers");
    }
  }

  protected patch(change: Partial<ChannelDraft>) {
    this.draft.update((draft) => ({ ...draft, ...change }));
    if ("name" in change || "url" in change) this.scheduleCheck();
  }

  protected touch(field: string) {
    if (!this.touched().has(field)) this.touched.update((touched) => new Set(touched).add(field));
  }

  private scheduleCheck() {
    clearTimeout(this.checkTimer);
    this.duplicate.set(false);
    this.checkTimer = setTimeout(() => this.check(), CHECK_AFTER_MS);
  }

  /** Asks whether the list has this name and address already. Resolves to the answer. */
  private async check(): Promise<boolean> {
    clearTimeout(this.checkTimer);
    const token = ++this.checkToken;
    const draft = this.draft();
    const name = draft.name.trim();
    const url = draft.url.trim();
    if (!name || !url || !identityChanged(draft, this.channel())) {
      this.duplicate.set(false);
      return false;
    }
    try {
      const exists = await this.data.channelExists(name, url, this.sourceId());
      if (token === this.checkToken) this.duplicate.set(exists);
      return exists;
    } catch (e) {
      // The backend refuses a duplicate on its own terms; saving is not held up by this.
      console.error(e);
      return false;
    }
  }

  protected async save() {
    if (this.saving()) return;
    this.submitted.set(true);
    const errors = channelErrors(this.draft());
    if (errors.name || errors.url) {
      this.focus.focus(this.focus.byKey(errors.name ? "ccname" : "ccurl", this.host));
      return;
    }
    this.saving.set(true);
    try {
      if (await this.check()) return;
      const channel = this.channel();
      const payload = customChannelOf(this.draft(), channel ?? { source_id: this.sourceId() }, this.headerIds);
      if (channel?.id != null) await this.data.editCustomChannel(payload);
      else await this.data.addCustomChannel(payload);
      this.saved.emit();
    } catch (e) {
      this.error.handleError(e, this.editing() ? "Could not save the channel" : "Could not add the channel");
    } finally {
      this.saving.set(false);
    }
  }
}

/** Adding or renaming a category of a custom list. */
@Component({
  selector: "ft-category-form",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <form class="ft-form" novalidate (submit)="$event.preventDefault(); save()">
      <div>
        <label class="ft-lbl" [for]="id + 'name'">Name</label>
        <input
          class="ft-field"
          data-f
          data-k="cgname"
          [id]="id + 'name'"
          autocomplete="off"
          spellcheck="false"
          [value]="draft().name"
          [attr.aria-invalid]="shownError() ? true : null"
          [attr.aria-describedby]="shownError() ? id + 'name-error' : null"
          (input)="patch({ name: $any($event.target).value })"
          (blur)="touched.set(true)"
        />
        @if (shownError(); as message) {
          <p [id]="id + 'name-error'" class="ft-err">{{ message }}</p>
        }
      </div>
      <div>
        <label class="ft-lbl" [for]="id + 'image'">Image address (optional)</label>
        <input class="ft-field" data-f data-k="cgimage" [id]="id + 'image'" autocomplete="off" autocapitalize="none" spellcheck="false" [value]="draft().image" (input)="patch({ image: $any($event.target).value })" />
      </div>
      <div class="ft-acts ft-acts-end">
        <button type="submit" data-f data-k="cgsave" class="ft-act ft-act-pri" [attr.aria-disabled]="saving() || taken() ? true : null">{{ saving() ? "Saving…" : editing() ? "Save" : "Add category" }}</button>
        <button type="button" data-f data-k="cgcancel" class="ft-act" (click)="cancelled.emit()">Cancel</button>
      </div>
    </form>
  `,
  host: { class: "ft-ex block", "data-expansion": "" },
})
export class CategoryFormComponent implements OnDestroy {
  private data = inject(MoreDataService);
  private error = inject(ErrorService);
  private focus = inject(FocusService);
  private host = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;

  readonly sourceId = input.required<number>();
  /** The category being edited; absent when one is added. */
  readonly category = input<Group | null>(null);
  readonly saved = output<void>();
  readonly cancelled = output<void>();

  protected readonly id = `cgf${nextFormId++}-`;
  protected readonly draft = signal<CategoryDraft>(categoryDraftOf(null));
  protected readonly editing = computed(() => this.category()?.id != null);
  protected readonly saving = signal(false);
  /** Another category of the list has this name. */
  protected readonly taken = signal(false);
  protected readonly touched = signal(false);
  private readonly submitted = signal(false);
  protected readonly shownError = computed(() => {
    const message = categoryNameError(this.draft().name, this.taken());
    // "Taken" is said at once; "required" only once the user has had a go.
    return this.taken() || this.touched() || this.submitted() ? message : undefined;
  });
  private checkTimer?: ReturnType<typeof setTimeout>;
  private checkToken = 0;

  constructor() {
    effect(() => {
      const category = this.category();
      untracked(() => {
        this.draft.set(categoryDraftOf(category));
        requestAnimationFrame(() => this.focus.focus(this.focus.byKey("cgname", this.host)));
      });
    });
  }

  ngOnDestroy() {
    clearTimeout(this.checkTimer);
  }

  protected patch(change: Partial<CategoryDraft>) {
    this.draft.update((draft) => ({ ...draft, ...change }));
    if ("name" in change) {
      clearTimeout(this.checkTimer);
      this.taken.set(false);
      this.checkTimer = setTimeout(() => this.check(), CHECK_AFTER_MS);
    }
  }

  private async check(): Promise<boolean> {
    clearTimeout(this.checkTimer);
    const token = ++this.checkToken;
    const name = this.draft().name.trim();
    // Its own name is not taken.
    if (!name || name === (this.category()?.name ?? null)) {
      this.taken.set(false);
      return false;
    }
    try {
      const exists = await this.data.categoryExists(name, this.sourceId());
      if (token === this.checkToken) this.taken.set(exists);
      return exists;
    } catch (e) {
      console.error(e);
      return false;
    }
  }

  protected async save() {
    if (this.saving()) return;
    this.submitted.set(true);
    if (!this.draft().name.trim()) {
      this.focus.focus(this.focus.byKey("cgname", this.host));
      return;
    }
    this.saving.set(true);
    try {
      if (await this.check()) {
        this.focus.focus(this.focus.byKey("cgname", this.host));
        return;
      }
      const category = this.category();
      const group = groupOf(this.draft(), { id: category?.id, source_id: this.sourceId() });
      if (category?.id != null) await this.data.editCustomCategory(group);
      else await this.data.addCustomCategory(group);
      this.saved.emit();
    } catch (e) {
      this.error.handleError(e, this.editing() ? "Could not save the category" : "Could not add the category");
    } finally {
      this.saving.set(false);
    }
  }
}
