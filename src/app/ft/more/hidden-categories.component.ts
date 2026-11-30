import { ChangeDetectionStrategy, Component, computed, inject, signal } from "@angular/core";
import { ErrorService } from "../../error.service";
import { MemoryService } from "../../memory.service";
import { GroupComponent, LinesSkeletonComponent, NoticeComponent } from "../ui/blocks";
import { tidyCategory } from "../ui/describe";
import { NavLineComponent } from "../ui/items";
import { HiddenCategory, MoreDataService } from "./more-data.service";
import { useMorePage } from "./more-page";

interface Row extends HiddenCategory {
  label: string;
  source: string;
}

/**
 * The categories the user has hidden, each with a way to show it again.
 * A category shown again stays on the page, marked, until the page is left:
 * the list does not jump, and hiding it again is one step.
 */
@Component({
  selector: "ft-hidden-categories",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GroupComponent, NavLineComponent, LinesSkeletonComponent, NoticeComponent],
  template: `
    <ft-group label="Hidden categories" [sub]="sub()">
      <button ftNav k="bk" (click)="page.back('/')">← Back to your things</button>
      @switch (status()) {
        @case ("loading") {
          <ft-lines-skeleton [count]="3" />
        }
        @case ("error") {
          <ft-notice message="The hidden categories could not be loaded." (retry)="load()" />
        }
        @default {
          @for (row of rows(); track row.id) {
            <div class="ft-ln ft-ln-static" [class.ft-gone]="!shownAgain().has(row.id)">
              <span class="ft-tt ft-tt-name">{{ row.label }}</span>
              <span class="ft-mm" role="status">{{ shownAgain().has(row.id) ? "Shown again" : row.source }}</span>
              <button type="button" data-f [attr.data-k]="'hc' + row.id" class="ft-act" [disabled]="busy() === row.id" [attr.aria-label]="(shownAgain().has(row.id) ? 'Hide ' : 'Unhide ') + row.label" (click)="toggle(row)">
                {{ shownAgain().has(row.id) ? "Hide again" : "Unhide" }}
              </button>
            </div>
          } @empty {
            <p class="ft-fix">No category is hidden. Hide one from the menu of any item in it; its items then stay out of lists and search.</p>
          }
        }
      }
    </ft-group>
  `,
  styles: `
    .ft-ln-static {
      min-height: 2.9rem;
    }
    .ft-ln-static .ft-tt {
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  `,
  host: { class: "block", "(keydown)": "page.onKey($event, leave)" },
})
export class HiddenCategoriesComponent {
  private data = inject(MoreDataService);
  private error = inject(ErrorService);
  private memory = inject(MemoryService);
  protected readonly page = useMorePage();
  protected readonly leave = () => this.page.back("/");

  protected readonly status = signal<"loading" | "ready" | "error">("loading");
  private readonly categories = signal<HiddenCategory[]>([]);
  /** Shown again since the page was opened. */
  protected readonly shownAgain = signal<ReadonlySet<number>>(new Set());
  protected readonly busy = signal<number | null>(null);

  protected readonly rows = computed<Row[]>(() => {
    const several = this.memory.Sources.size > 1;
    return this.categories().map((category) => ({
      ...category,
      label: tidyCategory(category.name) || category.name,
      source: several && category.sourceId != null ? (this.memory.Sources.get(category.sourceId)?.name ?? "") : "",
    }));
  });
  protected readonly sub = computed(() => {
    const hidden = this.categories().length - this.shownAgain().size;
    return this.status() === "ready" && this.categories().length ? `${hidden.toLocaleString()} hidden` : "";
  });

  constructor() {
    this.load();
  }

  protected async load() {
    this.status.set("loading");
    try {
      this.categories.set(await this.data.hiddenCategories());
      this.shownAgain.set(new Set());
      this.status.set("ready");
    } catch (e) {
      console.error(e);
      this.status.set("error");
    }
  }

  protected async toggle(row: Row) {
    if (this.busy() != null) return;
    const hide = this.shownAgain().has(row.id);
    this.busy.set(row.id);
    try {
      await this.data.setCategoryHidden(row.id, hide);
      const next = new Set(this.shownAgain());
      if (hide) next.delete(row.id);
      else next.add(row.id);
      this.shownAgain.set(next);
    } catch (e) {
      this.error.handleError(e, `Could not ${hide ? "hide" : "unhide"} “${row.label}”`);
    } finally {
      this.busy.set(null);
      // A disabled button loses focus; give it back.
      this.page.focus("hc" + row.id);
    }
  }
}
