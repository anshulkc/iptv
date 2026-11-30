import { ChangeDetectionStrategy, Component, DestroyRef, computed, effect, inject, signal } from "@angular/core";
import { toSignal } from "@angular/core/rxjs-interop";
import { ActivatedRoute, Router } from "@angular/router";
import { map } from "rxjs";
import { BrowseSelection, CatalogService, Category, EventFamily } from "../data/catalog.service";
import { Item, KIND_LABEL, KIND_WORD, MediaKind, isMediaKind } from "../models";
import { GroupComponent, LinesSkeletonComponent, NoticeComponent } from "../ui/blocks";
import { NavLineComponent } from "../ui/items";
import { familyLabel } from "../ui/describe";
import { ViewPrefsService } from "../view-prefs.service";
import { FiltersService } from "../filters/filters.service";
import { RangeLoader, VirtualCollectionComponent } from "../ui/virtual-collection.component";

/** Path segment for "everything of this kind" and for the favourites. */
const ALL = "all";
const FAVOURITES = "fav";

function kindOfRoute(route: ActivatedRoute): MediaKind {
  const kind = route.snapshot.paramMap.get("kind");
  return isMediaKind(kind) ? kind : "live";
}

/** Browsing, step one: the categories of a kind, each a plain line with its count. */
@Component({
  selector: "ft-browse-categories",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GroupComponent, NavLineComponent, LinesSkeletonComponent, NoticeComponent],
  template: `
    <ft-group [label]="label">
      <button ftNav k="bk" (click)="up()">← Back to your things</button>
      <button ftNav k="call" [name]="true" [meta]="total()" (click)="open('all')">All {{ word }}</button>
      <button ftNav k="cfav" [name]="true" (click)="open('fav')">{{ kind === "live" ? "Favourites" : "My list" }}</button>
      @switch (status()) {
        @case ("loading") {
          <ft-lines-skeleton [count]="6" />
        }
        @case ("error") {
          <ft-notice message="The categories could not be loaded." (retry)="load()" />
        }
        @default {
          @for (category of categories(); track category.id) {
            <button ftNav [k]="'bc' + category.id" [name]="true" [meta]="category.count?.toLocaleString() ?? ''" (click)="open(category.id)">
              {{ category.name }}
            </button>
          }
        }
      }
    </ft-group>
  `,
  host: { class: "block" },
})
export class BrowseCategoriesComponent {
  private route = inject(ActivatedRoute);
  private router = inject(Router);
  private catalog = inject(CatalogService);

  protected readonly kind = kindOfRoute(this.route);
  protected readonly label = KIND_LABEL[this.kind];
  protected readonly word = KIND_WORD[this.kind];
  protected readonly categories = signal<Category[]>([]);
  protected readonly status = signal<"loading" | "ready" | "error">("loading");
  protected readonly total = signal("");

  constructor() {
    this.load();
    this.catalog.total(this.kind).then(
      (total) => this.total.set(total.toLocaleString()),
      (e) => console.error(e),
    );
  }

  protected async load() {
    this.status.set("loading");
    try {
      this.categories.set(await this.catalog.categories(this.kind));
      this.status.set("ready");
    } catch (e) {
      console.error(e);
      this.status.set("error");
    }
  }

  protected up() {
    this.router.navigateByUrl("/");
  }

  protected open(category: number | "all" | "fav") {
    this.router.navigateByUrl(`/browse/${this.kind}/${category}`);
  }
}

/** Browsing, step two: one category's items, in the same line format, as a windowed list. */
@Component({
  selector: "ft-browse-items",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GroupComponent, NavLineComponent, VirtualCollectionComponent],
  template: `
    <ft-group [label]="title()">
      <button ftNav k="bk" [meta]="countLine()" (click)="up()">← {{ kindLabel }}</button>
      <ft-virtual-collection [load]="loader()" [layout]="layout()" k="b" (totalChange)="total.set($event)">
        <p empty class="ft-fix">
          @if (selection() === "fav") {
            Nothing here yet. Open an item's menu and add it.
          } @else {
            {{ narrowed() ? "Nothing matches these filters." : "Nothing in this category." }}
          }
        </p>
      </ft-virtual-collection>
    </ft-group>
  `,
  host: { class: "block" },
})
export class BrowseItemsComponent {
  private route = inject(ActivatedRoute);
  private router = inject(Router);
  private catalog = inject(CatalogService);

  protected readonly prefs = inject(ViewPrefsService);
  private filters = inject(FiltersService);

  protected readonly kind = kindOfRoute(this.route);
  protected readonly kindLabel = KIND_LABEL[this.kind];
  /** Channels are always lines; films and series follow the remembered choice. */
  protected readonly layout = computed(() => (this.kind === "live" ? "lines" : this.prefs.titleLayout()));
  private readonly param = toSignal(this.route.paramMap.pipe(map((params) => params.get("cat"))), {
    initialValue: this.route.snapshot.paramMap.get("cat"),
  });
  protected readonly selection = computed<BrowseSelection>(() => {
    const param = this.param();
    if (param === FAVOURITES) return "fav";
    const id = Number(param);
    return param && param !== ALL && Number.isInteger(id) ? id : "*";
  });
  /** A new selection gives a new loader, which restarts the list. */
  protected readonly loader = computed<RangeLoader>(() => {
    const selection = this.selection();
    const filters = this.filters.itemFilters();
    return (offset, limit, includeTotal) => this.catalog.browseRange(this.kind, selection, offset, limit, includeTotal, filters);
  });
  private readonly categories = signal<Category[]>([]);
  protected readonly total = signal<number | null>(null);
  protected readonly narrowed = computed(() => this.filters.narrowed());
  protected readonly title = computed(() => {
    const selection = this.selection();
    if (selection === "*") return `All ${KIND_WORD[this.kind]}`;
    if (selection === "fav") return this.kind === "live" ? "Favourites" : "My list";
    return this.categories().find((c) => c.id === selection)?.name ?? "";
  });
  protected readonly countLine = computed(() => {
    const total = this.total();
    return total === null ? "" : total.toLocaleString();
  });

  constructor() {
    this.catalog.categories(this.kind).then(
      (categories) => this.categories.set(categories),
      (e) => console.error(e),
    );
    // Posters need a wider column while this page shows them.
    effect(() => this.prefs.wide.set(this.layout() === "posters"));
    inject(DestroyRef).onDestroy(() => this.prefs.wide.set(false));
  }

  protected up() {
    this.router.navigateByUrl(`/browse/${this.kind}`);
  }
}

/**
 * What the user has hidden, of any kind, in the same line format. Unhide
 * from an item's menu.
 */
@Component({
  selector: "ft-hidden-list",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GroupComponent, NavLineComponent, VirtualCollectionComponent],
  template: `
    <ft-group label="Hidden">
      <button ftNav k="bk" [meta]="total() == null ? '' : total()!.toLocaleString()" (click)="up()">← Back</button>
      <ft-virtual-collection [load]="loader" layout="lines" k="h" (totalChange)="total.set($event)">
        <p empty class="ft-fix">Nothing is hidden. Hide an item from its menu and it stays out of lists and search.</p>
      </ft-virtual-collection>
    </ft-group>
  `,
  host: { class: "block" },
})
export class HiddenListComponent {
  private router = inject(Router);
  private catalog = inject(CatalogService);
  protected readonly total = signal<number | null>(null);
  /** Hidden lists are short: fetched once, then served from memory. */
  private all: Promise<Item[]> | undefined;
  protected readonly loader: RangeLoader = async (offset, limit) => {
    const all = await (this.all ??= this.catalog.hiddenItems().then((items) => items.map((item) => ({ ...item, hidden: true }))));
    return { items: all.slice(offset, offset + limit), total: all.length };
  };

  protected up() {
    this.router.navigateByUrl("/");
  }
}

/** How many family chips are offered before "More…". */
const FAMILY_CHOICES = 6;

/**
 * Every event on air or starting soon, in the backend's order (the user's
 * teams, families and countries first), with the busiest families as chips.
 */
@Component({
  selector: "ft-events-list",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GroupComponent, NavLineComponent, VirtualCollectionComponent],
  template: `
    <ft-group label="Live and soon" [sub]="total() == null ? '' : total()!.toLocaleString() + ' events'">
      <button ftNav k="bk" (click)="up()">← Back</button>
      @if (families().length) {
        <div class="ft-nar ft-nar-top">
          @for (chip of families(); track chip.name) {
            <button type="button" data-f [attr.data-k]="'ef' + chip.name" class="ft-fc" [attr.aria-pressed]="chip.name === family()" (click)="choose(chip.name)">
              {{ chip.label }}
            </button>
          }
        </div>
      }
      <ft-virtual-collection [load]="loader()" layout="lines" k="v" (totalChange)="total.set($event)">
        <p empty class="ft-fix">Nothing is on or starting soon{{ family() ? " in this family" : "" }}.</p>
      </ft-virtual-collection>
    </ft-group>
  `,
  host: { class: "block" },
})
export class EventsListComponent {
  private route = inject(ActivatedRoute);
  private router = inject(Router);
  private catalog = inject(CatalogService);
  protected readonly total = signal<number | null>(null);
  /** The chosen family, in the provider's spelling; kept in the address. */
  protected readonly family = toSignal(this.route.queryParamMap.pipe(map((params) => params.get("f"))), {
    initialValue: this.route.snapshot.queryParamMap.get("f"),
  });
  private readonly known = signal<EventFamily[]>([]);
  /** The chosen family first, then the busiest. */
  protected readonly families = computed(() => {
    const chosen = this.family();
    const busiest = [...this.known()].sort((a, b) => b.live + b.upcoming - (a.live + a.upcoming));
    const names = [...(chosen ? [chosen] : []), ...busiest.map((f) => f.name).filter((name) => name !== chosen)].slice(0, FAMILY_CHOICES);
    return names.map((name) => ({ name, label: familyLabel(name) }));
  });
  protected readonly loader = computed<RangeLoader>(() => {
    const family = this.family();
    return async (offset, limit) => {
      const page = await this.catalog.events(offset, limit, { family });
      // Families are counted before the family filter, so the chips stay put.
      if (offset === 0) this.known.set(page.families);
      return { items: page.items, total: page.total };
    };
  });

  protected choose(family: string) {
    this.router.navigate([], { relativeTo: this.route, queryParams: { f: family === this.family() ? null : family }, replaceUrl: true });
  }

  protected up() {
    this.router.navigateByUrl("/");
  }
}

