import { ChangeDetectionStrategy, Component, computed, inject, signal } from "@angular/core";
import { ActivatedRoute } from "@angular/router";
import { ErrorService } from "../../error.service";
import { Channel } from "../../models/channel";
import { Group } from "../../models/group";
import { MediaType } from "../../models/mediaType";
import { Source } from "../../models/source";
import { SourceType } from "../../models/sourceType";
import { ToastService } from "../../toast/toast.service";
import { CatalogService } from "../data/catalog.service";
import { GroupComponent, LinesSkeletonComponent, NoticeComponent } from "../ui/blocks";
import { NavLineComponent } from "../ui/items";
import { CategoryFormComponent, ChannelFormComponent } from "./custom-forms.component";
import { MoreDataService } from "./more-data.service";
import { useMorePage } from "./more-page";

/** What is open on the page, one thing at a time. */
type Open =
  | { kind: "add-channel" }
  | { kind: "edit-channel"; channel: Channel }
  | { kind: "delete-channel"; channel: Channel }
  | { kind: "add-category" }
  | { kind: "edit-category"; category: Group }
  | { kind: "delete-category"; category: Group; hasChannels: boolean }
  | { kind: "import" };

/** How many channels are listed before "Show more". */
const STEP = 60;

/**
 * A custom list: the user's own channels and categories. Add, edit, export
 * and delete a channel; add, rename and delete a category; import an
 * exported file. Every form opens in place, under the line it is about.
 */
@Component({
  selector: "ft-custom-source",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GroupComponent, NavLineComponent, LinesSkeletonComponent, NoticeComponent, ChannelFormComponent, CategoryFormComponent],
  template: `
    <ft-group label="Custom list" [sub]="source()?.name ?? ''">
      <button ftNav k="bk" (click)="page.back()">← Back</button>
      @switch (status()) {
        @case ("loading") {
          <ft-lines-skeleton [count]="3" />
        }
        @case ("missing") {
          <ft-notice message="This is not one of your custom lists. Open it from Settings, Sources." retryLabel="Back" (retry)="page.back()" />
        }
        @case ("error") {
          <ft-notice message="The list could not be loaded." (retry)="load()" />
        }
        @default {
          <div class="ft-acts ft-acts-top">
            <button type="button" data-f data-k="cuaddch" class="ft-act ft-act-pri" [attr.aria-expanded]="open()?.kind === 'add-channel'" (click)="toggle({ kind: 'add-channel' }, 'cuaddch')">Add channel</button>
            <button type="button" data-f data-k="cuaddcat" class="ft-act" [attr.aria-expanded]="open()?.kind === 'add-category'" (click)="toggle({ kind: 'add-category' }, 'cuaddcat')">Add category</button>
            <button type="button" data-f data-k="cuimport" class="ft-act" [attr.aria-expanded]="open()?.kind === 'import'" (click)="toggle({ kind: 'import' }, 'cuimport')">Import a file…</button>
          </div>
          @switch (open()?.kind) {
            @case ("add-channel") {
              <ft-channel-form [sourceId]="sourceId" [categories]="categories()" (saved)="done('Channel added', 'cuaddch')" (cancelled)="close()" />
            }
            @case ("add-category") {
              <ft-category-form [sourceId]="sourceId" (saved)="done('Category added', 'cuaddcat')" (cancelled)="close()" />
            }
            @case ("import") {
              <div class="ft-ex block" data-expansion>
                <div class="ft-form">
                  <p class="ft-help">Import a channel (.otv) or a category with its channels (.otvg) that was exported from Fred TV.</p>
                  <div>
                    <label class="ft-lbl" for="cu-import-name">Name to give it (optional)</label>
                    <input class="ft-field" data-f data-k="cuimportname" id="cu-import-name" autocomplete="off" spellcheck="false" [value]="importName()" (input)="importName.set($any($event.target).value)" />
                    <p class="ft-help">Leave empty to keep the name in the file. A different name avoids a duplicate.</p>
                  </div>
                  <div class="ft-acts ft-acts-end">
                    <button type="button" data-f data-k="cuimportgo" class="ft-act ft-act-pri" [attr.aria-disabled]="busy() ? true : null" (click)="importFile()">{{ busy() ? "Importing…" : "Choose file…" }}</button>
                    <button type="button" data-f data-k="cuimportno" class="ft-act" (click)="close()">Cancel</button>
                  </div>
                </div>
              </div>
            }
          }
        }
      }
    </ft-group>

    @if (status() === "ready") {
      <ft-group label="Channels" [sub]="channels().length ? channels().length.toLocaleString() : ''">
        @for (channel of shownChannels(); track channel.id) {
          <div class="ft-ln ft-ln-static cu-line">
            <span class="ft-tt ft-tt-name">{{ channel.name }}</span>
            <span class="ft-mm">{{ facts(channel) }}</span>
            <span class="cu-acts">
              <button type="button" data-f [attr.data-k]="'cue' + channel.id" class="ft-act" [attr.aria-label]="'Edit ' + channel.name" [attr.aria-expanded]="isOpen('edit-channel', channel.id)" (click)="toggle({ kind: 'edit-channel', channel }, 'cue' + channel.id)">Edit</button>
              <button type="button" data-f [attr.data-k]="'cux' + channel.id" class="ft-act" [attr.aria-label]="'Export ' + channel.name" (click)="exportChannel(channel)">Export…</button>
              <button type="button" data-f [attr.data-k]="'cud' + channel.id" class="ft-act ft-act-warn" [attr.aria-label]="'Delete ' + channel.name" (click)="toggle({ kind: 'delete-channel', channel }, 'cud' + channel.id)">Delete</button>
            </span>
          </div>
          @if (isOpen("edit-channel", channel.id)) {
            <ft-channel-form [sourceId]="sourceId" [channel]="channel" [categories]="categories()" (saved)="done('Channel saved', 'cue' + channel.id)" (cancelled)="close()" />
          } @else if (isOpen("delete-channel", channel.id)) {
            <div class="ft-ex block" data-expansion role="alert">
              <div class="ft-acts">
                <span class="ft-ask">Delete “{{ channel.name }}”? This cannot be undone.</span>
                <button type="button" data-f data-k="cuyes" class="ft-act ft-act-warn" [attr.aria-disabled]="busy() ? true : null" (click)="deleteChannel(channel)">Delete</button>
                <button type="button" data-f data-k="cuno" class="ft-act" (click)="close()">Cancel</button>
              </div>
            </div>
          }
        } @empty {
          <p class="ft-fix">No channels yet. Add one, or import a file.</p>
        }
        @if (channels().length > limit()) {
          <button ftNav k="cumore" [meta]="(channels().length - limit()).toLocaleString() + ' more'" (click)="showMore()">Show more</button>
        }
      </ft-group>

      <ft-group label="Categories" [sub]="categories().length ? categories().length.toLocaleString() : ''">
        @for (category of categories(); track category.id) {
          <div class="ft-ln ft-ln-static cu-line">
            <span class="ft-tt ft-tt-name">{{ category.name }}</span>
            <span class="ft-mm"></span>
            <span class="cu-acts">
              <button type="button" data-f [attr.data-k]="'cge' + category.id" class="ft-act" [attr.aria-label]="'Edit ' + category.name" [attr.aria-expanded]="isOpen('edit-category', category.id)" (click)="toggle({ kind: 'edit-category', category }, 'cge' + category.id)">Edit</button>
              <button type="button" data-f [attr.data-k]="'cgd' + category.id" class="ft-act ft-act-warn" [attr.aria-label]="'Delete ' + category.name" (click)="askDeleteCategory(category)">Delete</button>
            </span>
          </div>
          @if (isOpen("edit-category", category.id)) {
            <ft-category-form [sourceId]="sourceId" [category]="category" (saved)="done('Category saved', 'cge' + category.id)" (cancelled)="close()" />
          } @else if (deleting(category.id); as deletion) {
            <div class="ft-ex block" data-expansion role="alert">
              @if (deletion.hasChannels) {
                <p class="ft-ask">“{{ category.name }}” has channels. Where should they go?</p>
                <div class="ft-opts cu-move" role="radiogroup" aria-label="Move its channels to">
                  <button type="button" role="radio" data-f data-k="cumove" class="ft-pick" [attr.aria-checked]="moveTo() === null" (click)="moveTo.set(null)">No category</button>
                  @for (other of categories(); track other.id) {
                    @if (other.id !== category.id) {
                      <button type="button" role="radio" data-f [attr.data-k]="'cumove' + other.id" class="ft-pick" [attr.aria-checked]="moveTo() === other.id" (click)="moveTo.set(other.id!)">{{ other.name }}</button>
                    }
                  }
                </div>
              }
              <div class="ft-acts">
                @if (!deletion.hasChannels) {
                  <span class="ft-ask">Delete the category “{{ category.name }}”? This cannot be undone.</span>
                }
                <button type="button" data-f data-k="cuyes" class="ft-act ft-act-warn" [attr.aria-disabled]="busy() ? true : null" (click)="deleteCategory(category, deletion.hasChannels)">Delete category</button>
                <button type="button" data-f data-k="cuno" class="ft-act" (click)="close()">Cancel</button>
              </div>
            </div>
          }
        } @empty {
          <p class="ft-fix">No categories. Channels can do without one.</p>
        }
      </ft-group>
    }
  `,
  styles: `
    .cu-line {
      min-height: 2.9rem;
      gap: 0.9rem;
    }
    .cu-line .ft-tt {
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
    .cu-acts {
      display: flex;
      flex: none;
      gap: 1rem;
    }
    .cu-move {
      margin: 0.3rem 0 0.7rem;
    }
    /* A form under an action row or a short line has no artwork column to clear. */
    .ft-ex {
      padding-left: 1.2rem;
    }
    @media (max-width: 34rem) {
      .cu-line .ft-mm {
        display: none;
      }
    }
  `,
  host: { class: "block", "(keydown)": "page.onKey($event, back)" },
})
export class CustomSourceComponent {
  private data = inject(MoreDataService);
  private catalog = inject(CatalogService);
  private error = inject(ErrorService);
  private toast = inject(ToastService);
  private route = inject(ActivatedRoute);
  protected readonly page = useMorePage();

  protected readonly sourceId = Number(this.route.snapshot.paramMap.get("source"));
  protected readonly status = signal<"loading" | "ready" | "missing" | "error">("loading");
  protected readonly source = signal<Source | null>(null);
  protected readonly channels = signal<Channel[]>([]);
  protected readonly categories = signal<Group[]>([]);
  protected readonly open = signal<Open | null>(null);
  protected readonly limit = signal(STEP);
  protected readonly shownChannels = computed(() => this.channels().slice(0, this.limit()));
  protected readonly busy = signal(false);
  protected readonly importName = signal("");
  /** Where the channels of a category being deleted go; null leaves them without one. */
  protected readonly moveTo = signal<number | null>(null);
  /** The control that opened what is open, to return to. */
  private opener = "bk";

  /** Escape: close what is open, then leave. */
  protected readonly back = () => {
    if (this.open()) this.close();
    else this.page.back();
  };

  constructor() {
    this.load(true);
  }

  protected async load(first = false) {
    if (first || this.status() === "error") this.status.set("loading");
    try {
      const { sources } = await this.catalog.loadLibrary();
      const source = sources.find((s) => s.id === this.sourceId && s.source_type === SourceType.Custom);
      if (!source) {
        this.status.set("missing");
        return;
      }
      this.source.set(source);
      const [channels, categories] = await Promise.all([this.data.customChannels(this.sourceId), this.data.customCategories(this.sourceId)]);
      this.channels.set(channels);
      this.categories.set(categories);
      this.status.set("ready");
      if (first) this.openFromAddress();
    } catch (e) {
      console.error(e);
      if (first || this.status() === "loading") this.status.set("error");
      else this.error.handleError(e, "Could not read the list again");
    }
  }

  /** "?edit=12" or "?delete=12": an item's menu asked for it. */
  private openFromAddress() {
    const query = this.route.snapshot.queryParamMap;
    const kind = query.has("edit") ? "edit-channel" : query.has("delete") ? "delete-channel" : null;
    if (!kind) return;
    const id = Number(query.get("edit") ?? query.get("delete"));
    const at = this.channels().findIndex((channel) => channel.id === id);
    if (at < 0) return;
    if (at >= this.limit()) this.limit.set(at + 1);
    const channel = this.channels()[at];
    this.opener = (kind === "edit-channel" ? "cue" : "cud") + id;
    this.open.set({ kind, channel });
    if (kind === "delete-channel") this.page.focus("cuno");
  }

  protected isOpen(kind: Open["kind"], id: number | undefined): boolean {
    const open = this.open();
    if (!open || open.kind !== kind) return false;
    if ("channel" in open) return open.channel.id === id;
    if ("category" in open) return open.category.id === id;
    return false;
  }

  protected deleting(id: number | undefined) {
    const open = this.open();
    return open?.kind === "delete-category" && open.category.id === id ? open : null;
  }

  /** Opens something, or closes it when it is what is open. */
  protected toggle(next: Open, opener: string) {
    const now = this.open();
    const same = now?.kind === next.kind && ("channel" in next ? "channel" in now! && now.channel.id === next.channel.id : "category" in next ? "category" in now! && now.category.id === next.category.id : true);
    if (same) {
      this.close();
      return;
    }
    this.opener = opener;
    this.open.set(next);
    // The forms take focus themselves; a question starts on its safe answer.
    if (next.kind === "delete-channel") this.page.focus("cuno");
    if (next.kind === "import") this.page.focus("cuimportname");
  }

  protected close() {
    this.open.set(null);
    this.page.focus(this.opener);
  }

  /** Something was saved: say so, read the list again, return to where it started. */
  protected async done(message: string, focusKey: string) {
    this.toast.success(message);
    this.open.set(null);
    await this.load();
    this.page.focus(focusKey);
  }

  protected facts(channel: Channel): string {
    const category = this.categories().find((c) => c.id === channel.group_id)?.name;
    return [category, channel.media_type === MediaType.movie ? "Film" : channel.media_type === MediaType.serie ? "Series" : "Channel"].filter(Boolean).join(" · ");
  }

  protected showMore() {
    const first = this.channels()[this.limit()];
    this.limit.update((limit) => limit + STEP);
    if (first) this.page.focus("cue" + first.id);
  }

  protected async exportChannel(channel: Channel) {
    try {
      const path = await this.data.shareCustomChannel(channel);
      if (path) this.toast.success(`Channel exported to ${path}`);
    } catch (e) {
      this.error.handleError(e, "Could not export the channel");
    }
  }

  protected async deleteChannel(channel: Channel) {
    if (this.busy() || channel.id == null) return;
    this.busy.set(true);
    const at = this.channels().findIndex((c) => c.id === channel.id);
    try {
      await this.data.deleteCustomChannel(channel.id);
      this.toast.success(`“${channel.name}” deleted`);
      this.open.set(null);
      await this.load();
      // The line is gone: onto its neighbour.
      const next = this.channels()[Math.min(at, this.channels().length - 1)];
      this.page.focus(next ? "cue" + next.id : "cuaddch");
    } catch (e) {
      this.error.handleError(e, "Could not delete the channel");
    } finally {
      this.busy.set(false);
    }
  }

  /** A category with channels needs to know where they go; an empty one only a yes. */
  protected async askDeleteCategory(category: Group) {
    if (this.deleting(category.id)) {
      this.close();
      return;
    }
    try {
      const hasChannels = await this.data.categoryNotEmpty(category.id!);
      this.moveTo.set(null);
      this.opener = "cgd" + category.id;
      this.open.set({ kind: "delete-category", category, hasChannels });
      this.page.focus("cuno");
    } catch (e) {
      this.error.handleError(e, "Could not check the category");
    }
  }

  protected async deleteCategory(category: Group, hasChannels: boolean) {
    if (this.busy() || category.id == null) return;
    this.busy.set(true);
    try {
      await this.data.deleteCustomCategory(category.id, hasChannels, this.moveTo());
      this.toast.success(`Category “${category.name}” deleted`);
      this.open.set(null);
      await this.load();
      const next = this.categories()[0];
      this.page.focus(next ? "cge" + next.id : "cuaddcat");
    } catch (e) {
      this.error.handleError(e, "Could not delete the category");
    } finally {
      this.busy.set(false);
    }
  }

  protected async importFile() {
    if (this.busy()) return;
    try {
      const path = await this.data.pickImportFile();
      if (!path) return;
      this.busy.set(true);
      await this.data.importInto(this.sourceId, path, this.importName().trim() || undefined);
      this.importName.set("");
      await this.done("File imported", "cuimport");
    } catch (e) {
      this.error.handleError(e, "Could not import the file");
    } finally {
      this.busy.set(false);
    }
  }
}
