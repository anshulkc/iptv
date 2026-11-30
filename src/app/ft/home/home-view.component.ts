import { ChangeDetectionStrategy, Component, computed, effect, inject, signal, untracked } from "@angular/core";
import { Router } from "@angular/router";
import { Channel } from "../../models/channel";
import { CatalogService } from "../data/catalog.service";
import { FT_OPTIONS } from "../ft-options";
import { HomeRow, KIND_TAB, MEDIA_KINDS, KIND_TO_MEDIA_TYPE, TabId, kindOf } from "../models";
import { PlayerService } from "../player/player.service";
import {
  CollectionComponent,
  CollectionItem,
  CollectionLayout,
  CollectionSkeletonComponent,
  EmptyComponent,
  NoticeComponent,
  SectionComponent,
} from "../ui/blocks";
import { progressLine } from "./progress-line";

interface RowView {
  /** Unique within the page; part of the focus keys. */
  key: string;
  title: string;
  note: string;
  layout: CollectionLayout;
  items: CollectionItem[];
  /** Where "See all" leads, when the row has more behind it. */
  seeAll?: { tab: Exclude<TabId, "home">; cat: string };
}

type State = { status: "loading" } | { status: "error"; error: unknown } | { status: "ready"; rows: HomeRow[] };

/** Home: what to continue, what is usually on, and My list. */
@Component({
  selector: "ft-home-view",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [SectionComponent, CollectionComponent, CollectionSkeletonComponent, NoticeComponent, EmptyComponent],
  templateUrl: "./home-view.component.html",
  host: { class: "flex min-w-0 flex-1" },
})
export class HomeViewComponent {
  private catalog = inject(CatalogService);
  private player = inject(PlayerService);
  private router = inject(Router);

  protected readonly state = signal<State>({ status: "loading" });
  protected readonly layouts = FT_OPTIONS.layouts;
  protected readonly sections: { tab: Exclude<TabId, "home">; label: string }[] = [
    { tab: "live", label: "Live" },
    { tab: "movies", label: "Movies" },
    { tab: "series", label: "Series" },
  ];

  /** Rows as drawn. Empty rows are left out. */
  protected readonly rows = computed<RowView[]>(() => {
    const state = this.state();
    if (state.status !== "ready") return [];
    const now = new Date();
    const views: RowView[] = [];
    state.rows.forEach((row, index) => {
      const channels = row.channels ?? [];
      if (channels.length === 0) return;
      const item = (channel: Channel, at: number): CollectionItem => {
        const line = row.kind === "continue" ? progressLine(row.progress?.[at], now) : { text: "", percent: null };
        return { channel, sub: line.text, percent: line.percent };
      };
      if (row.kind === "favorites" && FT_OPTIONS.homeMyListLine) {
        // Favourite channels as tiles; favourite films and series as one line of posters.
        const live = channels.filter((c) => kindOf(c) === "live");
        const titles = channels.filter((c) => kindOf(c) !== "live");
        if (live.length) {
          views.push({
            key: `r${index}l`,
            title: "Favourite channels",
            note: "",
            layout: FT_OPTIONS.layouts.homeRow.live,
            items: live.map(item),
            seeAll: { tab: "live", cat: "fav" },
          });
        }
        if (titles.length) {
          views.push({
            key: `r${index}t`,
            title: "My list",
            note: String(titles.length),
            layout: FT_OPTIONS.layouts.homeMyList,
            items: titles.map(item),
            seeAll: { tab: kindOf(titles[0]) === "series" ? "series" : "movies", cat: "fav" },
          });
        }
        return;
      }
      const kind = MEDIA_KINDS.find((k) => KIND_TO_MEDIA_TYPE[k] === row.media_type);
      const allTitles = channels.every((c) => kindOf(c) !== "live");
      views.push({
        key: `r${index}`,
        title: row.title,
        note: "",
        layout: allTitles ? FT_OPTIONS.layouts.homeRow.title : FT_OPTIONS.layouts.homeRow.live,
        items: channels.map(item),
        seeAll:
          row.kind === "category" && row.group_id != null
            ? { tab: KIND_TAB[kind ?? "live"], cat: String(row.group_id) }
            : undefined,
      });
    });
    return views;
  });

  /** Nothing has been watched or favourited yet. */
  protected readonly firstRun = computed(() => {
    const state = this.state();
    return (
      state.status === "ready" &&
      !state.rows.some((row) => row.kind !== "category" && (row.channels?.length ?? 0) > 0)
    );
  });

  constructor() {
    this.load();
    // What was just watched belongs at the front of "Continue watching".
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
      if (!quiet) this.state.set({ status: "error", error });
    }
  }

  protected open(tab: Exclude<TabId, "home">, cat?: string) {
    this.router.navigate([`/${tab}`], { queryParams: cat ? { cat } : {} });
  }
}
