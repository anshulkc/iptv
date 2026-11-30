import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, computed, effect, inject, signal, untracked, viewChild } from "@angular/core";
import { toSignal } from "@angular/core/rxjs-interop";
import { ActivatedRoute, Router } from "@angular/router";
import { map } from "rxjs";
import { BrowseSelection, CatalogService, Category, EventFamily, LetterOffset } from "../data/catalog.service";
import { Item, KIND_LABEL, KIND_WORD, MediaKind, isMediaKind } from "../models";
import { GroupComponent, LinesSkeletonComponent, NoticeComponent } from "../ui/blocks";
import { NavLineComponent } from "../ui/items";
import { LivePrefsService } from "../data/live-prefs.service";
import { FocusService } from "../focus/focus.service";
import { familyLabel, tidyCategory } from "../ui/describe";
import { PickerComponent, PickerOption } from "../ui/picker";
import { CustomListsService } from "../custom/custom-lists.service";
import { ViewPrefsService } from "../view-prefs.service";
import { FiltersService } from "../filters/filters.service";
import { RangeLoader, VirtualCollectionComponent } from "../ui/virtual-collection.component";

/** Path segment for "everything of this kind" and for the favourites. */
const ALL = "all";
const FAVOURITES = "fav";

function kindFromParam(kind: string | null): MediaKind {
  return isMediaKind(kind) ? kind : "live";
}

function kindOfRoute(route: ActivatedRoute): MediaKind {
  const kind = route.snapshot.paramMap.get("kind");
  return isMediaKind(kind) ? kind : "live";
}

/** The region a provider files a category under: "AM | USA | NBA" is USA, "US | SPORTS" is US. */
export function regionOf(name: string): string {
  const parts = name
    .split("|")
    .map((part) => part.trim())
    .filter(Boolean);
  if (parts.length >= 3) return parts[1];
  return parts.length === 2 ? parts[0] : "";
}

/** The name without the region it is grouped under. */
function withoutRegion(name: string): string {
  const parts = name.split("|").map((part) => part.trim());
  return parts.length >= 2 ? parts.slice(parts.length >= 3 ? 2 : 1).join(" | ") : name;
}

interface CategoryGroup {
  region: string;
  label: string;
  categories: { id: number; label: string; count: string }[];
}

/**
 * Browsing, step one: the categories of a kind. There can be hundreds, so
 * the list starts with a field to type in and is grouped by the region in
 * the provider's names, the user's countries first.
 */
@Component({
  selector: "ft-browse-categories",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GroupComponent, NavLineComponent, LinesSkeletonComponent, NoticeComponent],
  template: `
    <ft-group [label]="label" [sub]="shownCount()">
      <button ftNav k="bk" (click)="up()">← Back to your things</button>
      <input
        #field
        class="ft-field ft-field-list"
        data-f
        data-k="catq"
        type="text"
        autocomplete="off"
        spellcheck="false"
        placeholder="Type to find a category"
        aria-label="Find a category"
        (input)="query.set(field.value)"
        (keydown)="onFieldKey($event)"
      />
      @if (!query().trim()) {
        <button ftNav k="call" [name]="true" [meta]="total()" (click)="open('all')">All {{ word }}</button>
        <button ftNav k="cfav" [name]="true" (click)="open('fav')">{{ kind === "live" ? "Favourites" : "My list" }}</button>
      }
    </ft-group>
    @switch (status()) {
      @case ("loading") {
        <ft-group label=""><ft-lines-skeleton [count]="6" /></ft-group>
      }
      @case ("error") {
        <ft-notice message="The categories could not be loaded." (retry)="load()" />
      }
      @default {
        @for (group of groups(); track group.region) {
          <ft-group [label]="group.label" [sub]="group.categories.length > 1 ? group.categories.length + ' categories' : ''">
            @for (category of group.categories; track category.id) {
              <button ftNav [k]="'bc' + category.id" [name]="true" [meta]="category.count" (click)="open(category.id)">{{ category.label }}</button>
            }
          </ft-group>
        } @empty {
          <p class="ft-fix">No category matches “{{ query().trim() }}”.</p>
        }
      }
    }
  `,
  host: { class: "block" },
})
export class BrowseCategoriesComponent {
  private route = inject(ActivatedRoute);
  private router = inject(Router);
  private catalog = inject(CatalogService);
  private livePrefs = inject(LivePrefsService);
  private focus = inject(FocusService);

  protected readonly kind = kindOfRoute(this.route);
  protected readonly label = KIND_LABEL[this.kind];
  protected readonly word = KIND_WORD[this.kind];
  protected readonly categories = signal<Category[]>([]);
  protected readonly status = signal<"loading" | "ready" | "error">("loading");
  protected readonly total = signal("");
  protected readonly query = signal("");

  private readonly matching = computed(() => {
    const words = this.query().toLowerCase().split(/\s+/).filter(Boolean);
    return this.categories().filter((category) => {
      const name = category.name.toLowerCase();
      return words.every((word) => name.includes(word));
    });
  });
  protected readonly shownCount = computed(() => {
    const all = this.categories().length;
    const shown = this.matching().length;
    if (!all) return "";
    return shown === all ? `${all} categories` : `${shown} of ${all}`;
  });
  /** By region; the user's countries first, then the regions with most in them. */
  protected readonly groups = computed<CategoryGroup[]>(() => {
    const mine = this.livePrefs.preferences().preferred_prefixes.map((prefix) => prefix.toUpperCase());
    const byRegion = new Map<string, Category[]>();
    for (const category of this.matching()) {
      const region = regionOf(category.name);
      byRegion.set(region, [...(byRegion.get(region) ?? []), category]);
    }
    const preferred = (region: string) => {
      const upper = region.toUpperCase();
      return upper !== "" && mine.some((prefix) => upper === prefix || upper.startsWith(prefix));
    };
    return [...byRegion.entries()]
      .sort(([a, listA], [b, listB]) => Number(preferred(b)) - Number(preferred(a)) || Number(a === "") - Number(b === "") || listB.length - listA.length)
      .map(([region, list]) => ({
        region,
        label: region || "Other",
        categories: list.map((category) => ({
          id: category.id,
          label: tidyCategory(region ? withoutRegion(category.name) : category.name),
          count: category.count?.toLocaleString() ?? "",
        })),
      }));
  });

  constructor() {
    this.livePrefs.load();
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

  /** The shell leaves a text field its keys; Up and Down still have to get out of it. */
  protected onFieldKey(event: KeyboardEvent) {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    event.stopPropagation();
    this.focus.move(event.key === "ArrowDown" ? "down" : "up");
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
  imports: [GroupComponent, NavLineComponent, VirtualCollectionComponent, PickerComponent],
  template: `
    <ft-group [label]="title()" [sub]="countLine()">
      <div class="ft-headrow">
        <button ftNav k="bk" (click)="up()">← {{ kindLabel() }} by category</button>
        <button type="button" data-f data-k="sel" class="ft-act ft-act-quiet" title="Select several, to hide or favourite them together" (click)="select()">Select</button>
      </div>
      @if ((total() ?? 0) > 60 && letters().length > 1) {
        <div class="ft-az" role="group" aria-label="Jump to a letter">
          @for (entry of latin(); track entry.letter) {
            <button type="button" data-f [attr.data-k]="'az' + entry.letter" class="ft-kn" (click)="jump(entry.offset)">{{ entry.letter }}</button>
          }
          @if (others().length) {
            <button type="button" data-f data-k="azother" class="ft-kn" [attr.aria-expanded]="pickingLetter()" (click)="pickingLetter.set(!pickingLetter())">Other</button>
          }
        </div>
        @if (pickingLetter()) {
          <ft-picker placeholder="Type a letter" [options]="otherOptions()" (pick)="jumpTo($event)" (done)="closeLetters()" />
        }
      }
      <ft-virtual-collection #list [load]="loader()" [layout]="layout()" k="b" (totalChange)="total.set($event)">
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
  private customLists = inject(CustomListsService);

  /** From the address; the same component serves /browse/live/… and /browse/movie/…, so it must follow it. */
  protected readonly kind = toSignal(this.route.paramMap.pipe(map((params) => kindFromParam(params.get("kind")))), {
    initialValue: kindFromParam(this.route.snapshot.paramMap.get("kind")),
  });
  protected readonly kindLabel = computed(() => KIND_LABEL[this.kind()]);
  /** Channels are always lines; films and series follow the remembered choice. */
  protected readonly layout = computed(() => (this.kind() === "live" ? "lines" : this.prefs.titleLayout()));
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
    const kind = this.kind();
    const selection = this.selection();
    const filters = this.filters.itemFilters();
    // A custom channel or category was added, edited or deleted: list again.
    this.customLists.revision();
    return async (offset, limit, includeTotal) => {
      const range = await this.catalog.browseRange(kind, selection, offset, limit, includeTotal, filters);
      // They come with the first page of a listing, once.
      if (includeTotal) {
        this.letters.set(range.letters ?? []);
        this.pickingLetter.set(false);
      }
      return range;
    };
  });
  private readonly categories = signal<Category[]>([]);
  protected readonly total = signal<number | null>(null);
  protected readonly narrowed = computed(() => this.filters.narrowed());
  protected readonly title = computed(() => {
    const selection = this.selection();
    if (selection === "*") return `All ${KIND_WORD[this.kind()]}`;
    if (selection === "fav") return this.kind() === "live" ? "Favourites" : "My list";
    return this.categories().find((c) => c.id === selection)?.name ?? "";
  });
  /** The real size of the list, however long. */
  protected readonly countLine = computed(() => {
    const total = this.total();
    if (total === null) return "";
    return `${total.toLocaleString()} ${this.kind() === "live" ? (total === 1 ? "entry" : "entries") : total === 1 ? "title" : "titles"}`;
  });
  /** The initials present in this list and where each begins; only these are offered. */
  protected readonly letters = signal<LetterOffset[]>([]);
  private readonly list = viewChild<VirtualCollectionComponent>("list");

  /** "#" and A to Z, of those the list has. */
  protected readonly latin = computed(() => this.letters().filter((entry) => /^[#A-Z]$/.test(entry.letter)));
  /** Initials in other scripts (Greek, Cyrillic, Arabic, CJK…): there can be a hundred, so they sit behind "Other". */
  protected readonly others = computed(() => this.letters().filter((entry) => !/^[#A-Z]$/.test(entry.letter)));
  protected readonly otherOptions = computed<PickerOption[]>(() => this.others().map((entry) => ({ key: entry.letter, label: entry.letter })));
  protected readonly pickingLetter = signal(false);
  private focus = inject(FocusService);

  protected jump(offset: number) {
    this.list()?.scrollToIndex(offset);
  }

  protected jumpTo(letter: string) {
    const entry = this.letters().find((candidate) => candidate.letter === letter);
    if (!entry) return;
    this.pickingLetter.set(false);
    // Once the picker is gone (it sat above the list), go there and put focus on the first title of that letter.
    requestAnimationFrame(() => {
      this.jump(entry.offset);
      this.focusItemAt(entry.offset, 25);
    });
  }

  /** The rows at a far offset arrive a moment after the jump; wait for them briefly. */
  private focusItemAt(index: number, tries: number) {
    const element = this.list()?.elementAt(index);
    if (element) element.focus({ preventScroll: true });
    else if (tries > 0) setTimeout(() => this.focusItemAt(index, tries - 1), 60);
  }

  protected closeLetters() {
    this.pickingLetter.set(false);
    requestAnimationFrame(() => this.focus.focus(this.focus.byKey("azother")));
  }

  constructor() {
    effect(() => {
      const kind = this.kind();
      untracked(() =>
        this.catalog.categories(kind).then(
          (categories) => this.categories.set(categories),
          (e) => console.error(e),
        ),
      );
    });
    // Posters need a wider column while this page shows them.
    effect(() => this.prefs.wide.set(this.layout() === "posters"));
    inject(DestroyRef).onDestroy(() => this.prefs.wide.set(false));
  }

  protected up() {
    this.router.navigateByUrl(`/browse/${this.kind()}`);
  }

  /** Selection mode for this list: hide or favourite many at once. */
  protected select() {
    this.router.navigate(["select"], { relativeTo: this.route, queryParamsHandling: "preserve" });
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
  imports: [GroupComponent, NavLineComponent, VirtualCollectionComponent, PickerComponent],
  template: `
    <ft-group label="Live and soon" [sub]="total() == null ? '' : total()!.toLocaleString() + ' events'">
      <button ftNav k="bk" (click)="up()">← Back</button>
      @if (!livePrefs.unset()) {
        <div class="ft-kinds ft-kinds-small" role="group" aria-label="Which events">
          <button type="button" data-f data-k="evmine" class="ft-kn" [attr.aria-pressed]="personal()" (click)="personal.set(true)">For you</button>
          <button type="button" data-f data-k="evall" class="ft-kn" [attr.aria-pressed]="!personal()" (click)="personal.set(false)">Everything</button>
        </div>
      }
      @if (families().length) {
        <div class="ft-nar ft-nar-top">
          @for (chip of families(); track chip.name) {
            <button type="button" data-f [attr.data-k]="'ef' + chip.name" class="ft-fc" [attr.aria-pressed]="chip.name === family()" (click)="choose(chip.name)">
              {{ chip.label }}
            </button>
          }
          @if (known().length > families().length) {
            <button type="button" data-f data-k="efmore" class="ft-fc ft-fc-plain" [attr.aria-expanded]="picking()" (click)="picking.set(!picking())">More…</button>
          }
        </div>
        @if (picking()) {
          <ft-picker placeholder="Type to find a sport or channel family" [options]="familyOptions()" (pick)="choose($event)" (done)="picking.set(false)" />
        }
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
  protected readonly known = signal<EventFamily[]>([]);
  protected livePrefs = inject(LivePrefsService);
  /** The user's teams, families and countries first, or everything in start order. */
  protected readonly personal = signal(true);
  protected readonly picking = signal(false);
  protected readonly familyOptions = computed<PickerOption[]>(() =>
    this.known().map((family) => ({ key: family.name, label: familyLabel(family.name), on: family.name === this.family(), note: family.live ? `${family.live} live` : "" })),
  );
  /** The chosen family first, then the busiest. */
  protected readonly families = computed(() => {
    const chosen = this.family();
    const busiest = [...this.known()].sort((a, b) => b.live + b.upcoming - (a.live + a.upcoming));
    const names = [...(chosen ? [chosen] : []), ...busiest.map((f) => f.name).filter((name) => name !== chosen)].slice(0, FAMILY_CHOICES);
    return names.map((name) => ({ name, label: familyLabel(name) }));
  });
  protected readonly loader = computed<RangeLoader>(() => {
    const family = this.family();
    const personalise = this.personal();
    this.livePrefs.revision();
    return async (offset, limit) => {
      const page = await this.catalog.events(offset, limit, { family, personalise });
      // Families are counted before the family filter, so the chips stay put.
      if (offset === 0) this.known.set(page.families);
      return { items: page.items, total: page.total };
    };
  });

  constructor() {
    this.livePrefs.load();
  }

  protected choose(family: string) {
    this.router.navigate([], { relativeTo: this.route, queryParams: { f: family === this.family() ? null : family }, replaceUrl: true });
  }

  protected up() {
    this.router.navigateByUrl("/");
  }
}

