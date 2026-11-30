import { Injectable, computed, inject, signal } from "@angular/core";
import { ErrorService } from "../../error.service";
import { invoke, listen, save, writeText } from "../../ipc";
import { ToastService } from "../../toast/toast.service";
import { Item } from "../models";
import { NetworkInfo, restreamAddresses, restreamFileName } from "./restream";

export type RestreamState =
  /** Nothing is being re-streamed. */
  | "idle"
  /** Asked for; the backend has not announced it yet. */
  | "starting"
  /** Other devices can open the address. */
  | "running"
  | "stopping";

/**
 * Re-streaming: the app receives a channel once and serves it on the local
 * network, so another device can watch without a second connection to the
 * provider. One channel at a time; it goes on while the user is elsewhere in
 * the app, so the state lives here and not in the page.
 */
@Injectable({ providedIn: "root" })
export class RestreamService {
  private error = inject(ErrorService);
  private toast = inject(ToastService);

  readonly state = signal<RestreamState>("idle");
  /** The channel being re-streamed (or being started). */
  readonly channel = signal<Item | null>(null);
  readonly network = signal<NetworkInfo | null>(null);
  readonly networkFailed = signal(false);
  readonly addresses = computed(() => restreamAddresses(this.network()));
  /** Playing the re-stream on this device. */
  readonly watching = signal(false);
  private listening?: Promise<unknown>;

  /** Whether this channel is the one on air or being started. */
  isActive(item: Item | null | undefined): boolean {
    return this.state() !== "idle" && item?.id != null && this.channel()?.id === item.id;
  }

  /** The port and the addresses this device can be reached at. */
  async loadNetwork(): Promise<void> {
    this.networkFailed.set(false);
    try {
      this.network.set(await invoke<NetworkInfo>("get_network_info"));
    } catch (e) {
      console.error(e);
      this.networkFailed.set(true);
    }
  }

  async start(channel: Item): Promise<void> {
    if (this.state() !== "idle") return;
    this.channel.set(channel);
    this.state.set("starting");
    try {
      // The backend says when the stream can be opened; the command itself only returns when it ends.
      await (this.listening ??= listen<boolean>("restream_started", () => {
        if (this.state() === "starting") this.state.set("running");
      }));
      if (!this.network()) await this.loadNetwork();
      const port = this.network()?.port;
      if (port == null) throw new Error("The network port is not known");
      await invoke<void>("start_restream", { channel, port });
    } catch (e) {
      this.error.handleError(e, `Could not re-stream "${channel.name}"`);
    } finally {
      this.state.set("idle");
      this.channel.set(null);
    }
  }

  async stop(): Promise<void> {
    if (this.state() === "idle" || this.state() === "stopping") return;
    this.state.set("stopping");
    try {
      // start() settles, and resets the state, once the backend has stopped.
      await invoke<void>("stop_restream");
    } catch (e) {
      this.error.handleError(e, "Could not stop re-streaming");
      if (this.state() === "stopping") this.state.set("running");
    }
  }

  /** Plays the re-stream in the player on this device. */
  async watch(): Promise<void> {
    const port = this.network()?.port;
    if (port == null || this.watching()) return;
    this.watching.set(true);
    try {
      await invoke<void>("watch_self", { port });
    } catch (e) {
      this.error.handleError(e, "Could not play the re-stream");
    } finally {
      this.watching.set(false);
    }
  }

  async copy(address: string): Promise<void> {
    try {
      await writeText(address);
      this.toast.success("Address copied");
    } catch (e) {
      this.error.handleError(e, "Could not copy the address");
    }
  }

  /** Writes a file that another Fred TV imports (into a custom list) to watch the re-stream at this address. */
  async share(address: string): Promise<void> {
    const channel = this.channel();
    if (!channel) return;
    try {
      const path = await save({
        canCreateDirectories: true,
        title: "Select where to export re-stream",
        defaultPath: restreamFileName(channel.name),
      });
      if (!path) return;
      await invoke<void>("share_restream", { address, channel, path });
      this.toast.success(`Re-stream file saved to ${path}`);
    } catch (e) {
      this.error.handleError(e, "Could not save the re-stream file");
    }
  }
}
