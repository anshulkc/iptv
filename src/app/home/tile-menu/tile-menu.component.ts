import { Component, ElementRef, ViewChild, ChangeDetectionStrategy, inject } from "@angular/core";
import { MatMenuTrigger, MatMenu, MatMenuContent, MatMenuItem } from "@angular/material/menu";
import { take } from "rxjs";
import { MemoryService } from "../../memory.service";
import { MediaType } from "../../models/mediaType";
import { ViewMode } from "../../models/viewMode";
import type { ChannelTileComponent } from "../../channel-tile/channel-tile.component";

export interface TileMenuRequest {
  tile: ChannelTileComponent;
  /** Viewport coordinates the menu should open at. */
  x: number;
  y: number;
}

/**
 * The single action menu shared by every tile in the grid. Tiles ask for it
 * with a TileMenuRequest; the actions themselves still live on the tile.
 */
@Component({
    selector: "app-tile-menu",
    templateUrl: "./tile-menu.component.html",
    changeDetection: ChangeDetectionStrategy.Eager,
    imports: [MatMenuTrigger, MatMenu, MatMenuContent, MatMenuItem]
})
export class TileMenuComponent {
  private memory = inject(MemoryService);

  @ViewChild(MatMenuTrigger, { static: true }) trigger!: MatMenuTrigger;
  @ViewChild("anchor", { static: true }) anchor!: ElementRef<HTMLElement>;
  readonly viewModeEnum = ViewMode;
  tile?: ChannelTileComponent;
  isFavorite = false;
  isHidden = false;
  downloading = false;

  open(request: TileMenuRequest) {
    const current = this.memory.currentContextMenu;
    if (current?.menuOpen) {
      current.closeMenu();
      if (current === this.trigger) {
        // The trigger only reports closed once the menu's content is detached.
        this.trigger.menuClosed.pipe(take(1)).subscribe(() => this.show(request));
        return;
      }
    }
    this.show(request);
  }

  private show(request: TileMenuRequest) {
    const channel = request.tile.channel();
    if (!channel) return;
    this.tile = request.tile;
    this.isFavorite = !!channel.favorite;
    this.isHidden = !!channel.hidden;
    this.downloading = request.tile.isDownloading();
    // Set directly so the overlay is positioned from the new coordinates
    // without waiting for a change detection pass.
    const style = this.anchor.nativeElement.style;
    style.left = `${request.x}px`;
    style.top = `${request.y}px`;
    this.memory.currentContextMenu = this.trigger;
    this.trigger.openMenu();
  }

  isGroupOrSeason(tile: ChannelTileComponent): boolean {
    const type = tile.channel()?.media_type;
    return type == MediaType.group || type == MediaType.season;
  }

  onClosed() {
    // Hand focus back to the tile so arrow keys continue from where they were.
    // Not when the chosen action opened a dialog, which manages its own focus.
    if (!this.tile || document.querySelector("ngb-modal-window")) return;
    this.memory.SetFocus.next(this.tile.id());
    this.tile.focusTile();
  }
}
