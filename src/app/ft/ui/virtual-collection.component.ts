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
import { Item } from "../models";
import { CollectionLayout, LinesSkeletonComponent, NoticeComponent } from "./blocks";
import { DetailsService } from "../details/details.service";
import { ItemDetailsComponent } from "../details/item-details.component";
import { LineComponent, PosterComponent } from "./items";
import { PagedWindow } from "./paged-window";

/** Fetches a slice of the list; `total` is expected when it was asked for. */
export type RangeLoader = (
  offset: number,
  limit: number,
  includeTotal: boolean,
) => Promise<{ items: Item[]; total?: number }>;

const PAGE_SIZE = 120;
const MAX_PAGES = 12;
/** Rows kept rendered beyond each edge of the visible part, in viewport heights. */
const OVERSCAN = 1;

interface Cell {
  index: number;
  item: Item | undefined;
}

/**
 * A long list drawn as a window: only the rows near the visible part exist
 * in the page, and only a bounded number of items are held in memory,
 * however long the list is. The page's scrollbar represents the whole list.
 *
 * Rows have one height, except that one row may be taller: a line that is
 * expanded (its details shown under it) pushes the rows below it down, and
 * stays rendered while it is open.
 *
 * The number of columns and the gaps are read from the layout's CSS, so
 * restyling a layout needs no change here. The scrolling element is the
 * nearest ancestor marked data-scroller.
 */
@Component({
  selector: "ft-virtual-collection",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [LineComponent, PosterComponent, ItemDetailsComponent, LinesSkeletonComponent, NoticeComponent],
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

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  protected readonly details = inject(DetailsService);
  private readonly probe = viewChild.required<ElementRef<HTMLElement>>("probe");
  private readonly body = viewChild<ElementRef<HTMLElement>>("body");

  protected readonly status = signal<"loading" | "ready" | "error">("loading");
  protected readonly total = signal(0);
  protected readonly columns = signal(1);
  protected readonly rowGap = signal(0);
  /** Height of one ordinary row including the gap below it, in pixels. */
  protected readonly rowHeight = signal(48);
  /** The row that is taller than the others, and by how much. */
  private readonly expanded = signal<{ row: number; extra: number } | null>(null);
  /** First and one-past-last row to render. */
  private readonly range = signal({ start: 0, end: 0 });
  /** Bumped whenever a page arrives, so the rows on screen re-read their items. */
  private readonly version = signal(0);
  private window = new PagedWindow<Item>(PAGE_SIZE, MAX_PAGES);
  private generation = 0;
  private scroller: HTMLElement | null = null;
  private resize = new ResizeObserver((entries) => this.onResize(entries));
  private frame = 0;
  private readonly onScroll = () => this.schedule();

  protected readonly gridClass = computed(() => (this.layout() === "posters" ? "ft-posters" : "ft-lines"));
  protected readonly probeSlots = Array.from({ length: 48 });
  protected readonly rowCount = computed(() => Math.ceil(this.total() / this.columns()));
  /** Height of the whole list. */
  protected readonly height = computed(
    () => this.rowCount() * this.rowHeight() + (this.expanded()?.extra ?? 0),
  );
  /** Rows to render: the window, plus the expanded row wherever it is. */
  protected readonly rows = computed(() => {
    const { start, end } = this.range();
    const last = Math.min(end, this.rowCount());
    const rows: number[] = [];
    for (let row = Math.max(0, start); row < last; row++) rows.push(row);
    const pinned = this.expanded()?.row;
    if (pinned != null && pinned < this.rowCount() && (pinned < start || pinned >= last)) {
      rows.push(pinned);
      rows.sort((a, b) => a - b);
    }
    return rows;
  });

  constructor() {
    // A new loader (another category, another query): start over.
    effect(() => {
      const load = this.load();
      untracked(() => this.restart(load));
    });
    // Columns and gaps come from the layout's own CSS, measured on a hidden copy.
    effect(() => {
      this.resize.observe(this.probe().nativeElement);
      this.measure();
    });
    // Follow the page's scrolling.
    effect((onCleanup) => {
      if (!this.body()) return;
      const scroller = this.host.nativeElement.closest<HTMLElement>("[data-scroller]");
      this.scroller = scroller;
      const target: HTMLElement | Window = scroller ?? window;
      target.addEventListener("scroll", this.onScroll, { passive: true });
      if (scroller) this.resize.observe(scroller);
      untracked(() => this.updateRange());
      onCleanup(() => target.removeEventListener("scroll", this.onScroll));
    });
    // Watch the rendered rows: one that grows is the expanded one.
    effect(() => {
      this.rows();
      this.version();
      untracked(() =>
        requestAnimationFrame(() => {
          const body = this.body()?.nativeElement;
          if (!body) return;
          for (const row of Array.from(body.children)) this.resize.observe(row);
          this.measureRows();
        }),
      );
    });
    // Fetch what the rendered rows need.
    effect(() => {
      const { start, end } = this.range();
      const columns = this.columns();
      this.status();
      untracked(() => this.ensure(start * columns, end * columns));
    });
    // Anything that changes where rows are changes which are visible.
    effect(() => {
      this.rowHeight();
      this.total();
      this.columns();
      this.expanded();
      untracked(() => this.updateRange());
    });
  }

  ngOnDestroy() {
    this.resize.disconnect();
    cancelAnimationFrame(this.frame);
  }

  private schedule() {
    cancelAnimationFrame(this.frame);
    this.frame = requestAnimationFrame(() => this.updateRange());
  }

  private onResize(entries: ResizeObserverEntry[]) {
    if (entries.some((entry) => entry.target === this.probe().nativeElement)) this.measure();
    this.measureRows();
    this.schedule();
  }

  private measure() {
    const style = getComputedStyle(this.probe().nativeElement);
    const columns = style.gridTemplateColumns.split(" ").filter((part) => part && part !== "none").length || 1;
    this.columns.set(columns);
    this.rowGap.set(parseFloat(style.rowGap) || 0);
  }

  /** Reads the ordinary row height and finds the expanded row, from the rows in the page. */
  private measureRows() {
    const body = this.body()?.nativeElement;
    if (!body) return;
    const gap = this.rowGap();
    let expanded: { row: number; extra: number } | null = null;
    let ordinary = 0;
    for (const element of Array.from(body.children) as HTMLElement[]) {
      const height = element.getBoundingClientRect().height;
      if (element.querySelector("[data-expansion]")) {
        expanded = { row: Number(element.dataset["row"]), extra: height };
      } else if (!ordinary && height > 1 && !element.querySelector("[data-placeholder]")) {
        ordinary = height;
      }
    }
    if (ordinary) this.rowHeight.set(Math.round((ordinary + gap) * 100) / 100);
    if (expanded) expanded.extra = Math.max(0, Math.round((expanded.extra + gap - this.rowHeight()) * 100) / 100);
    const before = this.expanded();
    if (before?.row !== expanded?.row || before?.extra !== expanded?.extra) this.expanded.set(expanded);
  }

  /** The top of a row inside the list, in pixels. */
  protected rowTop(row: number): number {
    const expanded = this.expanded();
    return row * this.rowHeight() + (expanded && row > expanded.row ? expanded.extra : 0);
  }

  /** The row at a pixel offset inside the list. */
  private rowAt(offset: number): number {
    const height = this.rowHeight();
    const expanded = this.expanded();
    if (expanded) {
      const below = (expanded.row + 1) * height + expanded.extra;
      if (offset >= below) return Math.floor((offset - expanded.extra) / height);
      if (offset >= (expanded.row + 1) * height) return expanded.row;
    }
    return Math.floor(offset / height);
  }

  private updateRange() {
    const body = this.body()?.nativeElement;
    if (!body || this.status() !== "ready") return;
    const view = this.scroller
      ? this.scroller.getBoundingClientRect()
      : new DOMRect(0, 0, window.innerWidth, window.innerHeight);
    // How far the top of the visible part is into the list.
    const offset = view.top - body.getBoundingClientRect().top;
    const overscan = view.height * OVERSCAN;
    const start = Math.max(0, this.rowAt(offset - overscan));
    const end = Math.min(this.rowCount(), this.rowAt(offset + view.height + overscan) + 1);
    const now = this.range();
    if (now.start !== start || now.end !== end) this.range.set({ start, end: Math.max(start, end) });
  }

  private async restart(load: RangeLoader) {
    const generation = ++this.generation;
    this.window = new PagedWindow<Item>(PAGE_SIZE, MAX_PAGES);
    this.status.set("loading");
    this.total.set(0);
    this.expanded.set(null);
    this.range.set({ start: 0, end: 0 });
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
      requestAnimationFrame(() => this.updateRange());
    } catch (e) {
      if (generation !== this.generation) return;
      console.error(e);
      this.status.set("error");
    }
  }

  /** Brings the item at this position to the top of the visible part. */
  scrollToIndex(index: number) {
    const body = this.body()?.nativeElement;
    if (!body) return;
    const row = Math.floor(Math.max(0, Math.min(index, this.total() - 1)) / this.columns());
    const top = this.rowTop(row);
    if (this.scroller) {
      const offset = body.getBoundingClientRect().top - this.scroller.getBoundingClientRect().top + this.scroller.scrollTop;
      this.scroller.scrollTop = offset + top - 8;
    } else {
      window.scrollTo({ top: body.getBoundingClientRect().top + window.scrollY + top - 8 });
    }
  }

  /** The focusable element of the item at this position, once it is rendered and loaded. */
  elementAt(index: number): HTMLElement | null {
    const columns = this.columns();
    const row = this.body()?.nativeElement.querySelector<HTMLElement>(`[data-row="${Math.floor(index / columns)}"]`);
    return row?.children[index % columns]?.querySelector<HTMLElement>("[data-f]") ?? null;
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

  /** In the poster view: the card of this row whose details are open, if any. */
  protected openIn(row: number): { item: Item; key: string } | null {
    const open = this.details.open();
    if (!open || this.layout() !== "posters") return null;
    for (const cell of this.cells(row)) {
      if (cell.item && this.k() + cell.item.id === open.key) return { item: open.item, key: open.key };
    }
    return null;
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
}
