import { Injectable, inject, signal } from "@angular/core";
import { ErrorService } from "../../error.service";
import { invoke, save } from "../../ipc";
import { MemoryService } from "../../memory.service";
import { ToastService } from "../../toast/toast.service";
import { RECORD_EXTENSION } from "../../models/extensions";
import { getDateFormatted, sanitizeFileName } from "../../utils";
import { Channel } from "../../models/channel";

export interface NowPlaying {
  channel: Channel;
  /** Extra line for the bar, such as "S1 · E3". */
  detail?: string;
  /** Title for the bar when it is not the channel's own name. */
  title?: string;
  /** The stream is also being written to a file. */
  recording?: boolean;
}

/**
 * Starts and stops playback in the external player and knows what is
 * playing, for the now-playing bar.
 */
@Injectable({ providedIn: "root" })
export class PlayerService {
  private error = inject(ErrorService);
  private memory = inject(MemoryService);
  private toast = inject(ToastService);
  private readonly current = signal<NowPlaying | null>(null);
  /** What is playing; set from the moment playback is requested. */
  readonly nowPlaying = this.current.asReadonly();

  /**
   * @param detail extra text for the bar
   * @param title shown instead of the channel's own name (a series title for an episode)
   */
  async play(channel: Channel, detail?: string, title?: string, recordPath?: string | true): Promise<void> {
    const entry: NowPlaying = { channel, detail, title, recording: !!recordPath };
    this.current.set(entry);
    // Recorded as playback starts: `play` only resolves when the player closes.
    // (A catch-up programme is not a catalogue entry and has no id to record.)
    if (channel.id != null && channel.id >= 0) {
      invoke("add_last_watched", { id: channel.id }).catch((e) => console.error(e));
    }
    try {
      await invoke("play", {
        channel,
        record: !!recordPath,
        recordPath: typeof recordPath === "string" ? recordPath : undefined,
      });
    } catch (e) {
      this.error.handleError(e, `Could not play "${channel.name}"`);
    } finally {
      // A later play() may have replaced this one already.
      if (this.current() === entry) this.current.set(null);
    }
  }

  /**
   * Plays a live channel and writes it to a file at the same time. Asks
   * where to save when the settings say so; otherwise the recording folder
   * is used.
   */
  async record(channel: Channel): Promise<void> {
    let path: string | true = true;
    if (this.memory.IsContainer || this.memory.AlwaysAskSave) {
      const chosen = await save({
        canCreateDirectories: true,
        title: "Select where to save recording",
        defaultPath: `${sanitizeFileName(channel.name ?? "recording")}_${getDateFormatted()}${RECORD_EXTENSION}`,
      });
      if (!chosen) return;
      path = chosen;
    }
    return this.play(channel, undefined, undefined, path);
  }

  /**
   * Plays a finished download from its file. It is stopped like a stream,
   * under its catalogue id, or the download's id negated when it has none.
   */
  async playDownload(download: { id: number; channel_id?: number; source_id: number; title: string }, detail?: string, title?: string): Promise<void> {
    const channel: Channel = { id: download.channel_id ?? -download.id, source_id: download.source_id, name: download.title };
    const entry: NowPlaying = { channel, detail, title };
    this.current.set(entry);
    try {
      await invoke("play_download", { id: download.id });
    } catch (e) {
      // "The downloaded file is no longer on this computer": said as it is. It does not stream instead.
      if (typeof e === "string" && e.trim()) this.toast.error(e);
      else this.error.handleError(e, `Could not play "${download.title}"`);
    } finally {
      if (this.current() === entry) this.current.set(null);
    }
  }

  async stop(): Promise<void> {
    const playing = this.current();
    if (!playing) return;
    try {
      await invoke("cancel_play", {
        sourceId: playing.channel.source_id,
        channelId: playing.channel.id,
      });
    } catch (e) {
      this.error.handleError(e, "Could not stop playback");
    }
  }
}
