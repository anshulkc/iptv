import { Injectable, inject, signal } from "@angular/core";
import { invoke, listen, save } from "../../ipc";
import { CHANNEL_EXTENSION } from "../../models/extensions";
import { NetworkInfo } from "../../models/networkInfo";
import { ToastService } from "../../toast/toast.service";
import { sanitizeFileName } from "../../utils";
import { Item } from "../models";
import { messageOf } from "./custom-panel";

export type RestreamPhase = "idle" | "starting" | "running" | "stopping" | "failed";

/** The address another device opens, for one of this computer's addresses. */
export function restreamAddress(host: string, port: number): string {
  return `http://${host.includes(":") ? `[${host}]` : host}:${port}/stream.m3u8`;
}

/**
 * The re-stream, which is one at a time for the whole app. `start_restream`
 * does not return until the stream has ended; `restream_started` says when it
 * is up.
 */
@Injectable({ providedIn: "root" })
export class RestreamService {
  private toast = inject(ToastService);

  readonly phase = signal<RestreamPhase>("idle");
  /** The channel that is being, or was last being, re-streamed. */
  readonly channel = signal<Item | null>(null);
  /** Why it failed, from the backend. */
  readonly error = signal("");
  /** Why the last stop, watch or share did not work. */
  readonly problem = signal("");
  readonly network = signal<NetworkInfo | null>(null);
  readonly networkError = signal("");
  private listening = false;
  private run = 0;

  /** Asks for this computer's addresses and the port. */
  async loadNetwork(): Promise<void> {
    this.networkError.set("");
    try {
      this.network.set(await invoke<NetworkInfo>("get_network_info", {}));
    } catch (e) {
      this.networkError.set(messageOf(e));
    }
  }

  private async listenForStart() {
    if (this.listening) return;
    this.listening = true;
    try {
      await listen<boolean>("restream_started", () => {
        if (this.phase() === "starting") this.phase.set("running");
      });
    } catch (e) {
      this.listening = false;
      console.error(e);
    }
  }

  async start(channel: Item): Promise<void> {
    if (this.phase() === "starting" || this.phase() === "running" || this.phase() === "stopping") return;
    if (!this.network()) await this.loadNetwork();
    const network = this.network();
    if (!network) {
      this.channel.set(channel);
      this.error.set(this.networkError() || "This computer's network address is not known.");
      this.phase.set("failed");
      return;
    }
    await this.listenForStart();
    const run = ++this.run;
    this.channel.set(channel);
    this.error.set("");
    this.problem.set("");
    this.phase.set("starting");
    try {
      await invoke("start_restream", { channel, port: network.port });
      // The call returns when the stream has ended.
      if (run === this.run) this.phase.set("idle");
    } catch (e) {
      if (run === this.run) {
        this.error.set(messageOf(e));
        this.phase.set("failed");
      }
    }
  }

  async stop(): Promise<void> {
    if (this.phase() !== "running" && this.phase() !== "starting") return;
    const before = this.phase();
    this.problem.set("");
    this.phase.set("stopping");
    try {
      await invoke("stop_restream", {});
    } catch (e) {
      this.problem.set(messageOf(e));
      this.phase.set(before);
    }
  }

  /** Opens the re-stream in the player on this computer. */
  async watch(): Promise<void> {
    const port = this.network()?.port;
    if (port == null) return;
    this.problem.set("");
    try {
      await invoke("watch_self", { port });
    } catch (e) {
      this.problem.set(messageOf(e));
    }
  }

  /** Writes a file to send to someone, which adds this stream to their custom list. */
  async share(channel: Item, address: string): Promise<void> {
    this.problem.set("");
    try {
      const path = await save({
        canCreateDirectories: true,
        title: "Select where to export re-stream",
        defaultPath: `${sanitizeFileName(channel.name ?? "")}_rst${CHANNEL_EXTENSION}`,
      });
      if (!path) return;
      await invoke("share_restream", { address, channel, path });
      this.toast.success("Share file saved");
    } catch (e) {
      this.problem.set(messageOf(e));
    }
  }
}
