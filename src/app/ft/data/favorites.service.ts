import { Injectable, inject, signal } from "@angular/core";
import { ErrorService } from "../../error.service";
import { Channel } from "../../models/channel";
import { CatalogService } from "./catalog.service";

/**
 * Favourite state for the new screens. A toggle shows at once and is
 * confirmed by the backend afterwards; if the backend refuses, it is undone.
 */
@Injectable({ providedIn: "root" })
export class FavoritesService {
  private catalog = inject(CatalogService);
  private error = inject(ErrorService);
  /** Changes made in this session, by channel id, over what the lists returned. */
  private readonly changes = signal<ReadonlyMap<number, boolean>>(new Map());
  private pending = new Set<number>();

  isFavorite(channel: Channel): boolean {
    return this.changes().get(channel.id!) ?? !!channel.favorite;
  }

  async toggle(channel: Channel): Promise<void> {
    const id = channel.id;
    if (id == null || this.pending.has(id)) return;
    const before = this.isFavorite(channel);
    this.pending.add(id);
    this.set(id, !before);
    try {
      await this.catalog.setFavorite(channel, !before);
    } catch (e) {
      this.set(id, before);
      this.error.handleError(e, `Could not update favourites for "${channel.name}"`);
    }
    this.pending.delete(id);
  }

  private set(id: number, favorite: boolean) {
    const next = new Map(this.changes());
    next.set(id, favorite);
    this.changes.set(next);
  }
}
