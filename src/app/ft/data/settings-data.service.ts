import { Injectable, inject } from "@angular/core";
import { invoke, open, save } from "../../ipc";
import { Settings } from "../../models/settings";
import { Source } from "../../models/source";
import { CatalogService } from "./catalog.service";

/** Backend access for the Settings screen, one method per need. */
@Injectable({ providedIn: "root" })
export class SettingsDataService {
  private catalog = inject(CatalogService);

  getSettings(): Promise<Settings> {
    return invoke<Settings>("get_settings");
  }

  updateSettings(settings: Settings): Promise<void> {
    return invoke<void>("update_settings", { settings });
  }

  /** Every source, disabled ones included. */
  getSources(): Promise<Source[]> {
    return invoke<Source[]>("get_sources");
  }

  /** Subscription end per Xtream source id, as Unix seconds. Asks the providers. */
  getExpiries(): Promise<Record<number, number>> {
    return invoke<Record<number, number>>("get_all_expiries");
  }

  private async changed<T>(work: Promise<T>): Promise<T> {
    const result = await work;
    this.catalog.invalidate();
    return result;
  }

  refreshSource(source: Source): Promise<void> {
    return this.changed(invoke<void>("refresh_source", { source }));
  }

  refreshAll(): Promise<void> {
    return this.changed(invoke<void>("refresh_all"));
  }

  setSourceEnabled(source: Source, enabled: boolean): Promise<void> {
    return this.changed(invoke<void>("toggle_source", { value: enabled, sourceId: source.id }));
  }

  updateSource(source: Source): Promise<void> {
    return this.changed(invoke<void>("update_source", { source }));
  }

  deleteSource(source: Source): Promise<void> {
    return this.changed(invoke<void>("delete_source", { id: source.id }));
  }

  clearHistory(): Promise<void> {
    return invoke<void>("clear_history");
  }

  deleteEverything(): Promise<void> {
    return this.changed(invoke<void>("delete_database"));
  }

  pickFolder(): Promise<string | null> {
    return open({ multiple: false, directory: true, canCreateDirectories: true }) as Promise<string | null>;
  }

  /** Asks where to save, then writes the favourites backup. False when cancelled. */
  async backupFavorites(source: Source, suggestedName: string): Promise<boolean> {
    const path = await save({
      canCreateDirectories: true,
      title: "Select where to save favorites",
      defaultPath: suggestedName,
    });
    if (!path) return false;
    await invoke("backup_favs", { id: source.id, path });
    return true;
  }

  async restoreFavorites(source: Source): Promise<boolean> {
    const path = await open({
      title: "Select a favorites backup",
      directory: false,
      multiple: false,
      filters: [{ name: "extension", extensions: ["otvf"] }],
    });
    if (!path) return false;
    await invoke("restore_favs", { id: source.id, path });
    return true;
  }

  async exportCustomSource(source: Source, suggestedName: string): Promise<boolean> {
    const path = await save({
      canCreateDirectories: true,
      title: "Select where to export custom source",
      defaultPath: suggestedName,
    });
    if (!path) return false;
    await invoke("share_custom_source", { source, path });
    return true;
  }

  pickPlaylistFile(): Promise<string | null> {
    return open({
      multiple: false,
      directory: false,
      title: "Select a new m3u file for source",
      filters: [{ name: "extension", extensions: ["m3u", "m3u8"] }],
    }) as Promise<string | null>;
  }
}
