import { ChangeDetectionStrategy, Component, computed, effect, inject, signal, untracked } from "@angular/core";
import { Router } from "@angular/router";
import { CatalogService } from "../data/catalog.service";
import { DownloadsService } from "../data/downloads.service";
import { LibraryService } from "../data/library.service";
import { FT_OPTIONS } from "../ft-options";
import { HomeRow, Item, KIND_WORD, MEDIA_KINDS, MediaKind } from "../models";
import { PlayerService } from "../player/player.service";
import { CollectionComponent, CollectionItem, GroupComponent, LinesSkeletonComponent, NoticeComponent } from "../ui/blocks";
import { NavLineComponent } from "../ui/items";
import { progressLine } from "./progress-line";

interface GroupView {
  key: string;
  label: string;
  items: CollectionItem[];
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
  imports: [GroupComponent, CollectionComponent, LinesSkeletonComponent, NoticeComponent, NavLineComponent],
  templateUrl: "./home-list.component.html",
  host: { class: "block" },
})
export class HomeListComponent {
  private catalog = inject(CatalogService);
  private player = inject(PlayerService);
  protected downloads = inject(DownloadsService);
  private library = inject(LibraryService);
  private router = inject(Router);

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
    const groups: GroupView[] = [
      {
        key: "c",
        label: "Continue",
        items: take(
          (continueRow?.channels ?? []).map((item: Item, at) => ({
            item,
            meta: progressLine(continueRow?.progress?.[at], now).text,
            history: true,
          })),
          FT_OPTIONS.home.continue,
        ),
      },
      { key: "u", label: "Usual at this hour", items: take(plain(row("usual")), FT_OPTIONS.home.usual) },
      { key: "f", label: "Favourites", items: take(plain(row("favorites")), FT_OPTIONS.home.favourites) },
    ];
    return groups.filter((group) => group.items.length > 0);
  });

  constructor() {
    this.load();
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
    this.router.navigateByUrl(`/browse/${kind}`);
  }

  protected openHidden() {
    this.router.navigateByUrl("/hidden");
  }

  protected openSettings() {
    this.router.navigateByUrl("/settings");
  }
}
