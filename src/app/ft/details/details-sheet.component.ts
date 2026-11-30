import {
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  computed,
  effect,
  inject,
  signal,
  untracked,
  viewChild,
} from "@angular/core";
import { LatestGuard } from "../../home/search-pipeline";
import { MemoryService } from "../../memory.service";
import { Channel } from "../../models/channel";
import { CatalogService } from "../data/catalog.service";
import { FavoritesService } from "../data/favorites.service";
import { FocusService } from "../focus/focus.service";
import { Item, displayName, kindOf } from "../models";
import { PlayerService } from "../player/player.service";
import { ArtComponent } from "../ui/art.component";
import { DetailsService } from "./details.service";

type Load<T> = { status: "loading" } | { status: "error" } | { status: "ready"; value: T };

/**
 * Side sheet for a film or a series: Play, My list and, for a series, its
 * seasons and episodes. It shows only what the catalogue holds; there is no
 * plot, year or version picker until the backend provides them.
 */
@Component({
  selector: "ft-details-sheet",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ArtComponent],
  templateUrl: "./details-sheet.component.html",
})
export class DetailsSheetComponent {
  protected details = inject(DetailsService);
  protected favorites = inject(FavoritesService);
  private catalog = inject(CatalogService);
  private player = inject(PlayerService);
  private focus = inject(FocusService);
  private memory = inject(MemoryService);
  private guard = new LatestGuard();
  private variantGuard = new LatestGuard();

  private readonly sheet = viewChild<ElementRef<HTMLElement>>("sheet");

  /** The entry the sheet was opened on. */
  protected readonly opened = this.details.detail as () => Item | null;
  /** Other versions of the same title (quality, language); empty when there is only one. */
  protected readonly variants = signal<Item[]>([]);
  private readonly chosenId = signal<number | null>(null);
  /** The version that Play, My list and the episode list act on. */
  protected readonly item = computed<Item | null>(() => {
    const opened = this.opened();
    if (!opened) return null;
    return this.variants().find((variant) => variant.id === this.chosenId()) ?? opened;
  });
  protected readonly title = computed(() => {
    const opened = this.opened();
    return opened ? displayName(opened) : "";
  });
  protected readonly isSeries = computed(() => {
    const item = this.opened();
    return !!item && kindOf(item) === "series";
  });
  protected readonly favorite = computed(() => {
    const item = this.item();
    return !!item && this.favorites.isFavorite(item);
  });
  protected readonly sourceName = computed(() => {
    const item = this.item();
    return item?.source_id != null ? (this.memory.Sources.get(item.source_id)?.name ?? "") : "";
  });

  protected readonly seasons = signal<Load<Channel[]>>({ status: "loading" });
  protected readonly seasonId = signal<number | null>(null);
  protected readonly episodes = signal<Load<Channel[]>>({ status: "loading" });
  protected readonly firstEpisode = computed(() => {
    const episodes = this.episodes();
    return episodes.status === "ready" ? episodes.value[0] : undefined;
  });
  protected readonly seasonName = computed(() => {
    const seasons = this.seasons();
    if (seasons.status !== "ready") return "";
    return seasons.value.find((season) => season.id === this.seasonId())?.name ?? "";
  });

  constructor() {
    // Opening and closing: load what the sheet needs and move focus with it.
    effect(() => {
      const item = this.opened();
      const element = this.sheet()?.nativeElement ?? null;
      untracked(() => {
        this.focus.scope.set(item ? element : null);
        if (item && element) {
          this.variants.set([]);
          this.chosenId.set(item.id ?? null);
          this.loadVariants(item);
          if (kindOf(item) === "series") this.loadSeasons(item);
          requestAnimationFrame(() => this.focus.focus(this.focus.byKey("play", element) ?? this.focus.focusables(element)[0]));
        }
      });
    });
    let wasOpen = false;
    effect(() => {
      const open = !!this.opened();
      if (wasOpen && !open) {
        const key = this.details.openerKey;
        requestAnimationFrame(() =>
          this.focus.focus(this.focus.byKey(key) ?? this.focus.first('[data-zone="content"]')),
        );
      }
      wasOpen = open;
    });
  }

  /** Asks for the other versions, unless the list already said there is only one. */
  private async loadVariants(item: Item) {
    if (item.variant_count === 1) return;
    const token = this.variantGuard.next();
    try {
      const variants = await this.catalog.variants(item);
      if (this.variantGuard.isCurrent(token) && this.opened() === item && variants.length > 1) {
        this.variants.set(variants);
      }
    } catch (e) {
      // The sheet works without the picker; the opened version stays playable.
      console.error(e);
    }
  }

  protected chooseVariant(variant: Item) {
    if (variant.id === this.chosenId()) return;
    this.chosenId.set(variant.id ?? null);
    if (kindOf(variant) === "series") this.loadSeasons(variant);
  }

  protected variantLabel(variant: Item): string {
    return variant.variant_label?.trim() || "Standard";
  }

  protected retry() {
    const item = this.item();
    if (!item) return;
    if (this.seasons().status === "error") this.loadSeasons(item);
    else if (this.seasonId() != null) this.loadEpisodes(item, this.seasonId()!);
  }

  private async loadSeasons(series: Channel) {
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
    const series = this.item();
    if (!series || id === this.seasonId()) return;
    this.seasonId.set(id);
    this.loadEpisodes(series, id);
  }

  private async loadEpisodes(series: Channel, seasonId: number) {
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
    const item = this.item();
    if (item) this.player.play(item);
  }

  protected playEpisode(episode: Channel) {
    // The bar shows the series with the episode beside it.
    this.player.play(episode, undefined, this.title() || undefined);
  }

  protected toggleFavorite() {
    const item = this.item();
    if (item) this.favorites.toggle(item);
  }
}
