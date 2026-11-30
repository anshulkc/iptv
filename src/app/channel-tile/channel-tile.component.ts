import { AfterViewInit, ChangeDetectionStrategy, ChangeDetectorRef, Component, ElementRef, OnChanges, OnDestroy, Renderer2, SimpleChanges, ViewChild, inject, input, output } from "@angular/core";
import { Channel } from "../models/channel";
import { MemoryService } from "../memory.service";
import { MediaType } from "../models/mediaType";
import { invoke } from "@tauri-apps/api/core";
import { ToastService } from "../toast/toast.service";
import { ErrorService } from "../error.service";
import { NgbModal } from "@ng-bootstrap/ng-bootstrap";
import { EditChannelModalComponent } from "../edit-channel-modal/edit-channel-modal.component";
import { EditGroupModalComponent } from "../edit-group-modal/edit-group-modal.component";
import { DeleteGroupModalComponent } from "../delete-group-modal/delete-group-modal.component";
import { EpgModalComponent } from "../epg-modal/epg-modal.component";
import { EPG } from "../models/epg";
import { RestreamModalComponent } from "../restream-modal/restream-modal.component";
import { DownloadService } from "../download.service";
import { Download } from "../models/download";
import { Subscription, take } from "rxjs";
import { save } from "@tauri-apps/plugin-dialog";
import { CHANNEL_EXTENSION, GROUP_EXTENSION, RECORD_EXTENSION } from "../models/extensions";
import { getDateFormatted, getExtension, sanitizeFileName } from "../utils";
import { NodeType, fromMediaType } from "../models/nodeType";

import { ViewMode } from "../models/viewMode";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { nameInitials, tileImageUrl } from "./tile-image";
import type { TileMenuRequest } from "../home/tile-menu/tile-menu.component";

@Component({
    selector: "app-channel-tile",
    templateUrl: "./channel-tile.component.html",
    styleUrl: "./channel-tile.component.css",
    // Every state change that does not come from an @Input or from an event in
    // this component's own template must call changed().
    changeDetection: ChangeDetectionStrategy.OnPush
})
export class ChannelTileComponent implements OnChanges, OnDestroy, AfterViewInit {
  memory = inject(MemoryService);
  private toastr = inject(ToastService);
  private error = inject(ErrorService);
  private modal = inject(NgbModal);
  private el = inject(ElementRef);
  private renderer = inject(Renderer2);
  private download = inject(DownloadService);
  private cdr = inject(ChangeDetectorRef);

  readonly channel = input<Channel>();
  readonly id = input.required<number>();
  readonly viewMode = input<number>(0);
  /** Asks the grid to open the shared action menu for this tile. */
  readonly openMenu = output<TileMenuRequest>();
  @ViewChild("tile", { static: true }) tileElement!: ElementRef<HTMLElement>;
  sourceName = "";
  /** What the tile image loads right now; undefined shows the initials. */
  imageUrl?: string;
  initials = "";
  starting: boolean = false;
  subscriptions: Subscription[] = [];
  fade = false;

  ngOnChanges(changes: SimpleChanges): void {
    if (changes["channel"]) {
      this.imageUrl = tileImageUrl(this.channel()?.image);
      const channel = this.channel();
      this.initials = nameInitials(channel?.name);
      this.sourceName = channel?.source_id
        ? this.memory.Sources.get(channel.source_id)?.name || ""
        : "";
      // A fresh row from the backend already reflects favourite/hidden state.
      if (!changes["channel"].firstChange) this.fade = false;
    }
  }

  /** Schedules a re-render after state changed outside the template. */
  private changed() {
    this.cdr.markForCheck();
  }

  focusTile() {
    const element = this.tileElement?.nativeElement;
    if (element?.isConnected) element.focus({ preventScroll: true });
  }

  ngAfterViewInit(): void {
    this.getExistingDownload();
  }

  setDownloadGradient(progress: number) {
    let element = this.el.nativeElement.querySelector(`#tile-${this.id()}`);
    let background = `linear-gradient(to right, green ${progress}%, #343a40 ${progress}%)`;
    this.renderer.setStyle(element, "background", background);
  }

  clearDownloadGradient() {
    let element = this.el.nativeElement.querySelector(`#tile-${this.id()}`);
    let background = "#343a40";
    this.renderer.setStyle(element, "background", background);
  }

  async click(record = false) {
    if (this.starting === true) {
      try {
        const channel = this.channel();
        await invoke("cancel_play", { sourceId: channel?.source_id, channelId: channel?.id });
      } catch (e) {
        this.error.handleError(e);
      }
      return;
    }
    const channel = this.channel();
    if (
      channel?.media_type == MediaType.serie ||
      channel?.media_type == MediaType.group ||
      channel?.media_type == MediaType.season
    ) {
      if (
        channel.media_type == MediaType.serie &&
        !this.memory.SeriesRefreshed.has(channel.id!)
      ) {
        this.memory.HideChannels.next(false);
        try {
          await invoke("get_episodes", { channel: channel });
          this.memory.SeriesRefreshed.set(channel.id!, true);
        } catch (e) {
          this.error.handleError(e, "Failed to fetch series");
        }
      }
      this.memory.SetNode.next({
        id:
          channel?.media_type == MediaType.serie
            ? parseInt(channel.url!)
            : channel.id!,
        name: channel.name!,
        type: fromMediaType(channel.media_type),
        sourceId: channel.source_id,
      });
      return;
    }
    let file = undefined;
    if (record && (this.memory.IsContainer || this.memory.AlwaysAskSave)) {
      file = await save({
        canCreateDirectories: true,
        title: "Select where to save recording",
        defaultPath: `${sanitizeFileName(channel?.name!)}_${getDateFormatted()}${RECORD_EXTENSION}`,
      });
      if (!file) return;
    }
    this.starting = true;
    this.changed();
    this.memory.SetFocus.next(this.id());
    // Recorded as playback starts, not after `play` resolves: that only
    // happens when the player closes, and the entry was lost if the app quit
    // first.
    invoke("add_last_watched", { id: channel?.id }).catch((e) => {
      console.error(e);
      this.error.handleError(e);
    });
    try {
      await invoke("play", { channel: channel, record: record, recordPath: file });
    } catch (e) {
      this.error.handleError(e);
    }
    this.starting = false;
    this.changed();
  }

  /**
   * Enter plays on key-up, but only if the key went down on this tile. When
   * Enter picks a menu entry or closes a dialog, focus returns here before
   * the key is released, and that release must not start playback.
   */
  enterArmed = false;

  onEnterDown(event: Event) {
    // Auto-repeat of a key that went down elsewhere does not count.
    this.enterArmed = !(event as KeyboardEvent).repeat;
  }

  onEnterUp() {
    if (!this.enterArmed) return;
    this.enterArmed = false;
    this.click();
  }

  /** Opens the action menu next to the tile, for keyboard and remote use. */
  openMenuFromKeyboard() {
    if (this.channel()?.media_type == MediaType.season) return;
    const rect = this.tileElement.nativeElement.getBoundingClientRect();
    this.openMenu.emit({ tile: this, x: rect.left + 24, y: rect.bottom - 8 });
  }

  onRightClick(event: MouseEvent) {
    if (this.channel()?.media_type == MediaType.season) return;
    event.preventDefault();
    this.openMenu.emit({ tile: this, x: event.clientX, y: event.clientY });
  }

  onImageError() {
    // A rewritten (smaller) URL gets one retry with the provider's own URL
    // before giving up and showing the initials.
    const original = this.channel()?.image?.trim();
    this.imageUrl = original && this.imageUrl !== original ? original : undefined;
  }

  /**
   * Favourite and hide are applied to the tile at once and confirmed by the
   * backend afterwards; if the backend refuses, the tile goes back to how it
   * was. `pendingToggle` keeps a second press from overlapping the first.
   */
  private pendingToggle = false;

  async favorite() {
    const channel = this.channel();
    if (!channel || this.pendingToggle) return;
    const wasFavorite = !!channel.favorite;
    const wasFaded = this.fade;
    this.pendingToggle = true;
    channel.favorite = !wasFavorite;
    if (this.viewMode() == ViewMode.Favorites) this.fade = wasFavorite;
    this.changed();
    try {
      await invoke(wasFavorite ? "unfavorite_channel" : "favorite_channel", {
        channelId: channel.id,
      });
      this.toastr.success(
        wasFavorite
          ? `Removed "${channel.name}" from favorites`
          : `Added "${channel.name}" to favorites`,
      );
    } catch (e) {
      channel.favorite = wasFavorite;
      this.fade = wasFaded;
      this.error.handleError(e, `Failed to add/remove "${channel.name}" to/from favorites`);
    }
    this.pendingToggle = false;
    this.changed();
  }

  async removeFromHistory() {
    try {
      await invoke("remove_from_history", { id: this.channel()!.id });
      this.memory.Refresh.next(false);
      this.toastr.success(`Removed "${this.channel()?.name}" from history`);
    } catch (e) {
      this.error.handleError(e, `Failed to remove "${this.channel()?.name}" from history`);
    }
  }

  async hide() {
    const channel = this.channel();
    if (!channel || this.pendingToggle) return;
    const isGroup = channel.media_type === MediaType.group;
    const wasHidden = !!channel.hidden;
    const wasFaded = this.fade;
    const hide = !wasHidden;
    this.pendingToggle = true;
    channel.hidden = hide;
    this.fade = this.viewMode() == ViewMode.Hidden ? !hide : hide;
    this.changed();
    try {
      await invoke(isGroup ? "hide_group" : "hide_channel", { id: channel.id, hidden: hide });
      this.toastr.success(`${hide ? "Hidden" : "Unhidden"} ${isGroup ? "group " : ""}"${channel.name}"`);
    } catch (e) {
      channel.hidden = wasHidden;
      this.fade = wasFaded;
      this.error.handleError(e, `Failed to hide/unhide "${channel.name}"`);
    }
    this.pendingToggle = false;
    this.changed();
  }

  async record() {
    await this.click(true);
  }

  isMovie() {
    return this.channel()?.media_type == MediaType.movie;
  }

  isLivestream() {
    return this.channel()?.media_type == MediaType.livestream;
  }

  isCustom(): boolean {
    return this.memory.CustomSourceIds!.has(this.channel()?.source_id!);
  }

  showEPG(): boolean {
    const channel = this.channel();
    return (
      channel?.media_type == MediaType.livestream &&
      !this.isCustom() &&
      this.memory.XtreamSourceIds.has(channel.source_id!)
    );
  }

  async showEPGModal() {
    try {
      let data: EPG[] = await invoke("get_epg", { channel: this.channel() });
      if (data.length == 0) {
        this.toastr.info("No EPG data for this channel");
        return;
      }
      this.memory.ModalRef = this.modal.open(EpgModalComponent, {
        backdrop: "static",
        size: "xl",
        keyboard: false,
      });
      this.memory.ModalRef.result.then((_) => (this.memory.ModalRef = undefined));
      this.memory.ModalRef.componentInstance.epg = data;
      const channel = this.channel();
      this.memory.ModalRef.componentInstance.name = channel?.name;
      this.memory.ModalRef.componentInstance.channelId = channel?.id;
      this.memory.ModalRef.componentInstance.sourceId = channel?.source_id;
    } catch (e) {
      this.error.handleError(
        e,
        "Missing stream id. Please refresh your sources (Settings -> Refresh All) to enable the EPG feature",
      );
    }
  }

  edit() {
    if (this.channel()?.media_type == MediaType.group) this.edit_group();
    else {
      this.edit_channel();
    }
  }

  edit_group() {
    this.memory.ModalRef = this.modal.open(EditGroupModalComponent, {
      backdrop: "static",
      size: "xl",
      keyboard: false,
    });
    this.memory.ModalRef.result.then((_) => (this.memory.ModalRef = undefined));
    this.memory.ModalRef.componentInstance.name = "EditCustomGroupModal";
    this.memory.ModalRef.componentInstance.editing = true;
    this.memory.ModalRef.componentInstance.group = {
      id: this.channel()!.id,
      name: this.channel()!.name,
      image: this.channel()!.image,
      source_id: this.channel()!.source_id,
    };
    this.memory.ModalRef.componentInstance.originalName = this.channel()!.name;
  }

  edit_channel() {
    this.memory.ModalRef = this.modal.open(EditChannelModalComponent, {
      backdrop: "static",
      size: "xl",
      keyboard: false,
    });
    this.memory.ModalRef.result.then((_) => (this.memory.ModalRef = undefined));
    this.memory.ModalRef.componentInstance.name = "EditCustomChannelModal";
    this.memory.ModalRef.componentInstance.editing = true;
    this.memory.ModalRef.componentInstance.channel.data = { ...this.channel() };
  }

  async share() {
    let entityName = this.channel()?.media_type == MediaType.group ? "group" : "channel";
    const channel = this.channel();
    let file = await save({
      canCreateDirectories: true,
      title: `Select where to export ${entityName}`,
      defaultPath:
        sanitizeFileName(channel?.name!) +
        (channel?.media_type == MediaType.group ? GROUP_EXTENSION : CHANNEL_EXTENSION),
    });
    if (!file) {
      return;
    }
    if (channel?.media_type == MediaType.group) {
      this.memory.tryIPC(
        `Successfully exported category to ${file}`,
        "Failed to export channel",
        () => invoke("share_custom_group", { group: this.channel(), path: file }),
      );
    } else {
      this.memory.tryIPC(
        `Successfully exported channel to ${file}`,
        "Failed to export channel",
        () => invoke("share_custom_channel", { channel: this.channel(), path: file }),
      );
    }
  }

  async delete() {
    if (this.channel()?.media_type == MediaType.group) this.deleteGroup();
    else await this.deleteChannel();
  }

  async deleteGroup() {
    try {
      if (await invoke("group_not_empty", { id: this.channel()?.id })) {
        this.openDeleteGroupModal();
      } else await this.deleteGroupNoReplace();
    } catch (e) {
      this.error.handleError(e);
    }
  }

  async deleteGroupNoReplace() {
    try {
      await invoke("delete_custom_group", {
        id: this.channel()?.id,
        doChannelsUpdate: false,
      });
      this.memory.Refresh.next(true);
      this.error.success("Successfully deleted category");
    } catch (e) {
      this.error.handleError(e);
    }
  }

  openDeleteGroupModal() {
    this.memory.ModalRef = this.modal.open(DeleteGroupModalComponent, {
      backdrop: "static",
      size: "xl",
      keyboard: false,
    });
    this.memory.ModalRef.result.then((_) => (this.memory.ModalRef = undefined));
    this.memory.ModalRef.componentInstance.name = "DeleteGroupModal";
    this.memory.ModalRef.componentInstance.group = { ...this.channel() };
  }

  openRestreamModal() {
    this.memory.ModalRef = this.modal.open(RestreamModalComponent, {
      backdrop: "static",
      size: "xl",
      keyboard: false,
    });
    this.memory.ModalRef.componentInstance.channel = this.channel();
    this.memory.ModalRef.componentInstance.name = "RestreamModalComponent";
    this.memory.ModalRef.result.then((_) => (this.memory.ModalRef = undefined));
  }

  async deleteChannel() {
    await this.memory.tryIPC("Successfully deleted channel", "Failed to delete channel", () =>
      invoke("delete_custom_channel", { id: this.channel()?.id }),
    );
    this.memory.Refresh.next(true);
  }

  isDownloading() {
    return this.download.Downloads.has(this.channel()!.id!.toString());
  }

  async downloadVod() {
    let file = undefined;
    const channel = this.channel();
    if (this.memory.IsContainer || this.memory.AlwaysAskSave) {
      const channel = this.channel();
      file = await save({
        canCreateDirectories: true,
        title: "Select where to download movie",
        defaultPath: `${sanitizeFileName(channel?.name!)}.${getExtension(channel?.url!)}`,
      });
      if (!file) {
        return;
      }
    }
    let download = await this.download.addDownload(
      channel!.id!.toString(),
      channel!,
    );
    this.downloadSubscribe(download);
    await this.download.download(download.id, file);
  }

  async cancelDownload() {
    await this.download.abortDownload(this.channel()!.id!.toString());
  }

  getExistingDownload() {
    let download = this.download.Downloads.get(this.channel()!.id!.toString());
    if (download) {
      this.setDownloadGradient(download.progress);
      this.downloadSubscribe(download);
    }
  }

  downloadSubscribe(download: Download) {
    let progressUpdate = download.progressUpdate.subscribe((progress) => {
      this.setDownloadGradient(progress);
      if (progress == 100) progressUpdate.unsubscribe();
    });
    this.subscriptions.push(progressUpdate);
    this.subscriptions.push(
      download.complete.pipe(take(1)).subscribe((_) => {
        progressUpdate.unsubscribe();
        this.clearDownloadGradient();
      }),
    );
  }

  async copyURL() {
    try {
      await writeText(this.channel()?.url ?? "");
      this.error.success("Copied channel URL");
    }
    catch (e) {
      this.error.handleError(e);
    }
  }

  ngOnDestroy() {
    this.subscriptions.forEach((x) => x.unsubscribe());
  }
}
