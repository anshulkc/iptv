import { Injectable, inject } from "@angular/core";
import { CatalogService } from "../data/catalog.service";
import { Item } from "../models";

/**
 * The item a page of this folder was opened for. A menu entry sets it and
 * navigates; the page reads it by the id in its address. After a reload it
 * is asked from the backend instead.
 */
@Injectable({ providedIn: "root" })
export class MoreSubjectService {
  private catalog = inject(CatalogService);
  private item: Item | null = null;

  set(item: Item) {
    this.item = item;
  }

  async get(id: number): Promise<Item | null> {
    if (this.item?.id === id) return this.item;
    if (!Number.isInteger(id)) return null;
    // The versions of a title include the title itself.
    const variants = await this.catalog.variants({ id } as Item);
    return variants.find((variant) => variant.id === id) ?? null;
  }
}
