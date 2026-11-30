import { ChangeDetectionStrategy, Component, DestroyRef, computed, effect, inject, signal, untracked } from "@angular/core";
import { Router } from "@angular/router";
import { CatalogService } from "../data/catalog.service";
import { percentOf, stateLabel } from "../downloads/downloads";
import { DownloadsStore } from "../downloads/downloads.store";
import { CustomListsService } from "../custom/custom-lists.service";
import { LibraryService } from "../data/library.service";
import { LivePrefsService } from "../data/live-prefs.service";
import { FT_OPTIONS } from "../ft-options";
import { HomeRow, Item, KIND_WORD, MEDIA_KINDS, MediaKind } from "../models";
import { PaneService } from "../pane/pane.service";
import { PlayerService } from "../player/player.service";
import { SearchService } from "../search/search.service";
import { CardsComponent, CollectionComponent, CollectionItem, GroupComponent, LinesSkeletonComponent, NoticeComponent } from "../ui/blocks";
import { familyLabel, nextEventChange, tidyCase, tidyCategory } from "../ui/describe";
import { NavLineComponent } from "../ui/items";
import { progressLine } from "./progress-line";

interface GroupView {
  key: string;
  label: string;
  items: CollectionItem[];
  /** Drawn as cards rather than lines. */
  cards?: boolean;
  /** A quiet second line under the label. */
  sub?: string;
}

/** "Sunday evening": when the habits shown were formed. */
function partOfWeek(now: Date): string {
  const hour = now.getHours();
  const part = hour < 5 ? "night" : hour < 12 ? "morning" : hour < 18 ? "afternoon" : "evening";
  return `${now.toLocaleDateString(undefined, { weekday: "long" })} ${part}`;
}

const DECLINED_KEY = "ft.declinedFollows";

function declined(): string[] {
  try {
    const stored = JSON.parse(localStorage.getItem(DECLINED_KEY) ?? "[]");
    return Array.isArray(stored) ? stored : [];
  } catch {
    return [];
  }
}

type State = { status: "loading" } | { status: "error" } | { status: "ready"; rows: HomeRow[] };

/**
 * What the empty search line shows: a short list of the user's own things
 * (Continue, Usual at this hour, Favourites), then the ways into everything
 * else.
 */
@Component({
  selector: "ft-home-list",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GroupComponent, CollectionComponent, CardsComponent, LinesSkeletonComponent, NoticeComponent, NavLineComponent],
  templateUrl: "./home-list.component.html",
  host: { class: "block" },
})
export class HomeListComponent {
  private catalog = inject(CatalogService);
  private player = inject(PlayerService);
  protected downloads = inject(DownloadsStore);
  protected readonly label = stateLabel;
  protected readonly percent = percentOf;
  private library = inject(LibraryService);
  private router = inject(Router);
  private pane = inject(PaneService);
  private customLists = inject(CustomListsService);
  protected livePrefs = inject(LivePrefsService);
  private search = inject(SearchService);

  protected readonly state = signal<State>({ status: "loading" });
  protected readonly kinds = MEDIA_KINDS;
  protected readonly words = KIND_WORD;
  /** How many channels, films and series there are, once counted. */
  protected readonly totals = signal<Partial<Record<MediaKind, number>>>({});

  /** The user's own things, a few lines per group; nothing is listed twice. */
  protected readonly groups = computed<GroupView[]>(() => {
    const state = this.state();
    if (state.status !== "ready") return [];
    const now = new Date();
    const shown = new Set<number>();
    const take = (items: CollectionItem[], limit: number) => {
      const fresh = items.filter((entry) => entry.item.id == null || !shown.has(entry.item.id)).slice(0, limit);
      fresh.forEach((entry) => entry.item.id != null && shown.add(entry.item.id));
      return fresh;
    };
    const row = (kind: HomeRow["kind"]) => state.rows.find((r) => r.kind === kind);
    const plain = (r: HomeRow | undefined): CollectionItem[] => (r?.channels ?? []).map((item) => ({ item }));
    const continueRow = row("continue");
    const live = this.live();
    const groups: GroupView[] = [
      {
        key: "c",
        label: "Continue",
        cards: true,
        items: take(
          (continueRow?.channels ?? []).map((item: Item, at) => ({
            item,
            meta: progressLine(continueRow?.progress?.[at], now).text,
            percent: progressLine(continueRow?.progress?.[at], now).percent,
            history: true,
          })),
          FT_OPTIONS.home.continue,
        ),
      },
      // Events on air and starting soon; an event is never held back for being listed above.
      // Honest about why these: the user's own, or simply what is big right now.
      { key: "e", label: this.livePrefs.unset() ? "Big events" : "Live now", sub: this.livePrefs.unset() ? "right now" : "events", items: live.map((item) => ({ item })) },
      { key: "u", label: "Usual at this hour", sub: partOfWeek(now), items: take(plain(row("usual")), FT_OPTIONS.home.usual) },
      { key: "f", label: "Favourites", cards: true, items: take(plain(row("favorites")), FT_OPTIONS.home.favourites) },
    ];
    return groups.filter((group) => group.items.length > 0);
  });

  /** Events on air and starting soon. */
  private readonly live = signal<Item[]>([]);
  protected readonly liveTotal = signal(0);
  /** The families with most events on air, as ways into the event list. */
  protected readonly families = signal<{ name: string; label: string; live: boolean }[]>([]);
  protected readonly moreFamilies = signal(false);
  protected readonly entryLabels: Record<MediaKind, string> = { live: "Channels and events", movie: "Films", series: "Series" };
  private liveTimer?: ReturnType<typeof setTimeout>;
  /** The largest categories of each kind, as ways in. */
  protected readonly top = signal<Partial<Record<MediaKind, { id: number; label: string }[]>>>({});

  private async loadLive() {
    clearTimeout(this.liveTimer);
    try {
      const { items, total, families } = await this.catalog.liveNow(FT_OPTIONS.home.liveNow, FT_OPTIONS.home.liveNowHours, {
        personalise: this.personal(),
      });
      this.live.set(items);
      this.liveTotal.set(total);
      this.families.set(
        // In the backend's order, which is the personalised one.
        families
          .filter((family) => family.live + family.upcoming > 0)
          .slice(0, FT_OPTIONS.home.families)
          .map((family) => ({
            name: family.name,
            live: family.live > 0,
            label: `${familyLabel(family.name)} · ${family.live > 0 ? `${family.live} live` : `${family.upcoming} soon`}`,
          })),
      );
      this.moreFamilies.set(families.length > FT_OPTIONS.home.families);
      // Asked again when one of them starts or ends, and every ten minutes for new ones.
      const now = Date.now() / 1000;
      const changes = items.map((item) => nextEventChange(item.event, now)).filter((t): t is number => t != null);
      const wait = Math.min(...changes.map((t) => (t - now + 1) * 1000), 600_000);
      this.liveTimer = setTimeout(() => this.loadLive(), wait);
    } catch (e) {
      // The list is fine without this section.
      console.error(e);
      this.live.set([]);
    }
  }

  /** "For you" (the user's teams, families and countries first) or everything in start order. */
  protected readonly personal = signal(true);

  protected setPersonal(on: boolean) {
    if (this.personal() === on) return;
    this.personal.set(on);
    this.loadLive();
  }

  /** A team the history suggests and the user has neither followed nor declined. */
  protected readonly suggestion = signal<{ name: string; label: string; plays: number } | null>(null);

  private async loadSuggestion() {
    try {
      const { learned } = await this.livePrefs.suggest();
      // Teams only: a broad service watched often says little about what to follow.
      const team = learned.teams.find((entry) => entry.plays >= 3 && !this.livePrefs.followsTeam(entry.name) && !declined().includes(entry.name));
      this.suggestion.set(team ? { name: team.name, label: tidyCase(team.name), plays: team.plays } : null);
    } catch (e) {
      console.error(e);
    }
  }

  protected async follow() {
    const suggestion = this.suggestion();
    if (!suggestion) return;
    this.suggestion.set(null);
    await this.livePrefs.followTeam(suggestion.name);
  }

  /** Remembered, so the same team is not offered again. */
  protected decline() {
    const suggestion = this.suggestion();
    if (!suggestion) return;
    try {
      localStorage.setItem(DECLINED_KEY, JSON.stringify([...declined(), suggestion.name]));
    } catch {
      // Without storage it is only not offered again in this session.
    }
    this.suggestion.set(null);
  }

  protected setUp() {
    this.router.navigateByUrl("/welcome");
  }

  private loadTopCategories() {
    for (const kind of MEDIA_KINDS) {
      this.catalog.categories(kind).then(
        (categories) => {
          const largest = [...categories]
            .sort((a, b) => (b.count ?? 0) - (a.count ?? 0))
            .slice(0, FT_OPTIONS.home.topCategories)
            .map((category) => ({ id: category.id, label: tidyCategory(category.name, kind !== "live") }));
          this.top.update((top) => ({ ...top, [kind]: largest }));
        },
        (e) => console.error(e),
      );
    }
  }

  constructor() {
    // The pane starts on the first of the user's own things rather than empty.
    effect(() => {
      const first = this.groups()[0];
      const entry = first?.items[0];
      untracked(() => {
        if (entry && !this.search.active() && !this.pane.shown()) this.pane.show(entry.item, first.key + entry.item.id, !!entry.history);
      });
    });
    this.load();
    this.livePrefs.load().then(() => {
      this.loadLive();
      this.loadSuggestion();
    });
    // A custom channel or category changed: what is listed here may have.
    let customSeen = this.customLists.revision();
    effect(() => {
      const revision = this.customLists.revision();
      if (revision !== customSeen) {
        untracked(() => {
          this.load(true);
          this.countEverything();
          this.loadTopCategories();
        });
      }
      customSeen = revision;
    });
    // Following or unfollowing changes what comes first.
    let seen = this.livePrefs.revision();
    effect(() => {
      const revision = this.livePrefs.revision();
      if (revision !== seen) untracked(() => this.loadLive());
      seen = revision;
    });
    this.loadTopCategories();
    inject(DestroyRef).onDestroy(() => clearTimeout(this.liveTimer));
    this.countEverything();
    // What was just watched belongs at the top of Continue.
    let first = true;
    effect(() => {
      this.library.historyRevision();
      if (!first) untracked(() => this.load(true));
      first = false;
    });
    let wasPlaying = false;
    effect(() => {
      const playing = !!this.player.nowPlaying();
      if (wasPlaying && !playing) untracked(() => this.load(true));
      wasPlaying = playing;
    });
  }

  protected async load(quiet = false) {
    if (!quiet) this.state.set({ status: "loading" });
    try {
      this.state.set({ status: "ready", rows: await this.catalog.homeRows() });
    } catch (error) {
      console.error(error);
      // A failed background refresh keeps what is on screen.
      if (!quiet) this.state.set({ status: "error" });
    }
  }

  private countEverything() {
    for (const kind of MEDIA_KINDS) {
      this.catalog.total(kind).then(
        (total) => this.totals.update((totals) => ({ ...totals, [kind]: total })),
        (e) => console.error(e),
      );
    }
  }

  protected count(kind: MediaKind): string {
    const total = this.totals()[kind];
    return total == null ? "" : total.toLocaleString();
  }

  protected browse(kind: MediaKind) {
    this.router.navigateByUrl(`/browse/${kind}/all`);
  }

  protected openEvents(family?: string) {
    this.router.navigate(["/events"], { queryParams: family ? { f: family } : {} });
  }

  protected openCategories(kind: MediaKind) {
    this.router.navigateByUrl(`/browse/${kind}`);
  }

  protected openCategory(kind: MediaKind, id: number) {
    this.router.navigateByUrl(`/browse/${kind}/${id}`);
  }

  protected openHidden() {
    this.router.navigateByUrl("/hidden");
  }

  /** A page that is reached from "Everything else" only. */
  protected go(path: string) {
    this.router.navigateByUrl(path);
  }

  protected openSettings() {
    this.router.navigateByUrl("/settings");
  }
}
