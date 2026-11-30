import { Injectable, computed, inject, signal } from "@angular/core";
import { ErrorService } from "../../error.service";
import { invoke, listen, save } from "../../ipc";
import { MemoryService } from "../../memory.service";
import { Channel } from "../../models/channel";
import { ToastService } from "../../toast/toast.service";
import { getExtension, sanitizeFileName } from "../../utils";
import { Download, DownloadsSummary, libraryOf, queueOf } from "./downloads";

/** How long a finished download still counts as recent, for Home. */
const RECENT_SECONDS = 24 * 3600;

/**
 * Films and episodes saved for watching offline. One store for the whole
 * interface: it asks for the list once and then follows the backend's
 * "downloads-changed" events, so every mark, line and page shows the same
 * thing. Items are looked up by their catalogue id.
 */
@Injectable({ providedIn: "root" })
export class DownloadsStore {
  private error = inject(ErrorService);
  private memory = inject(MemoryService);
  private toast = inject(ToastService);

  private readonly byId = signal<ReadonlyMap<number, Download>>(new Map());
  /** Newest first, as the backend lists them. */
  readonly all = computed(() => [...this.byId().values()].sort((a, b) => b.created_at - a.created_at || b.id - a.id));
  /** By catalogue id; when an item was downloaded twice, the newest counts. */
  private readonly byChannel = computed(() => {
    const map = new Map<number, Download>();
    for (const download of [...this.all()].reverse()) if (download.channel_id != null) map.set(download.channel_id, download);
    return map;
  });
  readonly queue = computed(() => queueOf(this.all()));
  readonly library = computed(() => libraryOf(this.all()));
  readonly summary = signal<DownloadsSummary | null>(null);
  readonly loaded = signal(false);
  private starting?: Promise<void>;

  /** Asks for the list and starts following changes. Safe to call from anywhere, any number of times. */
  load(): Promise<void> {
    this.starting ??= this.start();
    return this.starting;
  }

  private async start() {
    try {
      await listen<Download>("downloads-changed", (event) => this.apply(event.payload));
      // A row was removed: cancelled, deleted, or its source went. (Also done when our own cancel or delete answers; removing twice is harmless.)
      await listen<{ id: number }>("downloads-removed", (event) => this.forget(event.payload.id));
      const list = await invoke<Download[]>("list_downloads");
      // An event that arrived meanwhile is newer than the list.
      const known = new Map(this.byId());
      for (const download of list ?? []) if (!known.has(download.id)) known.set(download.id, download);
      this.byId.set(known);
      this.loaded.set(true);
      this.refreshSummary();
    } catch (e) {
      console.error(e);
      this.starting = undefined;
    }
  }

  /** One download changed (or appeared). */
  apply(download: Download) {
    const before = this.byId().get(download.id);
    const next = new Map(this.byId());
    next.set(download.id, download);
    this.byId.set(next);
    // Sizes on disk change when a download ends, not with every progress step.
    if (before?.state !== download.state) this.refreshSummary();
  }

  private forget(id: number) {
    if (!this.byId().has(id)) return;
    const next = new Map(this.byId());
    next.delete(id);
    this.byId.set(next);
    this.refreshSummary();
  }

  async refreshSummary() {
    try {
      this.summary.set(await invoke<DownloadsSummary>("downloads_summary"));
    } catch (e) {
      console.error(e);
    }
  }

  /**
   * The download of a catalogue item, if it has one.
   *
   * An episode's catalogue row is replaced whenever its series is fetched
   * again, so most episode downloads carry no channel_id. Those are found
   * by the series being shown (the provider's series id; episode rows do
   * not carry it), the season's number and the episode's number. Where the
   * provider gave the season no number, the episode's title decides.
   *
   * @param seriesId the provider's id of the series the episode is listed under
   */
  of(item: Pick<Channel, "id" | "episode_num" | "season_number" | "name"> | undefined | null, seriesId?: number | null): Download | undefined {
    if (!item) return undefined;
    const linked = item.id != null ? this.byChannel().get(item.id) : undefined;
    if (linked || seriesId == null || item.episode_num == null) return linked;
    return this.all().find(
      (download) =>
        download.kind === 3 &&
        download.series_id === seriesId &&
        download.episode_num === item.episode_num &&
        (item.season_number != null && download.season_number != null
          ? download.season_number === item.season_number
          : item.season_number == null && download.season_number == null && download.title === item.name),
    );
  }

  /** Asks for the whole list again: after a source was deleted, its rows change without an event. */
  async reload() {
    if (!this.loaded()) return;
    try {
      const list = await invoke<Download[]>("list_downloads");
      this.byId.set(new Map((list ?? []).map((download) => [download.id, download])));
      this.refreshSummary();
    } catch (e) {
      console.error(e);
    }
  }

  /** Something is being fetched or waiting, or finished within the last day. */
  readonly worthShowing = computed(() => {
    const now = Date.now() / 1000;
    return this.queue().length > 0 || this.all().some((download) => download.finished_at != null && now - download.finished_at < RECENT_SECONDS);
  });

  /**
   * Puts a film or an episode in the queue. Asks where to save only when
   * the settings say so; otherwise the downloads folder is used.
   */
  async enqueue(item: Channel): Promise<void> {
    if (item.id == null) return;
    let path: string | null = null;
    if (this.memory.IsContainer || this.memory.AlwaysAskSave) {
      const chosen = await save({
        canCreateDirectories: true,
        title: "Select where to save",
        defaultPath: `${sanitizeFileName(item.name ?? "download")}.${getExtension(item.url ?? "")}`,
      });
      if (!chosen) return;
      path = chosen;
    }
    await this.run(`Could not download "${item.name}"`, async () => this.apply(await invoke<Download>("enqueue_download", { channelId: item.id, path })));
  }

  pause(download: Download) {
    return this.run("Could not pause the download", async () => this.apply(await invoke<Download>("pause_download", { id: download.id })));
  }

  resume(download: Download) {
    return this.run("Could not resume the download", async () => this.apply(await invoke<Download>("resume_download", { id: download.id })));
  }

  retry(download: Download) {
    return this.run("Could not try the download again", async () => this.apply(await invoke<Download>("retry_download", { id: download.id })));
  }

  /** An unfinished download: removes it and what was fetched so far. */
  cancel(download: Download) {
    return this.run("Could not cancel the download", async () => {
      await invoke<void>("cancel_download", { id: download.id });
      this.forget(download.id);
    });
  }

  /** A finished download: forgets it, and removes the file when asked to. */
  remove(download: Download, deleteFile: boolean) {
    return this.run("Could not delete the download", async () => {
      await invoke<void>("delete_download", { id: download.id, deleteFile });
      this.forget(download.id);
    });
  }

  /** Shows the file in the system's file manager; an unfinished download shows its partial file. */
  reveal(download: Download) {
    return this.run("Could not show the file", () => invoke<void>("reveal_download", { id: download.id }));
  }

  openFolder() {
    return this.run("Could not open the downloads folder", () => invoke<void>("open_downloads_folder"));
  }

  private async run(message: string, work: () => Promise<void>) {
    try {
      await work();
    } catch (e) {
      this.say(e, message);
    }
  }

  /**
   * The backend's refusals are written for the user ("That file is already
   * used by another download"), so they are shown as they are; anything
   * else gets the general message with its details behind a click.
   */
  say(e: unknown, message: string) {
    if (typeof e === "string" && e.trim() && e.length < 200) this.toast.error(e);
    else this.error.handleError(e, message);
  }
}
