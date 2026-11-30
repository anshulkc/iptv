import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, inject, signal, untracked } from "@angular/core";
import { ErrorService } from "../../error.service";
import { BROWSE_MAX_LIMIT } from "../data/catalog.service";
import { LibraryService } from "../data/library.service";
import { FocusService } from "../focus/focus.service";
import { Item } from "../models";
import { CollectionComponent, CollectionItem, GroupComponent, LinesSkeletonComponent, NoticeComponent } from "../ui/blocks";
import { NavLineComponent } from "../ui/items";
import { MoreDataService } from "./more-data.service";
import { useMorePage } from "./more-page";

/** How many entries are fetched at a time. */
const STEP = 60;
/** Focus key prefix of the lines. */
const K = "hi";

/**
 * Everything that was watched, newest first, in the same lines as every
 * other list. One entry is removed from its menu (or the preview pane); the
 * whole history is cleared here, after a confirmation on the same line.
 */
@Component({
  selector: "ft-history-list",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GroupComponent, NavLineComponent, CollectionComponent, LinesSkeletonComponent, NoticeComponent],
  template: `
    <ft-group label="History" [sub]="sub()">
      <button ftNav k="bk" (click)="page.back('/')">← Back to your things</button>
      @switch (status()) {
        @case ("loading") {
          <ft-lines-skeleton [count]="6" />
        }
        @case ("error") {
          <ft-notice message="The history could not be loaded." (retry)="load()" />
        }
        @default {
          @if (items().length === 0) {
            <p class="ft-fix">Nothing watched yet. What you play is listed here, newest first.</p>
          } @else {
            <div class="ft-acts ft-acts-top" [attr.role]="confirming() ? 'alert' : null">
              @if (confirming()) {
                <span class="ft-ask">Clear all {{ countText() }}? Continue and what the list has learned go with them. This cannot be undone.</span>
                <button type="button" data-f data-k="hcyes" class="ft-act ft-act-warn" [disabled]="clearing()" (click)="clear()">{{ clearing() ? "Clearing…" : "Clear history" }}</button>
                <button type="button" data-f data-k="hcno" class="ft-act" [disabled]="clearing()" (click)="cancel()">Cancel</button>
              } @else {
                <button type="button" data-f data-k="hclear" class="ft-act" (click)="ask()">Clear history…</button>
                <span class="ft-help">To remove one entry, open its menu: right-click, or hold Enter.</span>
              }
            </div>
            <ft-collection [items]="entries()" k="${K}" />
            @if (hasMore()) {
              <button ftNav k="hmore" [meta]="remaining()" (click)="showMore()">{{ loadingMore() ? "Loading…" : "Show more" }}</button>
            }
          }
        }
      }
    </ft-group>
  `,
  host: { class: "block", "(keydown)": "onKey($event)", "(focusin)": "noteLine($event)" },
})
export class HistoryListComponent {
  private data = inject(MoreDataService);
  private library = inject(LibraryService);
  private error = inject(ErrorService);
  private focus = inject(FocusService);
  private host = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  protected readonly page = useMorePage();

  protected readonly status = signal<"loading" | "ready" | "error">("loading");
  protected readonly items = signal<Item[]>([]);
  protected readonly total = signal<number | null>(null);
  protected readonly confirming = signal(false);
  protected readonly clearing = signal(false);
  protected readonly loadingMore = signal(false);
  /** Position of the line that had focus last, to stay there when it is removed. */
  private lastLine = 0;

  protected readonly entries = computed<CollectionItem[]>(() => this.items().map((item) => ({ item, history: true })));
  protected readonly countText = computed(() => {
    const total = this.total() ?? this.items().length;
    return `${total.toLocaleString()} ${total === 1 ? "entry" : "entries"}`;
  });
  protected readonly sub = computed(() => (this.status() === "ready" && this.items().length ? `${(this.total() ?? this.items().length).toLocaleString()} watched` : ""));
  protected readonly hasMore = computed(() => this.items().length < (this.total() ?? 0));
  protected readonly remaining = computed(() => `${((this.total() ?? 0) - this.items().length).toLocaleString()} more`);

  constructor() {
    this.load();
    // An entry removed from its menu, or something just played: read the list again.
    let first = true;
    effect(() => {
      this.library.historyRevision();
      if (!first) untracked(() => this.refresh());
      first = false;
    });
  }

  protected async load() {
    this.status.set("loading");
    try {
      const range = await this.data.history(0, STEP, true);
      this.items.set(range.items);
      this.total.set(range.total ?? range.items.length);
      this.status.set("ready");
    } catch (e) {
      console.error(e);
      this.status.set("error");
    }
  }

  /** Reads again what is shown, and keeps focus at the same place in the list. */
  private async refresh() {
    const wanted = Math.max(STEP, this.items().length);
    try {
      const items: Item[] = [];
      let total = 0;
      // The backend returns at most 200 rows per call.
      while (items.length < wanted) {
        const range = await this.data.history(items.length, Math.min(BROWSE_MAX_LIMIT, wanted - items.length), items.length === 0);
        if (items.length === 0) total = range.total ?? range.items.length;
        items.push(...range.items);
        if (range.items.length === 0) break;
      }
      this.items.set(items);
      this.total.set(total);
      requestAnimationFrame(() => {
        const active = document.activeElement as HTMLElement | null;
        if (active && active !== document.body && active.isConnected) return;
        const next = items[Math.min(this.lastLine, items.length - 1)];
        this.focus.focus((next ? this.focus.byKey(K + next.id, this.host) : undefined) ?? this.focus.focusables(this.host)[0]);
      });
    } catch (e) {
      // What is on screen stays; the next change tries again.
      console.error(e);
    }
  }

  protected async showMore() {
    if (this.loadingMore()) return;
    this.loadingMore.set(true);
    const from = this.items().length;
    try {
      const range = await this.data.history(from, STEP, false);
      this.items.update((items) => [...items, ...range.items]);
      // Nothing came back: the list is shorter than the count said.
      if (range.items.length === 0) this.total.set(from);
      const first = range.items[0];
      if (first) this.page.focus(K + first.id);
    } catch (e) {
      this.error.handleError(e, "Could not load more of the history");
    } finally {
      this.loadingMore.set(false);
    }
  }

  protected ask() {
    this.confirming.set(true);
    this.page.focus("hcno");
  }

  protected cancel() {
    this.confirming.set(false);
    this.page.focus("hclear");
  }

  protected async clear() {
    this.clearing.set(true);
    try {
      await this.data.clearHistory();
      this.items.set([]);
      this.total.set(0);
      this.confirming.set(false);
      // Continue on the home list is built from the history.
      this.library.historyRevision.update((revision) => revision + 1);
      this.page.focus("bk");
    } catch (e) {
      this.error.handleError(e, "Could not clear the history");
    } finally {
      this.clearing.set(false);
    }
  }

  protected noteLine(event: FocusEvent) {
    const key = (event.target as HTMLElement | null)?.closest<HTMLElement>("[data-f]")?.dataset["k"];
    if (!key?.startsWith(K)) return;
    const at = this.items().findIndex((item) => K + item.id === key);
    if (at >= 0) this.lastLine = at;
  }

  protected onKey(event: KeyboardEvent) {
    this.page.onKey(event, () => {
      if (this.confirming()) this.cancel();
      else this.page.back("/");
    });
  }
}
