import { Injectable, inject, signal } from "@angular/core";
import { ErrorService } from "../../error.service";
import { invoke, save } from "../../ipc";
import { CustomChanelExtraData } from "../../models/customChannelExtraData";
import { CHANNEL_EXTENSION } from "../../models/extensions";
import { CustomChannel } from "../../models/customChannel";
import { IdName } from "../../models/idName";
import { ToastService } from "../../toast/toast.service";
import { CatalogService } from "../data/catalog.service";
import { Item } from "../models";
import { exportFileName } from "./validation";

/** A category of a custom list as the list of categories shows it. */
export type CustomGroup = IdName;

/**
 * Backend access for custom lists: channels, categories, sharing and
 * importing. Every change forgets what the catalogue cached.
 */
@Injectable({ providedIn: "root" })
export class CustomListsService {
  private catalog = inject(CatalogService);
  private toast = inject(ToastService);
  private error = inject(ErrorService);

  /** Counted up after every change, for lists that want to reload. */
  readonly revision = signal(0);

  private async changed<T>(work: Promise<T>): Promise<T> {
    const result = await work;
    this.catalog.invalidate();
    this.revision.update((n) => n + 1);
    return result;
  }

  /** The categories of a custom list. */
  groups(sourceId: number): Promise<CustomGroup[]> {
    return invoke<CustomGroup[]>("group_auto_complete", { query: "", sourceId });
  }

  // ---- channels ----

  channelExists(name: string, url: string, sourceId: number): Promise<boolean> {
    return invoke<boolean>("channel_exists", { name, url, sourceId });
  }

  extraData(channel: Item): Promise<CustomChanelExtraData> {
    return invoke<CustomChanelExtraData>("get_custom_channel_extra_data", { id: channel.id, groupId: channel.group_id });
  }

  addChannel(channel: CustomChannel): Promise<void> {
    return this.changed(invoke<void>("add_custom_channel", { channel }));
  }

  editChannel(channel: CustomChannel): Promise<void> {
    return this.changed(invoke<void>("edit_custom_channel", { channel }));
  }

  deleteChannel(id: number): Promise<void> {
    return this.changed(invoke<void>("delete_custom_channel", { id }));
  }

  /** Asks where to save, then writes the channel. Failures are reported in a toast. */
  async shareChannel(channel: Item): Promise<void> {
    try {
      const path = await save({
        canCreateDirectories: true,
        title: "Select where to export channel",
        defaultPath: exportFileName(channel.name, CHANNEL_EXTENSION),
      });
      if (!path) return;
      await invoke("share_custom_channel", { channel, path });
      this.toast.success(`Channel saved to ${path}`);
    } catch (e) {
      this.error.handleError(e, "Could not export the channel");
    }
  }
}
