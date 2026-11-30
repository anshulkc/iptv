import { Injectable, inject, signal } from "@angular/core";
import { ErrorService } from "../../error.service";
import { invoke, open, save } from "../../ipc";
import { CustomChanelExtraData } from "../../models/customChannelExtraData";
import { Channel } from "../../models/channel";
import { CHANNEL_EXTENSION, GROUP_EXTENSION } from "../../models/extensions";
import { Filters } from "../../models/filters";
import { Group } from "../../models/group";
import { MediaType } from "../../models/mediaType";
import { SortType } from "../../models/sortType";
import { ViewMode } from "../../models/viewMode";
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

  // ---- categories ----

  /** Every category of a custom list, with its picture. */
  async categories(sourceId: number): Promise<Channel[]> {
    const all: Channel[] = [];
    // The backend returns 36 at a time.
    for (let page = 1; page <= 60; page++) {
      const filters: Filters = {
        source_ids: [sourceId],
        media_types: [MediaType.livestream, MediaType.movie, MediaType.serie],
        view_type: ViewMode.Categories,
        page,
        use_keywords: false,
        sort: SortType.provider,
      };
      const rows = await invoke<Channel[]>("search", { filters });
      all.push(...rows);
      if (rows.length < 36) break;
    }
    return all;
  }

  groupExists(name: string, sourceId: number): Promise<boolean> {
    return invoke<boolean>("group_exists", { name, sourceId });
  }

  addGroup(group: Group): Promise<void> {
    return this.changed(invoke<void>("add_custom_group", { group }));
  }

  editGroup(group: Group): Promise<void> {
    return this.changed(invoke<void>("edit_custom_group", { group }));
  }

  /** Whether any channel is in the category. */
  groupNotEmpty(id: number): Promise<boolean> {
    return invoke<boolean>("group_not_empty", { id });
  }

  /** Deletes a category; its channels go to `newId`, or to none. */
  deleteGroup(id: number, newId: number | null, moveChannels: boolean): Promise<void> {
    const args = moveChannels
      ? { id, newId: newId ?? undefined, doChannelsUpdate: true }
      : { id, doChannelsUpdate: false };
    return this.changed(invoke<void>("delete_custom_group", args));
  }

  /** Asks where to save, then writes the category with its channels. */
  async shareGroup(group: Channel): Promise<void> {
    try {
      const path = await save({
        canCreateDirectories: true,
        title: "Select where to export category",
        defaultPath: exportFileName(group.name, GROUP_EXTENSION),
      });
      if (!path) return;
      await invoke("share_custom_group", { group, path });
      this.toast.success(`Category saved to ${path}`);
    } catch (e) {
      this.error.handleError(e, "Could not export the category");
    }
  }

  // ---- importing ----

  /** Asks for a Fred TV export file of a channel or category. Null when cancelled. */
  async chooseImportFile(): Promise<string | null> {
    const file = await open({
      multiple: false,
      directory: false,
      canCreateDirectories: false,
      title: "Select Fred TV export file",
      filters: [{ name: "Fred TV export", extensions: ["otv", "otvg"] }],
    });
    return typeof file === "string" ? file : null;
  }

  /** Adds what the file holds to the list, under another name if one is given. */
  importFile(sourceId: number, path: string, nameOverride: string): Promise<void> {
    return this.changed(invoke<void>("import", { sourceId, path, nameOverride: nameOverride.trim() || undefined }));
  }
}
