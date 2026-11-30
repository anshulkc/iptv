import { ScrollingModule, CdkVirtualScrollViewport } from "@angular/cdk/scrolling";
import {
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  OnDestroy,
  computed,
  effect,
  inject,
  input,
  output,
  signal,
  untracked,
  viewChild,
} from "@angular/core";
import { Item, kindOf } from "../models";
import { CollectionLayout, NoticeComponent } from "./blocks";
import { ChannelRowComponent, PosterComponent, TileComponent } from "./items";
import { PagedWindow } from "./paged-window";

/** Fetches a slice of the list; `total` is expected when it was asked for. */
export type RangeLoader = (
  offset: number,
  limit: number,
  includeTotal: boolean,
) => Promise<{ items: Item[]; total?: number }>;

const PAGE_SIZE = 120;
const MAX_PAGES = 12;

interface Cell {
  index: number;
  item: Item | undefined;
}

/**
 * A long list drawn as a window: only the rows near the visible part exist
 * in the page, and only a bounded number of items are held in memory,
 * however long the list is. The scrollbar represents the whole list.
 *
 * It uses the same layouts and item components as ft-collection. The number
 * of columns and the gaps are read from the layout's CSS, so restyling the
 * layout needs no change here.
 *
 * The scrolling element is the nearest ancestor with cdkVirtualScrollingElement.
 */
@Component({
  selector: "ft-virtual-collection",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ScrollingModule, TileComponent, PosterComponent, ChannelRowComponent, NoticeComponent],
  templateUrl: "./virtual-collection.component.html",
  host: { class: "block" },
})
export class VirtualCollectionComponent implements OnDestroy {
  /** A new function restarts the list from the top. */
  readonly load = input.required<RangeLoader>();
  readonly layout = input.required<CollectionLayout>();
  /** Focus key prefix; keys must be unique on the page. */
  readonly k = input.required<string>();
  /** The size of the whole list, once known. */
  readonly totalChange = output<number>();

  private readonly viewport = viewChild(CdkVirtualScrollViewport);
  private readonly probe = viewChild.required<ElementRef<HTMLElement>>("probe");
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);

  protected readonly status = signal<"loading" | "ready" | "error">("loading");
  protected readonly total = signal(0);
  protected readonly columns = signal(1);
  protected readonly rowGap = signal(0);
  /** Height of one row including the gap below it, in pixels. */
  protected readonly rowHeight = signal(96);
  /** Bumped whenever a page arrives, so the rows on screen re-read their items. */
  private readonly version = signal(0);
  private window = new PagedWindow<Item>(PAGE_SIZE, MAX_PAGES);
  private generation = 0;
  private resize?: ResizeObserver;
  private rangeSub?: { unsubscribe(): void };

  protected readonly gridClass = computed(() => {
    switch (this.layout()) {
      case "rows":
        return "ft-rows";
      case "tiles":
        return "ft-tiles";
      default:
        return "ft-grid";
    }
  });
  protected readonly probeSlots = Array.from({ length: 48 });
  protected readonly skeletonRows = Array.from({ length: 4 });
  protected readonly rowIndexes = computed(() => {
    const rows = Math.ceil(this.total() / this.columns());
    return Array.from({ length: rows }, (_, i) => i);
  });
  protected readonly kind = kindOf;

  constructor() {
    // A new loader (another category, say): start over.
    effect(() => {
      const load = this.load();
      untracked(() => this.restart(load));
    });
    // Columns and gaps come from the layout's own CSS, measured on a hidden copy.
    effect(() => {
      const probe = this.probe().nativeElement;
      this.resize?.disconnect();
      this.resize = new ResizeObserver(() => this.measureSoon());
      this.resize.observe(probe);
      this.measure();
    });
    // Rows that just got their items may show the real item height for the first time.
    effect(() => {
      this.version();
      this.status();
      untracked(() => this.measureSoon());
    });
    // Fetch what the rendered rows need.
    effect(() => {
      const viewport = this.viewport();
      this.rangeSub?.unsubscribe();
      if (!viewport) return;
      this.rangeSub = viewport.renderedRangeStream.subscribe((range) => {
        const columns = this.columns();
        this.ensure(range.start * columns, range.end * columns);
      });
    });
  }

  ngOnDestroy() {
    this.resize?.disconnect();
    this.rangeSub?.unsubscribe();
  }

  private measure() {
    const style = getComputedStyle(this.probe().nativeElement);
    const columns = style.gridTemplateColumns.split(" ").filter((part) => part && part !== "none").length || 1;
    const gap = parseFloat(style.rowGap) || 0;
    this.columns.set(columns);
    this.rowGap.set(gap);
    // One real item (not a placeholder) gives the height of a row.
    const item = this.host.nativeElement.querySelector<HTMLElement>("[data-row] > :not([data-placeholder])");
    const height = item?.getBoundingClientRect().height ?? 0;
    if (height > 1) this.rowHeight.set(Math.round((height + gap) * 100) / 100);
  }

  private measureSoon() {
    requestAnimationFrame(() => this.measure());
  }

  private async restart(load: RangeLoader) {
    const generation = ++this.generation;
    this.window = new PagedWindow<Item>(PAGE_SIZE, MAX_PAGES);
    this.status.set("loading");
    this.total.set(0);
    this.window.markLoading(0);
    try {
      const first = await load(0, PAGE_SIZE, true);
      if (generation !== this.generation) return;
      this.window.store(0, first.items);
      const total = first.total ?? first.items.length;
      this.total.set(total);
      this.totalChange.emit(total);
      this.status.set("ready");
      this.version.update((v) => v + 1);
      this.viewport()?.scrollToIndex(0);
    } catch (e) {
      if (generation !== this.generation) return;
      console.error(e);
      this.status.set("error");
    }
  }

  protected retry() {
    this.restart(this.load());
  }

  private ensure(start: number, end: number) {
    if (this.status() !== "ready") return;
    const generation = this.generation;
    const load = this.load();
    for (const page of this.window.missing(start, Math.min(end, this.total()))) {
      this.window.markLoading(page);
      load(this.window.offsetOf(page), PAGE_SIZE, false).then(
        (range) => {
          if (generation !== this.generation) return;
          this.window.store(page, range.items);
          this.version.update((v) => v + 1);
        },
        (e) => {
          console.error(e);
          if (generation === this.generation) this.window.markFailed(page);
        },
      );
    }
  }

  /** The items of one row; undefined ones are drawn as placeholders. */
  protected cells(row: number): Cell[] {
    this.version();
    const columns = this.columns();
    const start = row * columns;
    const end = Math.min(start + columns, this.total());
    const cells: Cell[] = [];
    for (let index = start; index < end; index++) cells.push({ index, item: this.window.get(index) });
    return cells;
  }

  protected trackRow(_index: number, row: number) {
    return row;
  }
}
