import { ScrollingModule } from "@angular/cdk/scrolling";
import { ChangeDetectionStrategy, Component, computed, effect, inject, signal, untracked } from "@angular/core";
import { toSignal } from "@angular/core/rxjs-interop";
import { ActivatedRoute, Router } from "@angular/router";
import { map } from "rxjs";
import { BrowseSelection, CatalogService, Category } from "../data/catalog.service";
import { FT_OPTIONS } from "../ft-options";
import { MediaKind } from "../models";
import { SectionComponent } from "../ui/blocks";
import { RangeLoader, VirtualCollectionComponent } from "../ui/virtual-collection.component";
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
  imports: [ScrollingModule, SectionComponent, VirtualCollectionComponent],
  templateUrl: "./browse-view.component.html",
  host: { class: "flex min-w-0 flex-1" },
})
export class BrowseViewComponent {
  private route = inject(ActivatedRoute);
  private router = inject(Router);
  private catalog = inject(CatalogService);
  private remembered = inject(BrowseStateService);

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
  /** Fetches ranges of the current list. A new selection gives a new loader, which restarts the list. */
  protected readonly loader = computed<RangeLoader>(() => {
    const selection = this.selection();
    return (offset, limit, includeTotal) =>
      this.catalog.browseRange(this.kind, selection, offset, limit, includeTotal);
  });

  protected readonly categories = signal<Category[]>([]);
  protected readonly categoriesFailed = signal(false);
  /** Size of the list on screen, from the backend. Null until it has answered. */
  protected readonly total = signal<number | null>(null);
  /** Size of "All", remembered from when it was last shown. */
  protected readonly allCount = signal<number | null>(null);

  protected readonly title = computed(() => {
    const selection = this.selection();
    if (selection === "*") return this.allLabel;
    if (selection === "fav") return "Favourites";
    return this.categories().find((c) => c.id === selection)?.name ?? "";
  });
  /** "58 channels", "1,204 titles". */
  protected readonly countLine = computed(() => {
    const total = this.total();
    if (total === null) return "";
    const word = this.kind === "live" ? "channel" : "title";
    return `${total.toLocaleString()} ${word}${total === 1 ? "" : "s"}`;
  });

  constructor() {
    this.loadCategories();
    effect(() => {
      const selection = this.selection();
      untracked(() => {
        this.remembered.set(this.kind, selection);
        this.total.set(null);
      });
    });
    effect(() => {
      const total = this.total();
      if (total !== null && untracked(this.selection) === "*") this.allCount.set(total);
    });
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

  protected select(selection: BrowseSelection) {
    if (selection === this.selection()) return;
    // Remembered first: with no ?cat= in the URL, the remembered one is what shows.
    this.remembered.set(this.kind, selection);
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
}
