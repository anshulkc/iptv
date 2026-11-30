import { ChangeDetectionStrategy, Component, computed, inject, output } from "@angular/core";
import { Channel } from "../../models/channel";
import { ActivationService } from "../activation.service";
import { FT_OPTIONS } from "../ft-options";
import { KIND_LABEL, KIND_TAB, MEDIA_KINDS, MediaKind, TAB_KIND, TabId, kindOf } from "../models";
import { ArtComponent } from "../ui/art.component";
import { HlComponent } from "../ui/hl.component";
import { ChannelRowComponent, PosterComponent } from "../ui/items";
import { SearchService } from "./search.service";

interface GroupView {
  kind: MediaKind;
  tab: Exclude<TabId, "home">;
  label: string;
  /** Count as shown, for example "12" or "36+". */
  count: string;
  /** Items shown in the grouped view (the top result is not repeated). */
  items: Channel[];
  showAll: boolean;
}

/** The search results page: it replaces the routed page while a query is typed. */
@Component({
  selector: "ft-search-view",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ArtComponent, HlComponent, ChannelRowComponent, PosterComponent],
  templateUrl: "./search-view.component.html",
})
export class SearchViewComponent {
  protected search = inject(SearchService);
  protected activation = inject(ActivationService);
  /** Leave search for a section, optionally on one category. */
  readonly goTo = output<{ tab: Exclude<TabId, "home">; categoryId?: number }>();
  readonly showAll = output<void>();
  /** Run one of the recent searches. */
  readonly recent = output<string>();

  protected readonly kindOf = kindOf;
  protected readonly labels = KIND_LABEL;
  protected readonly sections: Exclude<TabId, "home">[] = ["live", "movies", "series"];
  protected readonly skeleton = Array.from({ length: 8 });

  readonly result = this.search.result;
  /** The kind the results are limited to, or null for all kinds. */
  readonly scopeKind = computed<MediaKind | null>(() => {
    const scope = this.search.scope();
    return scope === "home" ? null : TAB_KIND[scope];
  });
  readonly totalAll = computed(() => {
    const result = this.result();
    return result ? MEDIA_KINDS.reduce((sum, kind) => sum + result.groups[kind].total, 0) : 0;
  });
  readonly nothingFound = computed(() => {
    const result = this.result();
    return !!result && this.totalAll() === 0 && result.categories.length === 0;
  });
  readonly typed = computed(() => this.search.query().trim());

  /** Groups of the "all" view: the kind of the top result first, empty kinds left out. */
  readonly groups = computed<GroupView[]>(() => {
    const result = this.result();
    if (!result) return [];
    const top = result.top;
    const topKind = top ? kindOf(top) : undefined;
    return MEDIA_KINDS.map((kind): GroupView => {
      const group = result.groups[kind];
      const rest = group.items.filter((item) => item !== top);
      const limit = kind === "live" ? FT_OPTIONS.groupedLiveResults : rest.length;
      return {
        kind,
        tab: KIND_TAB[kind],
        label: KIND_LABEL[kind],
        count: group.total + (group.totalIsLowerBound ? "+" : ""),
        items: rest.slice(0, limit),
        showAll: group.total > (kind === "live" ? FT_OPTIONS.groupedLiveResults : 1),
      };
    })
      .filter((group) => group.items.length > 0)
      .sort((a, b) => Number(b.kind === topKind) - Number(a.kind === topKind));
  });

  readonly scoped = computed(() => {
    const result = this.result();
    const kind = this.scopeKind();
    return result && kind ? result.groups[kind] : null;
  });

  protected plural(count: number, word: string, more = false): string {
    return `${count}${more ? "+" : ""} ${word}${count === 1 && !more ? "" : "s"}`;
  }

  protected topLine(top: Channel): string {
    const kind = kindOf(top);
    return kind === "live" ? "Live channel" : kind === "movie" ? "Movie" : "Series";
  }
}
