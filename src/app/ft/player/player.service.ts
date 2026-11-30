import { Injectable, inject, signal } from "@angular/core";
import { ErrorService } from "../../error.service";
import { invoke } from "../../ipc";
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
  private readonly current = signal<NowPlaying | null>(null);
  /** What is playing; set from the moment playback is requested. */
  readonly nowPlaying = this.current.asReadonly();

  /**
   * @param detail extra text for the bar
   * @param title shown instead of the channel's own name (a series title for an episode)
   */
  async play(channel: Channel, detail?: string, title?: string): Promise<void> {
    const entry: NowPlaying = { channel, detail, title };
    this.current.set(entry);
    // Recorded as playback starts: `play` only resolves when the player closes.
    invoke("add_last_watched", { id: channel.id }).catch((e) => console.error(e));
    try {
      await invoke("play", { channel, record: false, recordPath: undefined });
    } catch (e) {
      this.error.handleError(e, `Could not play "${channel.name}"`);
    } finally {
      // A later play() may have replaced this one already.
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
