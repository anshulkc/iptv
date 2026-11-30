import { ChangeDetectionStrategy, Component, computed, effect, inject, signal, untracked } from "@angular/core";
import { LatestGuard } from "../../home/search-pipeline";
import { Router } from "@angular/router";
import { Category, CatalogService, EventFamily, Facets } from "../data/catalog.service";
import { LivePrefsService } from "../data/live-prefs.service";
import { FocusService } from "../focus/focus.service";
import { PickerComponent, PickerOption } from "../ui/picker";
import { MEDIA_KINDS, MediaKind } from "../models";
import { SearchService } from "../search/search.service";
import { familyLabel, tidyCategory } from "../ui/describe";
import { ViewPrefsService } from "../view-prefs.service";
import { FiltersService } from "./filters.service";

const KIND_CHIP: Record<MediaKind, string> = { live: "Live", movie: "Films", series: "Series" };
/** How many unselected choices of one sort are offered. */
const PREFIX_CHOICES = 6;
const CATEGORY_CHOICES = 6;

interface Chip {
  key: string;
  label: string;
  on: boolean;
  /** Marked with the live dot. */
  live?: boolean;
  toggle: () => void;
}

interface ChipGroup {
  /** "Country", "Category", "Quality"; empty for the first, unlabelled chips. */
  label: string;
  chips: Chip[];
  /** There are more than fit: a picker to type in. */
  more?: "country" | "category";
}

/**
 * The chips under the search line: the kind of thing first, then, once a
 * kind is chosen, what is most useful to narrow it by. A chosen chip shows
 * a cross and is removed by choosing it again.
 */
@Component({
  selector: "ft-filters",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [PickerComponent],
  template: `
    <div class="ft-kinds" role="group" aria-label="Kind">
      @for (chip of kinds(); track chip.key) {
        <button type="button" data-f [attr.data-k]="'fk' + chip.key" class="ft-kn" [attr.aria-pressed]="chip.on" (click)="chip.toggle()">
          {{ chip.label }}
          @if (chip.count != null) {
            <small>{{ chip.count.toLocaleString() }}</small>
          }
        </button>
      }
      @if (filters.kind() === "movie" || filters.kind() === "series") {
        <span class="ft-vw" role="group" aria-label="How the list is drawn">
          @for (view of views; track view.id) {
            <button type="button" data-f [attr.data-k]="'view' + view.id" class="ft-kn" [attr.aria-pressed]="prefs.titleLayout() === view.id" (click)="prefs.setTitleLayout(view.id)">
              {{ view.label }}
            </button>
          }
        </span>
      }
    </div>
    @if (narrowing().length) {
      <div class="ft-nar" role="group" aria-label="Narrow down">
        @for (group of narrowing(); track group.label) {
          @if (group.label) {
            <em>{{ group.label }}</em>
          }
          @for (chip of group.chips; track chip.key) {
            <button type="button" data-f [attr.data-k]="'fn' + chip.key" class="ft-fc" [class.ft-fc-live]="chip.live" [attr.aria-pressed]="chip.on" (click)="chip.toggle()">
              {{ chip.label }}
              @if (chip.on) {
                <span class="sr-only">, remove</span>
              }
            </button>
          }
          @if (group.more) {
            <button type="button" data-f [attr.data-k]="'fmore' + group.more" class="ft-fc ft-fc-plain" [attr.aria-expanded]="picker() === group.more" (click)="togglePicker(group.more)">More…</button>
          }
        }
        @if (filters.narrowed()) {
          <button type="button" data-f data-k="fclear" class="ft-fc ft-fc-plain" (click)="filters.clear()">Clear</button>
        }
      </div>
    }
    @switch (picker()) {
      @case ("country") {
        <ft-picker placeholder="Type to find a country or language" [options]="countryOptions()" (pick)="filters.togglePrefix($event)" (done)="closePicker('fmorecountry')" />
      }
      @case ("category") {
        <ft-picker placeholder="Type to find a category" [options]="categoryOptions()" (pick)="pickCategory($event)" (done)="closePicker('fmorecategory')" />
      }
    }
  `,
  host: { class: "ft-filters", "data-zone": "filters" },
})
export class FiltersComponent {
  protected filters = inject(FiltersService);
  private search = inject(SearchService);
  private catalog = inject(CatalogService);
  private livePrefs = inject(LivePrefsService);
  private focus = inject(FocusService);
  protected prefs = inject(ViewPrefsService);
  protected readonly views = [
    { id: "posters" as const, label: "Posters" },
    { id: "lines" as const, label: "Lines" },
  ];
  private guard = new LatestGuard();

  private readonly facets = signal<Facets | null>(null);

  /** All, Live, Films, Series; with how many match while searching. */
  protected readonly kinds = computed(() => {
    const result = this.search.active() ? this.search.result() : null;
    const current = this.filters.kind();
    const total = result ? MEDIA_KINDS.reduce((sum, kind) => sum + result.groups[kind].total, 0) : null;
    return [
      { key: "all", label: "All", on: current === null, count: total, toggle: () => this.filters.setKind(null) },
      ...MEDIA_KINDS.map((kind) => ({
        key: kind,
        label: KIND_CHIP[kind],
        on: current === kind,
        count: result ? result.groups[kind].total : null,
        toggle: () => this.filters.setKind(current === kind ? null : kind),
      })),
    ];
  });

  /** The second row, by sort; within each, chosen chips come first. */
  protected readonly narrowing = computed<ChipGroup[]>(() => {
    const kind = this.filters.kind();
    if (!kind) return [];
    const facets = this.facets();
    const groups: ChipGroup[] = [];
    const chosenFirst = (chips: Chip[]) => [...chips.filter((chip) => chip.on), ...chips.filter((chip) => !chip.on)];
    if (kind === "live") {
      groups.push({ label: "", chips: [{ key: "live", label: "Live events now", live: true, on: this.filters.liveNow(), toggle: () => this.filters.toggleLiveNow() }] });
      // Families of events on now or soon: each opens the event list for that family.
      const families = this.families().slice(0, PREFIX_CHOICES);
      if (families.length && !this.search.active()) {
        groups.push({
          label: "Events",
          chips: families.map((family) => ({
            key: "f" + family.name,
            label: familyLabel(family.name),
            live: family.live > 0,
            on: false,
            toggle: () => this.router.navigate(["/events"], { queryParams: { f: family.name } }),
          })),
        });
      }
      const chosen = this.filters.prefixes();
      const mine = this.livePrefs.preferences().preferred_prefixes;
      const present = facets?.prefixes ?? [];
      // The user's countries first, then the ones with most in this list.
      const ranked = [...mine.filter((prefix) => present.includes(prefix) || !facets), ...present.filter((prefix) => !mine.includes(prefix))];
      const offered = ranked.filter((prefix) => !chosen.includes(prefix)).slice(0, Math.max(0, PREFIX_CHOICES - chosen.length));
      const countries: Chip[] = [...chosen, ...offered].map((prefix) => ({ key: "p" + prefix, label: prefix, on: chosen.includes(prefix), toggle: () => this.filters.togglePrefix(prefix) }));
      if (this.filters.canUseYourCountries()) {
        const on = !!this.filters.yourCountries();
        countries.unshift({ key: "mine", label: on ? `Your countries: ${mine.join(", ")}` : "Your countries", on, toggle: () => this.filters.toggleYourCountries() });
      }
      if (countries.length) groups.push({ label: "Country", chips: countries, more: "country" });
    }
    const category = this.filters.category();
    const names = this.catalog.categoryNames();
    const drop = kind !== "live";
    const categories: Chip[] = [];
    if (typeof category === "number") {
      const name = facets?.categories.find((c) => c.id === category)?.name ?? names.get(category);
      categories.push({ key: "c" + category, label: tidyCategory(name, drop) || "Category", on: true, toggle: () => this.filters.setCategory(null) });
    }
    for (const entry of (facets?.categories ?? []).filter((c) => c.id !== category).slice(0, CATEGORY_CHOICES - categories.length)) {
      categories.push({ key: "c" + entry.id, label: tidyCategory(entry.name, drop), on: false, toggle: () => this.filters.setCategory(entry.id) });
    }
    if (categories.length) groups.push({ label: "Category", chips: chosenFirst(categories), more: "category" });
    if (kind !== "live" && (facets?.has4k || this.filters.uhd())) {
      groups.push({ label: "Quality", chips: [{ key: "uhd", label: "4K only", on: this.filters.uhd(), toggle: () => this.filters.toggleUhd() }] });
    }
    return groups;
  });

  /** Which "More…" picker is open under the chips. */
  protected readonly picker = signal<"country" | "category" | null>(null);
  private readonly allPrefixes = signal<string[]>([]);
  private readonly families = signal<EventFamily[]>([]);
  private familiesAsked = false;
  private router = inject(Router);
  private readonly allCategories = signal<Category[]>([]);

  protected readonly countryOptions = computed<PickerOption[]>(() => {
    const chosen = this.filters.prefixes();
    return this.allPrefixes().map((prefix) => ({ key: prefix, label: prefix, on: chosen.includes(prefix) }));
  });

  protected readonly categoryOptions = computed<PickerOption[]>(() => {
    const kind = this.filters.kind();
    const chosen = this.filters.category();
    return this.allCategories().map((category) => ({
      key: String(category.id),
      label: tidyCategory(category.name, kind !== "live"),
      on: category.id === chosen,
    }));
  });

  protected togglePicker(which: "country" | "category") {
    if (this.picker() === which) {
      this.picker.set(null);
      return;
    }
    this.picker.set(which);
    const kind = this.filters.kind();
    if (which === "country") {
      this.livePrefs.followable({ limit: 200 }).then(
        (followable) => this.allPrefixes.set(followable.prefixes.map((entry) => entry.prefix)),
        (e) => console.error(e),
      );
    } else if (kind) {
      this.catalog.categories(kind).then(
        (categories) => this.allCategories.set(categories),
        (e) => console.error(e),
      );
    }
  }

  protected pickCategory(key: string) {
    const id = Number(key);
    this.filters.setCategory(this.filters.category() === id ? null : id);
  }

  protected closePicker(returnTo: string) {
    this.picker.set(null);
    requestAnimationFrame(() => this.focus.focus(this.focus.byKey(returnTo)));
  }

  constructor() {
    this.livePrefs.load();
    // A picker belongs to the kind it was opened for.
    effect(() => {
      const kind = this.filters.kind();
      untracked(() => {
        this.picker.set(null);
        // Once per session: which families have events on or coming up.
        if (kind === "live" && !this.familiesAsked) {
          this.familiesAsked = true;
          this.catalog.events(0, 1, { upcomingHours: 12 }).then(
            (page) => this.families.set(page.families.filter((family) => family.live + family.upcoming > 0)),
            (e) => console.error(e),
          );
        }
      });
    });
    // Once per kind, and once per settled query: never per keystroke or page.
    effect(() => {
      const kind = this.filters.kind();
      const query = this.search.active() ? (this.search.result()?.query ?? null) : "";
      untracked(() => this.load(kind, query));
    });
  }

  private async load(kind: MediaKind | null, query: string | null) {
    const token = this.guard.next();
    if (!kind || query === null) {
      this.facets.set(null);
      return;
    }
    try {
      const facets = await this.catalog.facets(kind, query);
      if (this.guard.isCurrent(token)) this.facets.set(facets);
    } catch (e) {
      console.error(e);
      if (this.guard.isCurrent(token)) this.facets.set(null);
    }
  }
}
