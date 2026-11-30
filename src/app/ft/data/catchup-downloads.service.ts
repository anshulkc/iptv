import { Injectable, computed, inject, signal } from "@angular/core";
import { ErrorService } from "../../error.service";
import { UnlistenFn, invoke, listen, save } from "../../ipc";
import { MemoryService } from "../../memory.service";
import { Channel } from "../../models/channel";
import { ToastService } from "../../toast/toast.service";
import { getExtension, sanitizeFileName } from "../../utils";

export interface DownloadEntry {
  /** Id the backend reports progress and takes a cancel under. */
  id: string;
  name: string;
  sourceId: number | undefined;
  /** 0 to 100. */
  progress: number;
}

/**
 * Catch-up programmes being saved to disk from the guide, on the older
 * `download` command. Films and episodes use the download queue instead
 * (downloads/downloads.store.ts).
 */
@Injectable({ providedIn: "root" })
export class CatchupDownloadsService {
  private error = inject(ErrorService);
  private toast = inject(ToastService);
  private memory = inject(MemoryService);
  private readonly list = signal<DownloadEntry[]>([]);
  readonly downloads = this.list.asReadonly();
  readonly active = computed(() => this.list().length > 0);

  /** 0 to 100 for a download in progress. */
  progressOf(id: string): number {
    return this.list().find((entry) => entry.id === id)?.progress ?? 0;
  }

  isDownloading(id: string): boolean {
    return this.list().some((entry) => entry.id === id);
  }

  /**
   * Saves a stream to disk. `channel` must carry the address to fetch; `id`
   * identifies the download (a film's own id, or channel plus programme).
   */
  async start(id: string, name: string, channel: Channel): Promise<void> {
    if (this.isDownloading(id)) return;
    let path: string | undefined;
    if (this.memory.IsContainer || this.memory.AlwaysAskSave) {
      const chosen = await save({
        canCreateDirectories: true,
        title: "Select where to save",
        defaultPath: `${sanitizeFileName(name)}.${getExtension(channel.url ?? "")}`,
      });
      if (!chosen) return;
      path = chosen;
    }
    this.list.update((list) => [...list, { id, name, sourceId: channel.source_id, progress: 0 }]);
    let unlisten: UnlistenFn | undefined;
    try {
      unlisten = await listen<number>(`progress-${id}`, (event) => this.setProgress(id, event.payload));
      await invoke("download", { downloadId: id, channel, path });
      this.toast.success(`"${name}" downloaded`);
    } catch (e) {
      if (e == "download aborted") this.toast.info(`Download of "${name}" cancelled`);
      else this.error.handleError(e, `Could not download "${name}"`);
    } finally {
      unlisten?.();
      this.list.update((list) => list.filter((entry) => entry.id !== id));
    }
  }

  async cancel(id: string): Promise<void> {
    const entry = this.list().find((download) => download.id === id);
    if (!entry) return;
    try {
      await invoke("abort_download", { sourceId: entry.sourceId, downloadId: id });
    } catch (e) {
      this.error.handleError(e, "Could not cancel the download");
    }
  }

  private setProgress(id: string, progress: number) {
    this.list.update((list) =>
      list.map((entry) => (entry.id === id ? { ...entry, progress: Math.max(0, Math.min(100, Math.round(progress))) } : entry)),
    );
  }
}
