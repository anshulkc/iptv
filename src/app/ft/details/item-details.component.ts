import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, inject, input, signal, untracked } from "@angular/core";
import { ActionMenuService } from "../actions/action-menu.service";
import { DownloadControlComponent, DownloadMarkComponent } from "../downloads/download-bits";
import { ItemAction, ItemActionsService } from "../actions/item-actions.service";
import { PaneService } from "../pane/pane.service";
import { feedName, tidyCase, titleOf } from "../ui/describe";
import { LatestGuard } from "../../home/search-pipeline";
import { MemoryService } from "../../memory.service";
import { CatalogService } from "../data/catalog.service";
import { FavoritesService } from "../data/favorites.service";
import { FocusService } from "../focus/focus.service";
import { Item, kindOf } from "../models";
import { PlayerService } from "../player/player.service";
import { NoticeComponent } from "../ui/basics";
import { DetailsService } from "./details.service";

/** Action ids shown as links beside the main action. */
const SHOWN_ACTIONS = /^(guide|record|download|cancel-download|retry-download|show-download|family|follow-.*|unfollow-.*)$/;

type Load<T> = { status: "loading" } | { status: "error" } | { status: "ready"; value: T };

/**
 * A film or series, expanded under its line: Play, My list, versions and,
 * for a series, seasons and episodes. It shows only what the catalogue
 * holds; there is no plot.
 */
@Component({
  selector: "ft-item-details",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [NoticeComponent, DownloadControlComponent, DownloadMarkComponent],
  templateUrl: "./item-details.component.html",
  // No zone of its own: the panel is part of the list it sits in, so Down
  // from the line goes into it and Down from its last row goes on.
  host: { class: "ft-ex block", "data-expansion": "" },
})
export class ItemDetailsComponent {
  protected details = inject(DetailsService);
  protected favorites = inject(FavoritesService);
  private catalog = inject(CatalogService);
  private player = inject(PlayerService);
  private focus = inject(FocusService);
  private memory = inject(MemoryService);
  private host = inject<ElementRef<HTMLElement>>(ElementRef);
  private actions = inject(ItemActionsService);
  private menu = inject(ActionMenuService);
  private paneService = inject(PaneService);
  private guard = new LatestGuard();
  private variantGuard = new LatestGuard();

  /** The entry whose line was expanded. */
  readonly opened = input.required<Item>();
  /** Focus key of that line, to return to on Close. */
  readonly lineKey = input.required<string>();
  /** Listed because it was watched: removing it from the history is offered. */
  readonly history = input(false);
  /** Shown in the preview pane rather than under the line: no Close, and focus is not taken. */
  readonly pane = input(false);
  /**
   * In the pane a series' episodes are asked from the provider only once
   * the user goes for it; merely passing over a line must not do that.
   */
  readonly engaged = input(true);
  protected readonly waiting = computed(() => this.isSeries() && !this.engaged());
  protected readonly isLive = computed(() => kindOf(this.opened()) === "live");
  /** What else can be done with it, as labelled buttons. */
  /**
   * Beside the main action: what is used most (Guide, Record, Download,
   * following). Everything else an item can do is behind "More", which
   * opens its action menu.
   */
  protected readonly more = computed(() =>
    this.actions
      .actionsFor(this.item(), this.lineKey(), { history: this.history() })
      .filter((action) => SHOWN_ACTIONS.test(action.id)),
  );

  protected openMenu(event: Event) {
    this.menu.open(this.item(), event.currentTarget as HTMLElement, undefined, { history: this.history() }, this.lineKey());
  }

  /** Other versions of the same title (quality, language); empty when there is only one. */
  protected readonly variants = signal<Item[]>([]);
  private readonly chosenId = signal<number | null>(null);
  /** The version that Play, My list and the episode list act on. */
  protected readonly item = computed<Item>(
    () => this.variants().find((variant) => variant.id === this.chosenId()) ?? this.opened(),
  );
  protected readonly title = computed(() => titleOf(this.opened()));
  protected readonly isSeries = computed(() => kindOf(this.opened()) === "series");
  protected readonly favorite = computed(() => this.favorites.isFavorite(this.item()));
  protected readonly sourceName = computed(() => {
    const id = this.item().source_id;
    return id != null ? (this.memory.Sources.get(id)?.name ?? "") : "";
  });

  protected readonly seasons = signal<Load<Item[]>>({ status: "loading" });
  protected readonly seasonId = signal<number | null>(null);
  protected readonly episodes = signal<Load<Item[]>>({ status: "loading" });
  /**
   * The number of the selected season, read from its name ("Season 2"):
   * the season row does not carry its number. Used to find an episode's
   * download when it is not linked to the episode's row.
   */
  protected readonly seasonNumber = computed(() => {
    const seasons = this.seasons();
    if (seasons.status !== "ready") return null;
    const name = seasons.value.find((season) => season.id === this.seasonId())?.name ?? "";
    const number = /(\d+)/.exec(name)?.[1];
    return number != null ? Number(number) : null;
  });
  protected readonly firstEpisode = computed(() => {
    const episodes = this.episodes();
    return episodes.status === "ready" ? episodes.value[0] : undefined;
  });

  constructor() {
    // A series' seasons, when it is open in place, or gone for in the pane.
    effect(() => {
      const item = this.opened();
      const wanted = this.engaged();
      untracked(() => {
        if (wanted && kindOf(item) === "series") this.loadSeasons(item);
      });
    });
    effect(() => {
      const item = this.opened();
      untracked(() => {
        this.variants.set([]);
        this.chosenId.set(item.id ?? null);
        this.loadVariants(item);
        if (this.pane()) return;
        // Focus moves into the panel: onto Play.
        requestAnimationFrame(() => {
          const element = this.host.nativeElement;
          // Play, unless it is still waiting for the episode list.
          const play = this.focus.byKey("play", element);
          this.focus.focus(play && !(play as HTMLButtonElement).disabled ? play : this.focus.focusables(element)[0]);
        });
      });
    });
  }

  protected run(action: ItemAction) {
    Promise.resolve(action.run()).catch((e) => console.error(e));
  }

  /** In the pane: the user asked for the episodes. */
  protected engage() {
    this.paneService.engaged.set(true);
  }

  protected close() {
    const key = this.lineKey();
    this.details.close();
    requestAnimationFrame(() => this.focus.focus(this.focus.byKey(key)));
  }

  /** Asks for the other versions, unless the list already said there is only one. */
  private async loadVariants(item: Item) {
    if (item.variant_count === 1) return;
    const token = this.variantGuard.next();
    try {
      const variants = await this.catalog.variants(item);
      if (this.variantGuard.isCurrent(token) && variants.length > 1) this.variants.set(variants);
    } catch (e) {
      // The panel works without the picker; the opened version stays playable.
      console.error(e);
    }
  }

  protected chooseVariant(variant: Item) {
    if (variant.id === this.chosenId()) return;
    this.chosenId.set(variant.id ?? null);
    if (kindOf(variant) === "series") this.loadSeasons(variant);
  }

  /** A version by its language and quality; a feed of an event by what it carries. */
  protected variantLabel(variant: Item): string {
    if (variant.event) return feedName(variant.event);
    return variant.variant_label?.trim() || "Standard";
  }

  /** The small print beside a feed: its slot. */
  protected variantNote(variant: Item): string {
    return variant.event ? tidyCase(variant.event.slot) : "";
  }

  protected variantChips(variant: Item): string[] {
    return variant.event ? (variant.quality ?? []) : [];
  }

  /** "Watch", "Watch · LA Clippers In-arena" when an event has several feeds, "Play". */
  protected readonly primaryLabel = computed(() => {
    if (!this.isLive()) return "Play";
    const item = this.item();
    return item.event && this.variants().length > 1 ? `Watch · ${feedName(item.event)}` : "Watch";
  });

  protected retry() {
    if (this.seasons().status === "error") this.loadSeasons(this.item());
    else if (this.seasonId() != null) this.loadEpisodes(this.item(), this.seasonId()!);
  }

  private async loadSeasons(series: Item) {
    const token = this.guard.next();
    this.seasons.set({ status: "loading" });
    this.episodes.set({ status: "loading" });
    this.seasonId.set(null);
    try {
      const seasons = await this.catalog.seasons(series);
      if (!this.guard.isCurrent(token)) return;
      this.seasons.set({ status: "ready", value: seasons });
      if (seasons.length && seasons[0].id != null) this.selectSeason(seasons[0].id);
      else this.episodes.set({ status: "ready", value: [] });
    } catch (e) {
      if (!this.guard.isCurrent(token)) return;
      console.error(e);
      this.seasons.set({ status: "error" });
    }
  }

  protected selectSeason(id: number) {
    if (id === this.seasonId()) return;
    this.seasonId.set(id);
    this.loadEpisodes(this.item(), id);
  }

  private async loadEpisodes(series: Item, seasonId: number) {
    const token = this.guard.next();
    this.episodes.set({ status: "loading" });
    try {
      const episodes = await this.catalog.episodes(series, seasonId);
      if (this.guard.isCurrent(token)) this.episodes.set({ status: "ready", value: episodes });
    } catch (e) {
      if (!this.guard.isCurrent(token)) return;
      console.error(e);
      this.episodes.set({ status: "error" });
    }
  }

  protected play() {
    this.player.play(this.item());
  }

  protected playEpisode(episode: Item) {
    // The now-playing line names the series, with the episode beside it.
    this.player.play(episode, titleOf(episode), this.title());
  }

  protected episodeName(episode: Item): string {
    return episode.name ?? "";
  }

  protected rawName(): string {
    return this.item().name ?? "";
  }
}
