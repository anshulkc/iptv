import { NgTemplateOutlet } from "@angular/common";
import { ChangeDetectionStrategy, Component, computed, inject, signal } from "@angular/core";
import { Router } from "@angular/router";
import { FocusService } from "../focus/focus.service";
import { PlayerService } from "../player/player.service";
import { GroupComponent } from "../ui/basics";
import { NavLineComponent } from "../ui/items";
import { Download, episodeCode, formatBytes, percentOf, sizeLine, stateLabel } from "./downloads";
import { DownloadsStore } from "./downloads.store";

/**
 * Downloads: what is being fetched and what is waiting, then the films and
 * episodes that are saved, with how much room they take.
 */
@Component({
  selector: "ft-downloads-page",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GroupComponent, NavLineComponent, NgTemplateOutlet],
  templateUrl: "./downloads-page.component.html",
  host: { class: "block" },
})
export class DownloadsPageComponent {
  protected store = inject(DownloadsStore);
  private router = inject(Router);
  private player = inject(PlayerService);
  private focus = inject(FocusService);

  /** The finished download whose deletion is being confirmed, and whether its file goes too. */
  protected readonly confirming = signal<number | null>(null);
  protected readonly alsoFile = signal(true);

  protected readonly empty = computed(() => this.store.loaded() && this.store.all().length === 0);
  /** "12 GB used · 180 GB free". */
  protected readonly room = computed(() => {
    const summary = this.store.summary();
    if (!summary) return "";
    return [`${formatBytes(summary.used_bytes)} used`, summary.free_bytes != null ? `${formatBytes(summary.free_bytes)} free` : ""].filter(Boolean).join(" · ");
  });
  /** Those waiting, in the order they will be fetched. */
  private readonly waiting = computed(() => this.store.queue().filter((download) => download.state === "queued"));

  constructor() {
    this.store.load();
    this.store.refreshSummary();
  }

  protected name(download: Download): string {
    if (download.kind !== 3) return download.title;
    return [download.series_title, episodeCode(download), download.title].filter(Boolean).join(" · ");
  }

  /** An episode inside its series' group needs only its own number and name. */
  protected episodeName(download: Download): string {
    return [download.episode_num != null ? `E${download.episode_num}` : "", download.title].filter(Boolean).join(" · ");
  }

  /** What the system calls it. */
  protected readonly revealLabel = /Mac/i.test(navigator.platform || navigator.userAgent) ? "Show in Finder" : "Show in folder";
  protected percent = percentOf;
  protected size = (download: Download) => formatBytes(download.bytes_total ?? download.bytes_done);

  /** "42% · 350 MB of 1.4 GB", "Queued · next", "Paused while watching · …". */
  protected status(download: Download): string {
    const label = stateLabel(download);
    if (download.state === "queued") {
      const place = this.waiting().findIndex((entry) => entry.id === download.id);
      return `${label} · ${place <= 0 ? "next" : `${place} ahead of it`}`;
    }
    if (download.state === "failed") return label;
    return [label, sizeLine(download)].filter(Boolean).join(" · ");
  }

  /** Pause, Resume or Retry, whichever the state calls for. */
  protected toggle(download: Download) {
    if (download.state === "downloading") this.store.pause(download);
    else if (download.state === "paused") this.store.resume(download);
    else this.store.retry(download);
  }

  /** The confirmation opens with focus on Cancel. */
  protected askDelete(download: Download) {
    this.alsoFile.set(true);
    this.confirming.set(download.id);
    requestAnimationFrame(() => this.focus.focus(this.focus.byKey("dn" + download.id)));
  }

  protected cancelDelete(download: Download) {
    this.confirming.set(null);
    requestAnimationFrame(() => this.focus.focus(this.focus.byKey("dd" + download.id)));
  }

  protected async confirmDelete(download: Download) {
    this.confirming.set(null);
    await this.store.remove(download, this.alsoFile());
    // The row is gone: back to the top of the page rather than nowhere.
    requestAnimationFrame(() => this.focus.focus(this.focus.byKey("bk")));
  }

  /** Plays the saved file; no connection or catalogue entry is needed. */
  protected play(download: Download) {
    const episode = download.kind === 3;
    this.player.playDownload(download, episode ? episodeCode(download) : undefined, episode ? download.series_title : undefined);
  }

  /** The source it came from was deleted: nothing that needs the source is offered. */
  protected orphan = (download: Download) => download.source_id < 0;

  protected up() {
    this.router.navigateByUrl("/");
  }
}
