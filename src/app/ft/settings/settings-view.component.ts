import { ChangeDetectionStrategy, Component, computed, effect, inject, input, signal, untracked } from "@angular/core";
import { Router } from "@angular/router";
import { HlmSwitchImports } from "@spartan-ng/helm/switch";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open as openExternal } from "@tauri-apps/plugin-shell";
import { ErrorService } from "../../error.service";
import { MemoryService } from "../../memory.service";
import { FAVS_BACKUP, PLAYLIST_EXTENSION } from "../../models/extensions";
import { Settings } from "../../models/settings";
import { Source } from "../../models/source";
import { SourceType } from "../../models/sourceType";
import { TimeAgoPipe } from "../../pipes/time-ago.pipe";
import { TimeUntilPipe } from "../../pipes/time-until.pipe";
import { ToastService } from "../../toast/toast.service";
import { sanitizeFileName } from "../../utils";
import { CustomSourceToolsComponent } from "../custom/custom-source-tools.component";
import { CustomToolsService } from "../custom/custom-tools.service";
import { SettingsDataService } from "../data/settings-data.service";
import { FocusService } from "../focus/focus.service";
import { handlePageKey } from "../focus/page-keys";
import { LivePrefsService } from "../data/live-prefs.service";
import { DownloadsStore } from "../downloads/downloads.store";
import { familyLabel, tidyCase } from "../ui/describe";
import { useFtLook } from "../ft-look";
import { ThemeChoice, ThemeService } from "../theme.service";
import { GroupComponent, LinesSkeletonComponent } from "../ui/basics";
import { NavLineComponent } from "../ui/items";

/** One setting: its name and explanation on the left, the control on the right. */
@Component({
  selector: "ft-setting",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="ft-set-text">
      <div class="ft-tt" [id]="labelId()">{{ label() }}</div>
      @if (help()) {
        <p class="ft-help">{{ help() }}</p>
      }
    </div>
    <div class="ft-set-ctl"><ng-content /></div>
  `,
  host: { class: "ft-set" },
})
export class SettingComponent {
  readonly label = input.required<string>();
  readonly help = input("");
  /** Id of the label element, for aria-labelledby on the control. */
  readonly labelId = input.required<string>();
}

type TabId = "sources" | "playback" | "library" | "interface" | "advanced";

const TABS: { id: TabId; label: string }[] = [
  { id: "sources", label: "Sources" },
  { id: "playback", label: "Playback" },
  { id: "library", label: "Library" },
  { id: "interface", label: "Interface" },
  { id: "advanced", label: "Advanced" },
];

const TYPE_NAMES: Record<number, string> = {
  [SourceType.M3U]: "Playlist file",
  [SourceType.M3ULink]: "Playlist link",
  [SourceType.Xtream]: "Xtream",
  [SourceType.Custom]: "Custom list",
};

const DEFAULTS: Settings = {
  use_stream_caching: true,
  volume: 100,
  restream_port: 3000,
  enable_tray_icon: true,
  zoom: 100,
  enable_hwdec: true,
  always_ask_save: false,
  enable_gpu: false,
  enable_player_ui: true,
};

/** Settings in the new look: sources and preferences, every change saved at once. */
@Component({
  selector: "ft-settings-view",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [
    SettingComponent,
    GroupComponent,
    LinesSkeletonComponent,
    NavLineComponent,
    HlmSwitchImports,
    TimeAgoPipe,
    TimeUntilPipe,
    CustomSourceToolsComponent,
  ],
  templateUrl: "./settings-view.component.html",
  host: {
    class: "ft-app",
    "data-zone": "content",
    "(document:keydown)": "onKeyDown($event)",
    "(document:mousedown)": "onMouseDown()",
  },
})
export class SettingsViewComponent {
  private router = inject(Router);
  private data = inject(SettingsDataService);
  private error = inject(ErrorService);
  private toast = inject(ToastService);
  private focus = inject(FocusService);
  private memory = inject(MemoryService);
  private customTools = inject(CustomToolsService);

  protected readonly theme = inject(ThemeService);
  protected readonly themes: { id: ThemeChoice; label: string }[] = [
    { id: "system", label: "System" },
    { id: "light", label: "Light" },
    { id: "dark", label: "Dark" },
  ];

  private livePrefs = inject(LivePrefsService);
  private downloads = inject(DownloadsStore);
  /** What Live puts first, in a line. */
  protected readonly watchSummary = computed(() => {
    const p = this.livePrefs.preferences();
    const parts = [
      p.preferred_prefixes.join(", "),
      p.followed_families.map(familyLabel).join(", "),
      p.followed_teams.map(tidyCase).join(", "),
    ].filter(Boolean);
    return parts.length ? `Live shows these first: ${parts.join(" · ")}` : "Countries, sports and teams that Live should show first. Nothing chosen yet.";
  });

  protected readonly tabs = TABS;
  protected readonly SourceType = SourceType;
  protected readonly tab = signal<TabId>("sources");
  protected readonly settings = signal<Settings | null>(null);
  protected readonly sources = signal<Source[] | null>(null);
  protected readonly expiries = signal<Record<number, number>>({});
  protected readonly loadFailed = signal(false);
  /** What is running: "all", "src:<id>", "history", "reset", or nothing. */
  protected readonly busy = signal<string | null>(null);
  /** Source being edited, with the values in the form. */
  protected readonly draft = signal<Source | null>(null);
  /** What a Delete button is asking to confirm: a source id or "everything". */
  protected readonly confirming = signal<number | "everything" | null>(null);
  protected readonly savedFlash = signal(false);
  /** Everything is being deleted; the app is about to close. */
  protected readonly closing = signal(false);
  private savedTimer?: ReturnType<typeof setTimeout>;
  private saveQueue: Promise<void> = Promise.resolve();

  protected readonly hasXtream = computed(() => (this.sources() ?? []).some((s) => s.source_type === SourceType.Xtream));

  constructor() {
    useFtLook();
    this.livePrefs.load();
    this.load();
    effect(() => {
      this.tab();
      untracked(() => this.confirming.set(null));
    });
  }

  protected typeName(source: Source): string {
    return TYPE_NAMES[source.source_type ?? -1] ?? "Source";
  }

  protected async load() {
    this.loadFailed.set(false);
    try {
      const [settings, sources] = await Promise.all([this.data.getSettings(), this.data.getSources()]);
      this.settings.set({ ...DEFAULTS, ...dropUndefined(settings) });
      this.sources.set(sources);
      if (sources.length === 0) {
        this.memory.AddingAdditionalSource.set(false);
        this.router.navigateByUrl("/setup");
        return;
      }
      if (sources.some((s) => s.source_type === SourceType.Xtream)) {
        this.data.getExpiries().then(
          (expiries) => this.expiries.set(expiries ?? {}),
          (e) => console.error(e),
        );
      }
    } catch (e) {
      console.error(e);
      this.loadFailed.set(true);
    }
  }

  private async reloadSources() {
    try {
      this.sources.set(await this.data.getSources());
    } catch (e) {
      console.error(e);
    }
  }

  // ---- preferences ----

  /** Changes one setting and saves. Saves run one after another, in order. */
  protected set<K extends keyof Settings>(key: K, value: Settings[K]) {
    const current = this.settings();
    if (!current || current[key] === value) return;
    const next = { ...current, [key]: value };
    this.settings.set(next);
    if (key === "zoom" && typeof value === "number") {
      getCurrentWebview().setZoom(Math.trunc(value * 100) / 10000);
    }
    this.saveQueue = this.saveQueue.then(async () => {
      try {
        await this.data.updateSettings(next);
        this.flashSaved();
      } catch (e) {
        this.error.handleError(e, "The setting could not be saved");
      }
    });
  }

  protected setText(key: "mpv_params", value: string) {
    this.set(key, value.trim() || undefined);
  }

  /** Accepts a whole number inside the range; anything else restores the field. */
  protected setNumber(key: "restream_port" | "zoom" | "volume", field: HTMLInputElement, min: number, max: number) {
    const value = Number(field.value);
    if (!Number.isInteger(value) || value < min || value > max) {
      field.value = String(this.settings()?.[key] ?? "");
      this.toast.info(`Enter a whole number from ${min} to ${max}`);
      return;
    }
    this.set(key, value);
  }

  protected async chooseRecordingFolder() {
    try {
      const folder = await this.data.pickFolder();
      if (folder) this.set("recording_path", folder);
    } catch (e) {
      this.error.handleError(e);
    }
  }

  private flashSaved() {
    this.savedFlash.set(true);
    clearTimeout(this.savedTimer);
    this.savedTimer = setTimeout(() => this.savedFlash.set(false), 1500);
  }

  // ---- sources ----

  private async run(what: string, done: string, failed: string, work: () => Promise<unknown>) {
    if (this.busy()) return;
    this.busy.set(what);
    try {
      const result = await work();
      // A cancelled file dialog reports false: nothing happened, say nothing.
      if (result !== false) this.toast.success(done);
    } catch (e) {
      this.error.handleError(e, failed);
    }
    this.busy.set(null);
    await this.reloadSources();
  }

  protected addSource() {
    this.memory.AddingAdditionalSource.set(true);
    this.router.navigateByUrl("/setup");
  }

  protected refreshAll() {
    this.memory.SeriesRefreshed.clear();
    this.run("all", "All sources refreshed", "Could not refresh the sources", () => this.data.refreshAll());
  }

  protected refresh(source: Source) {
    this.run(`src:${source.id}`, `"${source.name}" refreshed`, `Could not refresh "${source.name}"`, () =>
      this.data.refreshSource(source),
    );
  }

  protected setEnabled(source: Source, enabled: boolean) {
    this.run(
      `src:${source.id}`,
      `"${source.name}" ${enabled ? "enabled" : "disabled"}`,
      `Could not change "${source.name}"`,
      () => this.data.setSourceEnabled(source, enabled),
    );
  }

  protected edit(source: Source) {
    this.confirming.set(null);
    this.draft.set({ ...source });
  }

  protected patchDraft(change: Partial<Source>) {
    const draft = this.draft();
    if (draft) this.draft.set({ ...draft, ...change });
  }

  protected async browseDraftFile() {
    try {
      const file = await this.data.pickPlaylistFile();
      if (file) this.patchDraft({ url: file });
    } catch (e) {
      this.error.handleError(e);
    }
  }

  /** The backend keeps the stream limit in one byte: a whole number from 1 to 255. */
  protected readonly streamsError = computed(() => {
    const draft = this.draft();
    if (!draft || draft.source_type === SourceType.Custom) return "";
    const value = draft.max_streams ?? 1;
    return Number.isInteger(value) && value >= 1 && value <= 255 ? "" : "Enter a whole number from 1 to 255.";
  });

  protected async saveDraft() {
    const draft = this.draft();
    if (!draft || this.streamsError()) return;
    const source: Source = {
      ...draft,
      url: draft.url?.trim(),
      username: draft.username?.trim(),
      password: draft.password?.trim(),
      user_agent: draft.user_agent?.trim() || undefined,
      stream_user_agent: draft.stream_user_agent?.trim() || undefined,
    };
    await this.run(`src:${source.id}`, `"${source.name}" saved`, `Could not save "${source.name}"`, async () => {
      await this.data.updateSource(source);
      this.draft.set(null);
    });
  }

  protected deleteSource(source: Source) {
    this.confirming.set(null);
    this.run(`src:${source.id}`, `"${source.name}" deleted`, `Could not delete "${source.name}"`, async () => {
      await this.data.deleteSource(source);
      // Downloads from it lose their source without an event saying so.
      this.downloads.reload();
      const left = await this.data.getSources();
      if (left.length === 0) {
        this.memory.AddingAdditionalSource.set(false);
        this.router.navigateByUrl("/setup");
      }
    });
  }

  protected backupFavorites(source: Source) {
    this.run(`src:${source.id}`, "Favourites saved", "Could not save the favourites", () =>
      this.data.backupFavorites(source, `${sanitizeFileName(source.name ?? "source")}_favs${FAVS_BACKUP}`),
    );
  }

  protected restoreFavorites(source: Source) {
    this.run(`src:${source.id}`, "Favourites restored", "Could not restore the favourites", () =>
      this.data.restoreFavorites(source),
    );
  }

  protected exportSource(source: Source) {
    this.run(`src:${source.id}`, "List exported", "Could not export the list", () =>
      this.data.exportCustomSource(source, sanitizeFileName(source.name ?? "source") + PLAYLIST_EXTENSION),
    );
  }

  // ---- library and advanced ----

  protected clearHistory() {
    this.run("history", "History cleared", "Could not clear the history", () => this.data.clearHistory());
  }

  protected async deleteEverything() {
    this.confirming.set(null);
    if (this.busy()) return;
    this.busy.set("reset");
    this.closing.set(true);
    // The backend deletes the data and then exits the app, so this call
    // never answers on success: only a failure comes back.
    this.data.deleteEverything().catch((e) => {
      this.closing.set(false);
      this.busy.set(null);
      this.error.handleError(e, "Could not delete the data");
    });
  }

  protected openWatch() {
    this.router.navigateByUrl("/welcome?from=settings");
  }

  /** The earlier screens, for what the new ones do not do yet. */
  protected openClassic() {
    this.router.navigateByUrl("/legacy");
  }

  protected openProject() {
    openExternal("https://github.com/Fredolx/open-tv/discussions/69").catch((e) => console.error(e));
  }

  // ---- navigation and keys ----

  protected close() {
    this.router.navigateByUrl("/");
  }

  /** Escape: cancel what is open, then from the panel to its tab, then leave. */
  protected back() {
    if (this.customTools.dismiss()) return;
    if (this.confirming() !== null) {
      this.confirming.set(null);
      return;
    }
    if (this.draft()) {
      this.draft.set(null);
      return;
    }
    const active = document.activeElement as HTMLElement | null;
    if (active?.closest("[data-body]")) {
      this.focus.focus(document.querySelector<HTMLElement>('[data-tabs] [aria-current="true"]'));
      return;
    }
    this.close();
  }

  protected onTabFocus(tab: TabId) {
    if (document.body.dataset["kbd"]) this.tab.set(tab);
  }

  protected onMouseDown() {
    delete document.body.dataset["kbd"];
  }

  protected onKeyDown(event: KeyboardEvent) {
    handlePageKey(event, this.focus, () => this.back());
  }
}

function dropUndefined<T extends object>(value: T): Partial<T> {
  return Object.fromEntries(Object.entries(value ?? {}).filter(([, v]) => v !== undefined && v !== null)) as Partial<T>;
}
