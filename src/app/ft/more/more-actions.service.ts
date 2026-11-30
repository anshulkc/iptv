import { Injectable, inject } from "@angular/core";
import { Router } from "@angular/router";
import { ErrorService } from "../../error.service";
import { ToastService } from "../../toast/toast.service";
import type { ItemAction } from "../actions/item-actions.service";
import type { ItemContext } from "../actions/action-menu.service";
import { CatalogService } from "../data/catalog.service";
import { Item, kindOf } from "../models";
import { tidyCategory } from "../ui/describe";
import { MoreDataService } from "./more-data.service";
import { MoreSubjectService } from "./more-subject.service";
import { RestreamService } from "./restream.service";

/**
 * The entries the pages in this folder add to an item's action menu.
 * ItemActionsService appends them, so they show wherever an item does.
 */
@Injectable({ providedIn: "root" })
export class MoreActionsService {
  private data = inject(MoreDataService);
  private catalog = inject(CatalogService);
  private toast = inject(ToastService);
  private error = inject(ErrorService);
  private router = inject(Router);
  private subject = inject(MoreSubjectService);
  private restream = inject(RestreamService);

  actionsFor(item: Item, _key: string | null, _context: ItemContext = {}): ItemAction[] {
    const actions: ItemAction[] = [];
    const kind = kindOf(item);
    if (kind === "live" && item.id != null && item.url) {
      actions.push({
        id: "restream",
        label: this.restream.isActive(item) ? "Re-stream (on air)" : "Re-stream",
        run: () => this.open(item, `/restream/${item.id}`),
      });
    }
    const categoryId = item.group_id;
    const categoryName = categoryId != null ? this.catalog.categoryNames().get(categoryId) : undefined;
    if (categoryId != null && categoryName) {
      const shown = tidyCategory(categoryName, kind !== "live") || categoryName;
      actions.push({ id: "hide-category", label: `Hide category “${shown}”`, run: () => this.hideCategory(categoryId, shown) });
    }
    return actions;
  }

  /** Opens one of this folder's pages for an item. */
  private open(item: Item, path: string) {
    this.subject.set(item);
    this.router.navigateByUrl(path);
  }

  private async hideCategory(id: number, name: string) {
    try {
      await this.data.setCategoryHidden(id, true);
      this.toast.success(`Category “${name}” hidden. Show it again under Hidden categories.`);
    } catch (e) {
      this.error.handleError(e, `Could not hide the category “${name}”`);
    }
  }
}
