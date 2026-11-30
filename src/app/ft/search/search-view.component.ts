import { ChangeDetectionStrategy, Component, DestroyRef, computed, effect, inject, output, signal, untracked } from "@angular/core";
import { CatalogService } from "../data/catalog.service";
import { FT_OPTIONS } from "../ft-options";
import { CategoryMatch, Item, KIND_LABEL, KIND_WORD, MEDIA_KINDS, MediaKind, kindOf } from "../models";
import { CollectionComponent, GroupComponent, LinesSkeletonComponent, NoticeComponent } from "../ui/blocks";
import { HlComponent } from "../ui/hl.component";
import { LineComponent, NavLineComponent } from "../ui/items";
import { ViewPrefsService } from "../view-prefs.service";
import { FiltersService } from "../filters/filters.service";
import { RangeLoader, VirtualCollectionComponent } from "../ui/virtual-collection.component";
import { SearchService } from "./search.service";

interface GroupView {
  kind: MediaKind;
  label: string;
  total: number;
  /** Items shown in the grouped view (the top result is not repeated). */
  items: Item[];
  /** Text of the line that shows the whole group, or "" when it all fits. */
  more: string;
}

/** The search results: they take the place of the list while a query is typed. */
@Component({
  selector: "ft-search-view",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [
    GroupComponent,
    CollectionComponent,
    LinesSkeletonComponent,
    NoticeComponent,
    HlComponent,
    LineComponent,
    NavLineComponent,
    VirtualCollectionComponent,
  ],
  templateUrl: "./search-view.component.html",
  host: { class: "block" },
})
export class SearchViewComponent {
  protected search = inject(SearchService);
  protected prefs = inject(ViewPrefsService);
  protected filters = inject(FiltersService);
  private catalog = inject(CatalogService);
  /** Leave search for a place in the browse tree (a path). */
  readonly goTo = output<string>();

  protected readonly kinds = MEDIA_KINDS;
  protected readonly labels = KIND_LABEL;
  protected readonly words = KIND_WORD;

  readonly result = this.search.result;
  readonly totalAll = computed(() => {
    const result = this.result();
    return result ? MEDIA_KINDS.reduce((sum, kind) => sum + result.groups[kind].total, 0) : 0;
  });
  readonly nothingFound = computed(() => {
    const result = this.result();
    return !!result && this.totalAll() === 0 && result.categories.length === 0;
  });
  readonly typed = computed(() => this.search.query().trim());

  /** Groups of the "all" view: the kind of the top result first, empty kinds left out. */
  readonly groups = computed<GroupView[]>(() => {
    const result = this.result();
    if (!result) return [];
    const top = result.top;
    const topKind = top ? kindOf(top) : undefined;
    return MEDIA_KINDS.map((kind): GroupView => {
      const group = result.groups[kind];
      const rest = group.items.filter((item) => item.id !== top?.id);
      const items = rest.slice(0, kind === "live" ? FT_OPTIONS.searchGroupSize + 1 : FT_OPTIONS.searchGroupSize);
      const hidden = group.total - items.length - (top && kindOf(top) === kind ? 1 : 0);
      return {
        kind,
        label: kind === "live" ? "Live and events" : KIND_LABEL[kind],
        total: group.total,
        items,
        more: hidden > 0 ? `All ${group.total.toLocaleString()} in ${kind === "live" ? "Live" : KIND_LABEL[kind]}` : "",
      };
    })
      .filter((group) => group.items.length > 0)
      .sort((a, b) => Number(b.kind === topKind) - Number(a.kind === topKind));
  });

  /** Changes only when the query or the kind does, so the list is not restarted needlessly. */
  private readonly scopedKey = computed(() => {
    const kind = this.search.scope();
    const requested = this.result()?.requested;
    return kind && requested ? `${kind}\n${requested}\n${this.filters.key()}` : null;
  });
  /** Fetches ranges of the results of one kind: the whole list, however long. */
  protected readonly scopedLoader = computed<RangeLoader | null>(() => {
    const key = this.scopedKey();
    if (!key) return null;
    const [kind, requested] = key.split("\n") as [MediaKind, string];
    const filters = untracked(() => this.filters.itemFilters());
    return (offset, limit, includeTotal) => this.catalog.searchRange(requested, kind, offset, limit, includeTotal, filters);
  });
  /** Channels are always lines; films and series follow the remembered choice. */
  protected readonly scopedLayout = computed(() =>
    this.search.scope() && this.search.scope() !== "live" ? this.prefs.titleLayout() : "lines",
  );

  constructor() {
    // Posters need a wider column while the results show them.
    effect(() => this.prefs.wide.set(!!this.search.scope() && this.scopedLayout() === "posters"));
    inject(DestroyRef).onDestroy(() => this.prefs.wide.set(false));
  }

  /** How many the scoped list holds, once it has said so (narrowing changes it). */
  protected readonly listed = signal<number | null>(null);
  protected readonly scopedTotal = computed(() => {
    const kind = this.search.scope();
    const result = this.result();
    return kind && result ? result.groups[kind].total : 0;
  });
  protected readonly scopedCount = computed(() => (this.listed() ?? this.scopedTotal()).toLocaleString());

  protected topMeta(top: Item): string {
    return kindOf(top) === "live" ? "Enter to watch" : "Enter to open";
  }

  protected openCategory(category: CategoryMatch) {
    this.goTo.emit(`/browse/${category.kind ?? "live"}/${category.id}`);
  }

  protected categoryCount(category: CategoryMatch): string {
    return category.count == null ? "" : category.count.toLocaleString();
  }
}
