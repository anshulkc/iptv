import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, inject, input, output, signal, untracked } from "@angular/core";
import { HlmSwitchImports } from "@spartan-ng/helm/switch";
import { LatestGuard } from "../../home/search-pipeline";
import { CustomChanelExtraData } from "../../models/customChannelExtraData";
import { MediaType } from "../../models/mediaType";
import { ToastService } from "../../toast/toast.service";
import { FocusService } from "../focus/focus.service";
import { Item } from "../models";
import { messageOf } from "./custom-panel";
import { CustomGroup, CustomListsService } from "./custom-lists.service";
import {
  CHANNEL_EXISTS,
  ChannelFields,
  EMPTY_CHANNEL,
  channelPayload,
  needsExistsCheck,
  requiredError,
} from "./validation";

/**
 * The form for one custom channel, added to a list or edited. It validates
 * as it goes, says what is wrong next to the field and reports a failed save
 * in place without losing what was typed.
 */
@Component({
  selector: "ft-channel-form",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [HlmSwitchImports],
  template: `
    <form class="ft-form" novalidate (submit)="$event.preventDefault(); submit()" (keydown.escape)="$event.stopPropagation(); cancelled.emit()">
      <div>
        <label class="ft-lbl" [for]="id + 'name'">Name</label>
        <input
          class="ft-field"
          data-f
          [attr.data-k]="id + 'name'"
          [id]="id + 'name'"
          autocomplete="off"
          placeholder="My cool channel"
          [value]="fields().name"
          [attr.aria-invalid]="nameError() ? 'true' : null"
          [attr.aria-describedby]="nameError() ? id + 'name-err' : null"
          (input)="patch({ name: $any($event.target).value })"
          (blur)="touch('name')"
        />
        @if (nameError(); as message) {
          <p class="ft-err" role="alert" [id]="id + 'name-err'">{{ message }}</p>
        }
      </div>
      <div>
        <label class="ft-lbl" [for]="id + 'url'">Address</label>
        <input
          class="ft-field"
          data-f
          [attr.data-k]="id + 'url'"
          [id]="id + 'url'"
          autocomplete="off"
          autocapitalize="none"
          spellcheck="false"
          placeholder="A stream link: YouTube, Twitch, anything the player opens"
          [value]="fields().url"
          [attr.aria-invalid]="urlError() ? 'true' : null"
          [attr.aria-describedby]="urlError() ? id + 'url-err' : null"
          (input)="patch({ url: $any($event.target).value })"
          (blur)="touch('url')"
        />
        @if (urlError(); as message) {
          <p class="ft-err" role="alert" [id]="id + 'url-err'">{{ message }}</p>
        }
      </div>
      @if (exists()) {
        <p class="ft-err" role="alert">{{ existsMessage }}</p>
      }
      <div>
        <span class="ft-lbl" [id]="id + 'type'">Kind</span>
        <div class="ft-opts" role="radiogroup" [attr.aria-labelledby]="id + 'type'">
          <button type="button" role="radio" data-f [attr.data-k]="id + 'live'" class="ft-pick" [attr.aria-checked]="fields().mediaType === MediaType.livestream" (click)="patch({ mediaType: MediaType.livestream })"><u></u>Live channel</button>
          <button type="button" role="radio" data-f [attr.data-k]="id + 'movie'" class="ft-pick" [attr.aria-checked]="fields().mediaType === MediaType.movie" (click)="patch({ mediaType: MediaType.movie })"><u></u>Film</button>
        </div>
      </div>
      <div>
        <span class="ft-lbl" [id]="id + 'cat'">Category</span>
        @if (groupsFailed()) {
          <p class="ft-help">The categories could not be loaded. The channel can be saved without one.</p>
        } @else {
          <div class="ft-opts" role="radiogroup" [attr.aria-labelledby]="id + 'cat'">
            <button type="button" role="radio" data-f [attr.data-k]="id + 'g-none'" class="ft-pick" [attr.aria-checked]="fields().groupId === null" (click)="patch({ groupId: null })"><u></u>None</button>
            @for (group of groups(); track group.id) {
              <button type="button" role="radio" data-f [attr.data-k]="id + 'g' + group.id" class="ft-pick" [attr.aria-checked]="fields().groupId === group.id" (click)="patch({ groupId: group.id })"><u></u>{{ group.name }}</button>
            }
          </div>
        }
      </div>
      <div>
        <label class="ft-lbl" [for]="id + 'image'">Picture (link, optional)</label>
        <input
          class="ft-field"
          data-f
          [attr.data-k]="id + 'image'"
          [id]="id + 'image'"
          autocomplete="off"
          autocapitalize="none"
          spellcheck="false"
          placeholder="http://mycoolsite.com/image.png"
          [value]="fields().image"
          (input)="patch({ image: $any($event.target).value })"
        />
      </div>
      <div class="ft-acts">
        <button type="button" data-f [attr.data-k]="id + 'more'" class="ft-act" [attr.aria-expanded]="more()" (click)="more.set(!more())">
          {{ more() ? "Hide request headers" : "Request headers (optional)" }}
        </button>
      </div>
      @if (more()) {
        <div>
          <label class="ft-lbl" [for]="id + 'ua'">User-Agent</label>
          <input class="ft-field" data-f [attr.data-k]="id + 'ua'" [id]="id + 'ua'" autocomplete="off" spellcheck="false" placeholder="Mozilla/5.0 (Windows NT 10.0; Win64; x64)…" [value]="fields().userAgent" (input)="patch({ userAgent: $any($event.target).value })" />
        </div>
        <div>
          <label class="ft-lbl" [for]="id + 'origin'">Origin</label>
          <input class="ft-field" data-f [attr.data-k]="id + 'origin'" [id]="id + 'origin'" autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="http://mycoolsite.com" [value]="fields().httpOrigin" (input)="patch({ httpOrigin: $any($event.target).value })" />
        </div>
        <div>
          <label class="ft-lbl" [for]="id + 'ref'">Referrer</label>
          <input class="ft-field" data-f [attr.data-k]="id + 'ref'" [id]="id + 'ref'" autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="http://mycoolsite.com" [value]="fields().referrer" (input)="patch({ referrer: $any($event.target).value })" />
        </div>
        <label class="ft-set-ctl ft-check">
          <hlm-switch data-f [attr.data-k]="id + 'ssl'" [checked]="fields().ignoreSsl" (checkedChange)="patch({ ignoreSsl: $event })" />
          Ignore SSL certificate errors
        </label>
      }
      @if (failure()) {
        <p class="ft-err" role="alert">The channel was not saved: {{ failure() }}</p>
      }
      <div class="ft-acts ft-acts-end">
        <button type="submit" data-f [attr.data-k]="id + 'save'" class="ft-act ft-act-pri" [attr.aria-disabled]="busy() ? true : null">{{ busy() ? "Saving…" : "Save" }}</button>
        <button type="button" data-f [attr.data-k]="id + 'cancel'" class="ft-act" (click)="cancelled.emit()">Cancel</button>
      </div>
    </form>
  `,
  host: { class: "block" },
})
export class ChannelFormComponent {
  private lists = inject(CustomListsService);
  private toast = inject(ToastService);
  private focus = inject(FocusService);
  private host = inject<ElementRef<HTMLElement>>(ElementRef);
  private existsGuard = new LatestGuard();

  protected readonly MediaType = MediaType;
  protected readonly existsMessage = CHANNEL_EXISTS;

  /** The custom list the channel belongs to. */
  readonly sourceId = input.required<number>();
  /** The channel being edited; none when adding. */
  readonly channel = input<Item>();
  /** Its headers and category, for an edit. */
  readonly extra = input<CustomChanelExtraData>();
  /** Prefix for the focus keys, unique on the page. */
  readonly k = input("cf-");
  readonly saved = output<void>();
  readonly cancelled = output<void>();

  protected get id() {
    return this.k();
  }

  protected readonly fields = signal<ChannelFields>({ ...EMPTY_CHANNEL });
  private readonly touched = signal({ name: false, url: false });
  protected readonly exists = signal(false);
  protected readonly groups = signal<CustomGroup[]>([]);
  protected readonly groupsFailed = signal(false);
  protected readonly more = signal(false);
  protected readonly busy = signal(false);
  protected readonly failure = signal("");

  protected readonly nameError = computed(() => (this.touched().name ? requiredError(this.fields().name) : null));
  protected readonly urlError = computed(() => (this.touched().url ? requiredError(this.fields().url) : null));

  constructor() {
    // Start from the channel being edited.
    effect(() => {
      const channel = this.channel();
      const extra = this.extra();
      untracked(() => {
        if (!channel) return;
        const headers = extra?.headers;
        this.fields.set({
          name: channel.name ?? "",
          url: channel.url ?? "",
          image: channel.image ?? "",
          mediaType: channel.media_type === MediaType.movie ? MediaType.movie : MediaType.livestream,
          groupId: extra?.group?.id ?? channel.group_id ?? null,
          userAgent: headers?.user_agent ?? "",
          httpOrigin: headers?.http_origin ?? "",
          referrer: headers?.referrer ?? "",
          ignoreSsl: !!headers?.ignore_ssl,
        });
        this.more.set(!!(headers?.user_agent || headers?.http_origin || headers?.referrer || headers?.ignore_ssl));
      });
    });
    effect(() => {
      const sourceId = this.sourceId();
      untracked(() => this.loadGroups(sourceId));
    });
    // Whether a channel with this name and address is already there.
    effect((onCleanup) => {
      const { name, url } = this.fields();
      const original = this.channel();
      untracked(() => this.exists.set(false));
      if (!needsExistsCheck(name, url, original)) return;
      const timer = setTimeout(async () => {
        const token = this.existsGuard.next();
        try {
          const exists = await this.lists.channelExists(name.trim(), url.trim(), this.sourceId());
          if (this.existsGuard.isCurrent(token)) this.exists.set(exists);
        } catch (e) {
          // Saving will report a real problem; this check is a courtesy.
          console.error(e);
        }
      }, 300);
      onCleanup(() => clearTimeout(timer));
    });
    requestAnimationFrame(() => this.focus.focus(this.host.nativeElement.querySelector<HTMLElement>("input")));
  }

  private async loadGroups(sourceId: number) {
    try {
      this.groups.set(await this.lists.groups(sourceId));
      this.groupsFailed.set(false);
    } catch (e) {
      console.error(e);
      this.groupsFailed.set(true);
    }
  }

  protected patch(change: Partial<ChannelFields>) {
    this.fields.update((fields) => ({ ...fields, ...change }));
    this.failure.set("");
  }

  protected touch(field: "name" | "url") {
    this.touched.update((touched) => ({ ...touched, [field]: true }));
  }

  protected async submit() {
    if (this.busy()) return;
    this.touched.set({ name: true, url: true });
    const fields = this.fields();
    if (requiredError(fields.name) || requiredError(fields.url) || this.exists()) {
      requestAnimationFrame(() => {
        const bad = this.host.nativeElement.querySelector<HTMLElement>("[aria-invalid=true]");
        if (bad) this.focus.focus(bad);
      });
      return;
    }
    this.busy.set(true);
    this.failure.set("");
    const original = this.channel();
    try {
      const payload = channelPayload(fields, this.sourceId(), original?.id);
      if (original) await this.lists.editChannel(payload);
      else await this.lists.addChannel(payload);
      this.toast.success(original ? "Channel updated" : "Channel added");
      this.saved.emit();
    } catch (e) {
      this.failure.set(messageOf(e));
    }
    this.busy.set(false);
  }
}
