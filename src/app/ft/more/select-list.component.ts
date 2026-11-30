import { ChangeDetectionStrategy, Component, computed, effect, inject, signal, untracked } from "@angular/core";
import { ActivatedRoute, Router } from "@angular/router";
import { ErrorService } from "../../error.service";
import { LatestGuard } from "../../home/search-pipeline";
import { BrowseSelection, CatalogService } from "../data/catalog.service";
import { FavoritesService } from "../data/favorites.service";
import { LibraryService } from "../data/library.service";
import { FiltersService } from "../filters/filters.service";
import { Item, KIND_WORD, MediaKind, isMediaKind } from "../models";
import { NowService } from "../now.service";
import { GroupComponent, LinesSkeletonComponent, NoticeComponent } from "../ui/blocks";
import { describe, tidyCategory } from "../ui/describe";
import { NavLineComponent } from "../ui/items";
import { BulkAction, confirmLabel, doneText, selectionQuestion, wholeListAllowed, wholeListQuestion } from "./bulk";
import { MoreDataService } from "./more-data.service";
import { useMorePage } from "./more-page";

/** How many items are fetched at a time. */
const STEP = 60;

interface Asked {
  action: BulkAction;
  /** Everything in the list, rather than what is ticked. */
  whole: boolean;
}

/**
 * Selection mode for a browse list: tick items, then hide them or add them
 * to the favourites in one go; or do the same to the whole list. Each asks
 * once, on the same line, with the count.
 */
@Component({
  selector: "ft-select-list",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GroupComponent, NavLineComponent, LinesSkeletonComponent, NoticeComponent],
  template: `
    <ft-group label="Select" [sub]="title()">
      <button ftNav k="bk" [meta]="total() == null ? '' : total()!.toLocaleString()" (click)="leave()">← Back to the list</button>
      @switch (status()) {
        @case ("loading") {
          <ft-lines-skeleton [count]="6" />
        }
        @case ("error") {
          <ft-notice message="This list could not be loaded." (retry)="load()" />
        }
        @default {
          @if (asked(); as asked) {
            <div class="ft-acts ft-acts-top" role="alert">
              <span class="ft-ask">{{ question() }}</span>
              <button type="button" data-f data-k="slyes" class="ft-act" [class.ft-act-warn]="asked.action !== 'favorite'" [class.ft-act-pri]="asked.action === 'favorite'" [attr.aria-disabled]="working() ? true : null" (click)="apply()">
                {{ working() ? "Working…" : confirmText() }}
              </button>
              <button type="button" data-f data-k="slno" class="ft-act" [attr.aria-disabled]="working() ? true : null" (click)="cancel()">Cancel</button>
            </div>
          } @else {
            <div class="ft-acts ft-acts-top">
              <span class="sl-count" role="status">{{ picked().size.toLocaleString() }} selected</span>
              <button type="button" data-f data-k="slhide" class="ft-act" [attr.aria-disabled]="picked().size ? null : true" (click)="ask('hide', false)">Hide</button>
              <button type="button" data-f data-k="slfav" class="ft-act" [attr.aria-disabled]="picked().size ? null : true" (click)="ask(favouriteAction(), false)">{{ favouriteLabel() }}</button>
              @if (items().length) {
                <button type="button" data-f data-k="slshown" class="ft-act" (click)="pickShown()">Select all shown</button>
              }
              @if (picked().size) {
                <button type="button" data-f data-k="slclear" class="ft-act" (click)="clearPicked()">Clear</button>
              }
            </div>
            @if (wholeList() && (total() ?? 0) > 0) {
              <div class="ft-acts ft-acts-small sl-whole">
                <span class="ft-help">Or the whole list at once:</span>
                <button type="button" data-f data-k="slallhide" class="ft-act" (click)="ask('hide', true)">Hide everything in it</button>
                <button type="button" data-f data-k="slallfav" class="ft-act" (click)="ask(favouriteAction(), true)">{{ favouriteLabel(true) }}</button>
              </div>
            }
          }
          @if (result()) {
            <p class="ft-fix" role="status">{{ result() }}</p>
          }
          @for (row of rows(); track row.item.id) {
            <button type="button" role="checkbox" class="ft-ln sl-line" [class.ft-gone]="row.hidden" data-f [attr.data-k]="'sl' + row.item.id" [attr.aria-checked]="row.picked" [attr.aria-disabled]="row.hidden ? true : null" (click)="toggle(row.item)">
              <span class="sl-box" aria-hidden="true"></span>
              <span class="ft-tx">
                <span class="ft-tt">{{ row.title }}</span>
                <span class="ft-r2">
                  @if (row.facts) {
                    <span class="ft-x">{{ row.facts }}</span>
                  }
                  @for (chip of row.chips; track chip) {
                    <span class="ft-q">{{ chip }}</span>
                  }
                </span>
              </span>
              <span class="ft-rt">
                <span class="ft-kd" [attr.data-kind]="row.marker"><i></i>{{ row.marker }}</span>
                @if (row.state) {
                  <span>{{ row.state }}</span>
                }
              </span>
            </button>
          } @empty {
            <p class="ft-fix">Nothing in this list.</p>
          }
          @if (items().length < (total() ?? 0)) {
            <button ftNav k="slmore" [meta]="((total() ?? 0) - items().length).toLocaleString() + ' more'" (click)="showMore()">{{ loadingMore() ? "Loading…" : "Show more" }}</button>
          }
        }
      }
    </ft-group>
  `,
  styles: `
    .sl-count {
      min-width: 6.5rem;
      color: var(--ft-ink);
      font-weight: 600;
      font-variant-numeric: tabular-nums;
    }
    .sl-whole {
      margin-bottom: 0.8rem;
    }
    .ft-act[aria-disabled="true"] {
      color: var(--ft-mut);
      text-decoration: none;
    }
    .sl-line + .sl-line {
      box-shadow: inset 0 1px 0 var(--ft-rule);
    }
    /* The tick box stands where a line has its artwork. */
    .sl-box {
      justify-self: center;
      width: 1.15rem;
      height: 1.15rem;
      border: 1px solid var(--ft-mut);
    }
    .sl-line[aria-checked="true"] .sl-box {
      border-color: var(--ft-accent);
      background: var(--ft-accent);
      box-shadow: inset 0 0 0 0.2rem var(--ft-page);
    }
    .sl-line[aria-checked="true"] {
      border-left-color: var(--ft-accent);
    }
    .sl-line[aria-disabled="true"] .sl-box {
      visibility: hidden;
    }
  `,
  host: { class: "block", "(keydown)": "page.onKey($event, back)" },
})
export class SelectListComponent {
  private route = inject(ActivatedRoute);
  private router = inject(Router);
  private catalog = inject(CatalogService);
  private data = inject(MoreDataService);
  private library = inject(LibraryService);
  private favorites = inject(FavoritesService);
  private filters = inject(FiltersService);
  private error = inject(ErrorService);
  private clock = inject(NowService);
  private guard = new LatestGuard();
  protected readonly page = useMorePage();

  private readonly kindParam = this.route.snapshot.paramMap.get("kind");
  protected readonly kind: MediaKind = isMediaKind(this.kindParam) ? this.kindParam : "live";
  private readonly catParam = this.route.snapshot.paramMap.get("cat") ?? "all";
  protected readonly selection: BrowseSelection = this.catParam === "fav" ? "fav" : Number.isInteger(Number(this.catParam)) && this.catParam !== "all" ? Number(this.catParam) : "*";

  protected readonly status = signal<"loading" | "ready" | "error">("loading");
  protected readonly items = signal<Item[]>([]);
  protected readonly total = signal<number | null>(null);
  protected readonly loadingMore = signal(false);
  /** The ticked items, by id. */
  protected readonly picked = signal<ReadonlyMap<number, Item>>(new Map());
  protected readonly asked = signal<Asked | null>(null);
  protected readonly working = signal(false);
  /** What the last action did, said above the list. */
  protected readonly result = signal("");

  protected readonly title = computed(() => {
    if (this.selection === "*") return `All ${KIND_WORD[this.kind]}`;
    if (this.selection === "fav") return this.kind === "live" ? "Favourites" : "My list";
    const name = this.catalog.categoryNames().get(this.selection);
    return tidyCategory(name) || name || "";
  });
  /** In the favourites the list action is taking things out of them. */
  protected readonly favouriteAction = computed<BulkAction>(() => (this.selection === "fav" ? "unfavorite" : "favorite"));
  /** Whether "everything in this list" can be offered (see wholeListAllowed). */
  protected readonly wholeList = computed(() => wholeListAllowed(this.selection, this.filters.itemFilters()));

  protected readonly rows = computed(() => {
    const picked = this.picked();
    const names = this.catalog.categoryNames();
    return this.items().map((item) => {
      const info = describe(item, item.event ? this.clock.now() : 0, names.get(item.group_id ?? -1));
      const hidden = this.library.isHidden(item);
      return {
        item,
        title: info.title,
        facts: [info.status?.text, ...info.facts].filter(Boolean).join(" · "),
        chips: info.chips,
        marker: info.marker,
        state: hidden ? "Hidden" : this.favorites.isFavorite(item) ? (this.kind === "live" ? "Favourite" : "On My list") : "",
        hidden,
        picked: picked.has(item.id!),
      };
    });
  });

  protected readonly question = computed(() => {
    const asked = this.asked();
    if (!asked) return "";
    return asked.whole ? wholeListQuestion(asked.action, this.total() ?? 0, this.kind, this.title()) : selectionQuestion(asked.action, this.picked().size, this.kind);
  });
  protected readonly confirmText = computed(() => {
    const asked = this.asked();
    return asked ? confirmLabel(asked.action, this.picked().size, this.kind, asked.whole) : "";
  });

  /** Escape: take back the question, then the ticks, then leave. */
  protected readonly back = () => {
    if (this.asked()) this.cancel();
    else if (this.picked().size) this.clearPicked();
    else this.leave();
  };

  constructor() {
    // The same list the browse page shows: it restarts when the narrowing changes.
    effect(() => {
      this.filters.key();
      untracked(() => {
        this.picked.set(new Map());
        this.asked.set(null);
        this.load();
      });
    });
  }

  protected favouriteLabel(whole = false): string {
    const list = this.kind === "live" ? "favourites" : "My list";
    if (this.favouriteAction() === "unfavorite") return whole ? `Remove everything from ${list}` : `Remove from ${list}`;
    return whole ? `Add everything to ${list}` : `Add to ${list}`;
  }

  protected async load() {
    const token = this.guard.next();
    this.status.set("loading");
    try {
      const range = await this.catalog.browseRange(this.kind, this.selection, 0, STEP, true, this.filters.itemFilters());
      if (!this.guard.isCurrent(token)) return;
      this.items.set(range.items);
      this.total.set(range.total ?? range.items.length);
      this.status.set("ready");
    } catch (e) {
      console.error(e);
      if (this.guard.isCurrent(token)) this.status.set("error");
    }
  }

  protected async showMore() {
    if (this.loadingMore()) return;
    this.loadingMore.set(true);
    const from = this.items().length;
    try {
      const range = await this.catalog.browseRange(this.kind, this.selection, from, STEP, false, this.filters.itemFilters());
      this.items.update((items) => [...items, ...range.items]);
      if (range.items.length === 0) this.total.set(from);
      const first = range.items[0];
      if (first) this.page.focus("sl" + first.id);
    } catch (e) {
      this.error.handleError(e, "Could not load more of the list");
    } finally {
      this.loadingMore.set(false);
    }
  }

  protected toggle(item: Item) {
    if (item.id == null || this.library.isHidden(item)) return;
    const next = new Map(this.picked());
    if (next.has(item.id)) next.delete(item.id);
    else next.set(item.id, item);
    this.picked.set(next);
    this.result.set("");
  }

  protected pickShown() {
    const next = new Map(this.picked());
    for (const item of this.items()) if (item.id != null && !this.library.isHidden(item)) next.set(item.id, item);
    this.picked.set(next);
  }

  protected clearPicked() {
    this.picked.set(new Map());
    this.page.focus("slshown");
  }

  protected ask(action: BulkAction, whole: boolean) {
    if (!whole && this.picked().size === 0) return;
    this.result.set("");
    this.asked.set({ action, whole });
    // On the safe answer.
    this.page.focus("slno");
  }

  protected cancel() {
    if (this.working()) return;
    const asked = this.asked();
    this.asked.set(null);
    this.page.focus(asked?.whole ? (asked.action === "hide" ? "slallhide" : "slallfav") : asked?.action === "hide" ? "slhide" : "slfav");
  }

  protected async apply() {
    const asked = this.asked();
    if (!asked || this.working()) return;
    this.working.set(true);
    try {
      if (asked.whole) await this.applyToWholeList(asked.action);
      else await this.applyToPicked(asked.action);
    } finally {
      this.working.set(false);
      this.asked.set(null);
      this.page.focus("bk");
    }
  }

  /** One backend command for the whole list (`bulk_update`). */
  private async applyToWholeList(action: BulkAction) {
    const total = this.total() ?? 0;
    try {
      await this.data.bulkUpdate(this.kind, this.selection, action);
      this.picked.set(new Map());
      await this.load();
      this.result.set(doneText(action, total, 0, this.kind));
    } catch (e) {
      this.error.handleError(e, "The list could not be changed");
    }
  }

  /**
   * The ticked items, one after the other: `bulk_update` cannot name single
   * items. A hidden item stays on the page, marked, like everywhere else.
   */
  private async applyToPicked(action: BulkAction) {
    let done = 0;
    let failed = 0;
    for (const item of this.picked().values()) {
      if (action === "hide") {
        await this.library.setHidden(item, true);
        if (this.library.isHidden(item)) done++;
        else failed++;
        continue;
      }
      const want = action === "favorite";
      if (this.favorites.isFavorite(item) !== want) await this.favorites.toggle(item);
      if (this.favorites.isFavorite(item) === want) done++;
      else failed++;
    }
    this.picked.set(new Map());
    this.result.set(doneText(action, done, failed, this.kind));
  }

  protected leave() {
    const tree = this.router.parseUrl(this.router.url);
    const path = `/browse/${this.kind}/${this.catParam}`;
    const query = tree.queryParamMap.keys.map((key) => `${key}=${encodeURIComponent(tree.queryParamMap.get(key) ?? "")}`).join("&");
    this.page.back(query ? `${path}?${query}` : path);
  }
}
