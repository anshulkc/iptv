import {
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  OnDestroy,
  computed,
  effect,
  inject,
  signal,
  untracked,
  viewChild,
} from "@angular/core";
import { toSignal } from "@angular/core/rxjs-interop";
import { ActivatedRoute, Router } from "@angular/router";
import { map } from "rxjs";
import { LatestGuard } from "../../home/search-pipeline";
import { Channel } from "../../models/channel";
import { BrowseSelection, CatalogService, Category, PAGE_SIZE } from "../data/catalog.service";
import { FT_OPTIONS } from "../ft-options";
import { MediaKind } from "../models";
import { CollectionComponent, CollectionSkeletonComponent, NoticeComponent, SectionComponent } from "../ui/blocks";
import { BrowseStateService, parseSelection } from "./browse-state.service";

const ALL_LABEL: Record<MediaKind, string> = {
  live: "All channels",
  movie: "All movies",
  series: "All series",
};

/** Live, Movies and Series: the category list on the left, the list on the right. */
@Component({
  selector: "ft-browse-view",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [SectionComponent, CollectionComponent, CollectionSkeletonComponent, NoticeComponent],
  templateUrl: "./browse-view.component.html",
  host: { class: "flex min-w-0 flex-1" },
})
export class BrowseViewComponent implements OnDestroy {
  private route = inject(ActivatedRoute);
  private router = inject(Router);
  private catalog = inject(CatalogService);
  private remembered = inject(BrowseStateService);
  private guard = new LatestGuard();
  private observer?: IntersectionObserver;

  private readonly content = viewChild.required<ElementRef<HTMLElement>>("content");
  private readonly sentinel = viewChild<ElementRef<HTMLElement>>("sentinel");

  readonly kind = this.route.snapshot.data["kind"] as MediaKind;
  protected readonly allLabel = ALL_LABEL[this.kind];
  protected readonly layout = FT_OPTIONS.layouts.list[this.kind];

  private readonly param = toSignal(this.route.queryParamMap.pipe(map((params) => params.get("cat"))), {
    initialValue: this.route.snapshot.queryParamMap.get("cat"),
  });
  /** What the list shows: from the URL, else where this section was left. */
  readonly selection = computed<BrowseSelection>(
    () => parseSelection(this.param()) ?? this.remembered.get(this.kind),
  );

  protected readonly categories = signal<Category[]>([]);
  protected readonly categoriesFailed = signal(false);
  protected readonly items = signal<Channel[]>([]);
  protected readonly status = signal<"loading" | "ready" | "error">("loading");
  protected readonly loadingMore = signal(false);
  private page = 1;
  private reachedEnd = false;

  protected readonly total = computed(() => {
    const counts = this.categories().map((c) => c.count);
    return counts.length && counts.every((n) => n != null) ? counts.reduce((a, b) => a! + b!, 0) : null;
  });
  protected readonly title = computed(() => {
    const selection = this.selection();
    if (selection === "*") return this.allLabel;
    if (selection === "fav") return "Favourites";
    return this.categories().find((c) => c.id === selection)?.name ?? "";
  });
  /** "58 channels", "36+ titles": the best count known for the current list. */
  protected readonly countLine = computed(() => {
    const selection = this.selection();
    const word = this.kind === "live" ? "channel" : "title";
    const known =
      selection === "*"
        ? this.total()
        : selection === "fav"
          ? null
          : (this.categories().find((c) => c.id === selection)?.count ?? null);
    if (known != null) return `${known} ${word}${known === 1 ? "" : "s"}`;
    if (this.status() !== "ready") return "";
    const shown = this.items().length;
    const more = !this.reachedEndSignal();
    return `${shown}${more ? "+" : ""} ${word}${shown === 1 && !more ? "" : "s"}`;
  });
  private readonly reachedEndSignal = signal(false);

  constructor() {
    this.loadCategories();
    effect(() => {
      const selection = this.selection();
      untracked(() => {
        this.remembered.set(this.kind, selection);
        this.loadFirstPage(selection);
      });
    });
    // Page on scroll: the marker after the list coming near the visible part.
    effect(() => {
      const marker = this.sentinel()?.nativeElement;
      this.observer?.disconnect();
      if (!marker) return;
      this.observer = new IntersectionObserver(
        (entries) => {
          if (entries.some((entry) => entry.isIntersecting)) this.loadMore();
        },
        { root: this.content().nativeElement, rootMargin: "0px 0px 600px 0px" },
      );
      this.observer.observe(marker);
    });
  }

  ngOnDestroy() {
    this.observer?.disconnect();
  }

  protected async loadCategories() {
    this.categoriesFailed.set(false);
    try {
      this.categories.set(await this.catalog.categories(this.kind));
    } catch (e) {
      console.error(e);
      this.categoriesFailed.set(true);
    }
  }

  protected retry() {
    this.loadFirstPage(this.selection());
  }

  private async loadFirstPage(selection: BrowseSelection) {
    const token = this.guard.next();
    this.status.set("loading");
    this.loadingMore.set(false);
    try {
      const items = await this.catalog.browsePage(this.kind, selection, 1);
      if (!this.guard.isCurrent(token)) return;
      this.page = 1;
      this.setEnd(items.length < PAGE_SIZE);
      this.items.set(items);
      this.status.set("ready");
      this.content().nativeElement.scrollTop = 0;
    } catch (e) {
      if (!this.guard.isCurrent(token)) return;
      console.error(e);
      this.status.set("error");
    }
  }

  protected async loadMore() {
    if (this.status() !== "ready" || this.reachedEnd || this.loadingMore()) return;
    const token = this.guard.next();
    this.loadingMore.set(true);
    try {
      const items = await this.catalog.browsePage(this.kind, this.selection(), this.page + 1);
      if (!this.guard.isCurrent(token)) return;
      this.page++;
      this.setEnd(items.length < PAGE_SIZE);
      this.items.update((current) => [...current, ...items]);
    } catch (e) {
      console.error(e);
    } finally {
      if (this.guard.isCurrent(token)) {
        this.loadingMore.set(false);
        this.recheck();
      }
    }
  }

  private setEnd(end: boolean) {
    this.reachedEnd = end;
    this.reachedEndSignal.set(end);
  }

  /** An observer only reports changes; ask again once the new rows are laid out. */
  private recheck() {
    requestAnimationFrame(() => {
      const marker = this.sentinel()?.nativeElement;
      if (!marker || !this.observer) return;
      this.observer.unobserve(marker);
      this.observer.observe(marker);
    });
  }

  protected select(selection: BrowseSelection) {
    if (selection === this.selection()) return;
    this.router.navigate([], {
      relativeTo: this.route,
      queryParams: { cat: selection === "*" ? null : selection },
      replaceUrl: true,
    });
  }

  /** Keyboard focus on a category switches the list at once (see FT_OPTIONS). */
  protected onCategoryFocus(selection: BrowseSelection) {
    if (FT_OPTIONS.categoryFocusSwitchesList && document.body.dataset["kbd"]) this.select(selection);
  }

  protected readonly hasMore = computed(() => this.status() === "ready" && !this.reachedEndSignal());
}
