import { Component, NgZone, OnDestroy, ChangeDetectionStrategy, inject, input } from "@angular/core";
import { EPG } from "../../models/epg";
import { MemoryService } from "../../memory.service";
import { invoke } from "@tauri-apps/api/core";
import { EPGNotify } from "../../models/epgNotify";
import { ErrorService } from "../../error.service";
import { Channel } from "../../models/channel";
import { MediaType } from "../../models/mediaType";
import { DownloadService } from "../../download.service";
import { Subscription, take } from "rxjs";
import { Download } from "../../models/download";
import { save } from "@tauri-apps/plugin-dialog";
import { getDateFormatted, getExtension, sanitizeFileName } from "../../utils";
import { NgbTooltip } from "@ng-bootstrap/ng-bootstrap";
import { NgClass } from "@angular/common";

@Component({
    selector: "app-epg-modal-item",
    templateUrl: "./epg-modal-item.component.html",
    styleUrl: "./epg-modal-item.component.css",
    changeDetection: ChangeDetectionStrategy.Eager,
    imports: [NgbTooltip, NgClass]
})
export class EpgModalItemComponent implements OnDestroy {
  memory = inject(MemoryService);
  private error = inject(ErrorService);
  private download = inject(DownloadService);
  private ngZone = inject(NgZone);

  readonly epg = input<EPG>();
  readonly name = input<string>();
  readonly sourceId = input<number>();
  readonly channelId = input<number>();
  playing: boolean = false;
  progress: number = 0;
  subscriptions: Subscription[] = [];

  ngAfterViewInit(): void {
    let download = this.download.Downloads.get(this.getDownloadId());
    if (download) {
      this.downloadSubscribe(download);
    }
  }

  notificationOn(): boolean {
    return this.memory.Watched_epgs.has(this.epg()!.epg_id);
  }

  async toggleNotification() {
    if (this.memory.LoadingNotification || !this.memory.trayEnabled) return;
    this.memory.LoadingNotification = true;
    if (!this.notificationOn()) {
      try {
        await invoke("add_epg", { epg: this.epg_to_epgNotify(this.epg()!) });
        this.error.success("Added notification successfully");
      } catch (e) {
        this.error.handleError(e);
      }
    } else {
      try {
        await invoke("remove_epg", { epgId: this.epg()?.epg_id });
        this.error.success("Removed notification successfully");
      } catch (e) {
        this.error.handleError(e);
      }
    }
    await this.memory.get_epg_ids();
    this.memory.LoadingNotification = false;
  }

  epg_to_epgNotify(epg: EPG): EPGNotify {
    return {
      channel_name: this.name()!,
      epg_id: epg.epg_id,
      start_timestamp: epg.start_timestamp,
      title: epg.title,
    };
  }

  async timeshift() {
    if (this.playing) return;
    this.playing = true;
    const epg = this.epg();
    let channel: Channel = {
      id: -1,
      url: epg?.timeshift_url,
      name: epg?.title,
      media_type: MediaType.movie,

      favorite: false,
      source_id: this.sourceId(),
    };
    try {
      await invoke("play", {
        channel: channel,
        record: false,
      });
    } catch (e) {
      console.error(e);
      this.error.handleError(e);
    } finally {
      this.playing = false;
    }
  }

  downloading() {
    return this.download.Downloads.has(this.getDownloadId());
  }

  getDownloadId() {
    return `${this.channelId()}-${this.epg()?.epg_id}`;
  }

  async downloadTimeshift() {
    let file = undefined;
    const epg = this.epg();
    if (this.memory.IsContainer || this.memory.AlwaysAskSave) {
      const epg = this.epg();
      file = await save({
        canCreateDirectories: true,
        title: "Select where to save catchback",
        defaultPath: `${sanitizeFileName(epg?.title!)}_${getDateFormatted()}.${getExtension(epg?.timeshift_url!)}`,
      });
      if (!file) {
        return;
      }
    }
    if (this.downloading()) return;
    let channel: Channel = {
      id: this.channelId(),
      url: epg?.timeshift_url,
      name: epg?.title,
      media_type: MediaType.movie,
      favorite: false,
      source_id: this.sourceId(),
    };
    let download = await this.download.addDownload(
      this.getDownloadId(),
      channel,
    );
    this.downloadSubscribe(download);
    await this.download.download(download.id, file);
  }

  downloadSubscribe(download: Download) {
    let progressUpdate = download.progressUpdate.subscribe((progress) => {
      this.ngZone.run(() => {
        this.progress = Math.trunc(progress);
      });
    });
    this.subscriptions.push(progressUpdate);
    this.subscriptions.push(
      download.complete.pipe(take(1)).subscribe((_) => {
        progressUpdate.unsubscribe();
        this.progress = 0;
      }),
    );
  }

  async cancelTimeshiftDownload() {
    await this.download.abortDownload(this.getDownloadId());
  }

  ngOnDestroy() {
    this.subscriptions.forEach((x) => x.unsubscribe());
  }
}
