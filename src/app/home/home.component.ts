import { AfterViewInit, Component, ElementRef, HostListener, NgZone, OnDestroy, QueryList, ViewChild, ViewChildren, ChangeDetectionStrategy, inject } from "@angular/core";
import { Router } from "@angular/router";
import { Shortcut, findShortcut, isTextEntry } from "../shortcuts/shortcuts";
import { Subscription, debounce, filter, fromEvent, map, skip, tap, timer } from "rxjs";
import { MemoryService } from "../memory.service";
import { Channel } from "../models/channel";
import { ViewMode } from "../models/viewMode";
import { MediaType } from "../models/mediaType";
import { ToastService } from "../toast/toast.service";
import { FocusArea, FocusAreaPrefix } from "../models/focusArea";
import { invoke } from "@tauri-apps/api/core";
import { Source } from "../models/source";
import { Filters } from "../models/filters";
import { SourceType } from "../models/sourceType";
import { animate, state, style, transition, trigger } from "@angular/animations";
import { ErrorService } from "../error.service";
import { Settings } from "../models/settings";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { SortType } from "../models/sortType";
import { getVersion } from "@tauri-apps/api/app";
import { NgbModal } from "@ng-bootstrap/ng-bootstrap";
import { WhatsNewModalComponent } from "../whats-new-modal/whats-new-modal.component";
import { LAST_SEEN_VERSION } from "../models/localStorage";
import { isInputFocused } from "../utils";
import { Node } from "../models/node";
import { NodeType } from "../models/nodeType";
import { Stack } from "../models/stack";

import { BulkActionType } from '../models/bulkActionType';
import { LatestGuard, searchDebounceMs } from "./search-pipeline";
import { ChannelTileComponent } from "../channel-tile/channel-tile.component";
import { ShortcutHelpComponent } from "../shortcuts/shortcut-help.component";
import { MatMenuTrigger, MatMenu, MatMenuItem } from "@angular/material/menu";
import { SortButtonComponent } from "./sort-button/sort-button.component";
import { NgClass } from "@angular/common";
import { FormsModule } from "@angular/forms";
import { TileMenuComponent } from "./tile-menu/tile-menu.component";


@Component({
    selector: "app-home",
    templateUrl: "./home.component.html",
    styleUrl: "./home.component.css",
    animations: [
        trigger("fadeInOut", [
            transition(":enter", [
                style({ opacity: 0, height: 0, padding: "0", margin: "0" }),
                animate("250ms", style({ opacity: 1, height: "*", padding: "*", margin: "*" })),
            ]),
            transition(":leave", [
                style({ opacity: 1, height: "*", padding: "*", margin: "*" }),
                animate("250ms", style({ opacity: 0, height: 0, padding: "0", margin: "0" })),
            ]),
        ]),
        trigger("fade", [
            state("visible", style({
                opacity: 1,
            })),
            state("hidden", style({
                opacity: 0,
            })),
            transition("visible => hidden", [animate("250ms ease-out")]),
            transition("hidden => visible", [animate("250ms ease-in")]),
        ]),
    ],
    changeDetection: ChangeDetectionStrategy.Eager,
    imports: [ShortcutHelpComponent, MatMenuTrigger, MatMenu, MatMenuItem, SortButtonComponent, NgClass, FormsModule, ChannelTileComponent, TileMenuComponent]
})
export class HomeComponent implements AfterViewInit, OnDestroy {
  private router = inject(Router);
  memory = inject(MemoryService);
  toast = inject(ToastService);
  private error = inject(ErrorService);
  private modal = inject(NgbModal);
  private zone = inject(NgZone);

  channels: Channel[] = [];
  readonly viewModeEnum = ViewMode;
  bulkActionType = BulkActionType;
  readonly mediaTypeEnum = MediaType;
  @ViewChild("search") search!: ElementRef;
  @ViewChild("loadMoreSentinel") loadMoreSentinel!: ElementRef<HTMLElement>;
  @ViewChild("topMarker") topMarker!: ElementRef<HTMLElement>;
  @ViewChildren(ChannelTileComponent) tiles!: QueryList<ChannelTileComponent>;
  @ViewChild("retryButton") retryButton?: ElementRef<HTMLButtonElement>;
  readonly skeletonTiles = Array.from({ length: 12 });
  /** Set when the last request failed; `more` tells which Retry applies. */
  loadError?: { more: boolean; error: unknown };
  emptyMessage?: { title: string; hint?: string };
  private loadMoreObserver?: IntersectionObserver;
  private topObserver?: IntersectionObserver;
  shortcuts: Shortcut[] = [];
  helpOpen = false;
  focus: number = 0;
  focusArea = FocusArea.Tiles;
  viewType = ViewMode.All;
  subscriptions: Subscription[] = [];
  filters?: Filters;
  chkLiveStream = true;
  chkMovie = true;
  chkSerie = true;
  reachedMax = false;
  readonly PAGE_SIZE = 36;
  channelsVisible = true;
  // True from the start so the first paint shows placeholders, not a blank page.
  loading = true;
  private loadGuard = new LatestGuard();
  private lastQueryMs?: number;
  nodeStack: Stack = new Stack();
  showScrollTop = false;
  /** Index of the focused toolbar icon, or null when focus is elsewhere. */
  private toolbarIndex: number | null = null;
  private readonly TOOLBAR_SIZE = 5;
  /** How close to the viewport the end of the list gets before paging. */
  private readonly LOAD_MORE_MARGIN_PX = 400;

  /** Keeps a tile alive when a reload returns the same item again. */
  trackChannel(_index: number, channel: Channel) {
    return `${channel.media_type}:${channel.id}`;
  }

  scrollToTop() {
    window.scrollTo({ top: 0, behavior: "smooth" });
  }

  constructor() {
    this.getSources();
  }

  getSources() {
    let get_settings = invoke("get_settings");
    let get_sources = invoke("get_sources");
    Promise.all([get_settings, get_sources])
      .then((data) => {
        let settings = data[0] as Settings;
        let sources = data[1] as Source[];
        if (settings.zoom) getCurrentWebview().setZoom(Math.trunc(settings.zoom! * 100) / 10000);
        this.memory.trayEnabled = settings.enable_tray_icon ?? true;
        this.memory.AlwaysAskSave = settings.always_ask_save ?? false;
        this.memory.Sources = new Map(sources.filter((x) => x.enabled).map(s => [s.id!, s]));
        if (sources.length == 0) this.reset();
        else {
          getVersion().then((version) => {
            if (localStorage.getItem(LAST_SEEN_VERSION) != version) {
              this.memory.AppVersion = version;
              this.memory.ModalRef = this.modal.open(WhatsNewModalComponent, {
                backdrop: "static",
                size: "xl",
                keyboard: false,
              });
              this.memory.ModalRef.componentInstance.name = "WhatsNewModal";
              // Without this the closed dialog keeps blocking arrow-key navigation.
              const clear = () => (this.memory.ModalRef = undefined);
              this.memory.ModalRef.result.then(clear, clear);
            }
          });
          sources
            .filter((x) => x.source_type == SourceType.Custom)
            .map((x) => x.id!)
            .forEach((x) => this.memory.CustomSourceIds?.add(x));
          sources
            .filter((x) => x.source_type == SourceType.Xtream)
            .map((x) => x.id!)
            .forEach((x) => this.memory.XtreamSourceIds.add(x));
          if (
            this.memory.XtreamSourceIds.size > 0 &&
            !sessionStorage.getItem("epgCheckedOnStart")
          ) {
            sessionStorage.setItem("epgCheckedOnStart", "true");
            invoke("on_start_check_epg");
          }
          this.filters = {
            source_ids: Array.from(this.memory.Sources.keys()),
            view_type: settings.default_view ?? ViewMode.All,
            media_types: [MediaType.livestream, MediaType.movie, MediaType.serie],
            page: 1,
            use_keywords: false,
            sort: SortType.provider,
          };
          if (settings.default_sort != undefined && settings.default_sort != SortType.provider) {
            this.memory.Sort.next([settings.default_sort, false]);
            this.filters.sort = settings.default_sort;
          }
          this.chkSerie = this.anyXtream();
          if (settings.refresh_on_start === true && !sessionStorage.getItem("refreshedOnStart")) {
            sessionStorage.setItem("refreshedOnStart", "true");
            this.refreshOnStart().then((_) => _);
          }
          this.load().then((_) => _);
        }
      })
      .catch((e) => {
        this.error.handleError(e);
        this.reset();
      });
  }

  async refreshOnStart() {
    this.toast.info("Refreshing all sources... (refresh on start enabled)");
    await this.memory.tryIPC(
      "Successfully refreshed all sources (refresh on start enabled)",
      "Failed to refresh all sources (refresh on start enabled)",
      async () => {
        await invoke("refresh_all");
      },
    );
  }

  async reload() {
    await this.load();
  }

  reset() {
    this.router.navigateByUrl("setup");
  }

  async addEvents() {
    this.subscriptions.push(
      this.memory.HideChannels.subscribe((val) => {
        this.channelsVisible = val;
      }),
    );
    this.subscriptions.push(
      this.memory.SetFocus.subscribe((focus) => {
        this.focus = focus;
        this.focusArea = FocusArea.Tiles;
        this.toolbarIndex = null;
      }),
    );
    this.subscriptions.push(
      this.memory.SetNode.subscribe(async (dto) => {
        this.nodeStack.add(
          new Node(
            dto.id,
            dto.name,
            dto.type,
            this.filters?.query,
            this.filters?.view_type,
          ),
        );
        if (dto.type == NodeType.Category) this.filters!.group_id = dto.id;
        else if (dto.type == NodeType.Series) {
          this.filters!.series_id = dto.id;
          this.filters!.source_ids = [dto.sourceId!];
        } else if (dto.type == NodeType.Season) this.filters!.season = dto.id;

        if (this.filters!.view_type == ViewMode.Hidden) {
          this.filters!.view_type = ViewMode.Categories;
        }

        this.clearSearch();
        await this.load();
        if (this.focusArea == FocusArea.Tiles) this.selectFirstChannelDelayed(100);
      }),
    );
    this.subscriptions.push(
      this.memory.Refresh.subscribe((scroll) => {
        this.load();
        if(scroll)
          window.scrollTo({ top: 0, behavior: "instant" });
      }),
    );
    this.subscriptions.push(
      this.memory.Sort.pipe(skip(1)).subscribe(async ([sort, load]) => {
        if (!this.filters || !load) return;
        this.filters!.sort = sort;
        await this.load();
      }),
    );
  }

  clearSearch() {
    this.search.nativeElement.value = "";
    this.filters!.query = "";
  }

  async loadMore() {
    this.load(true);
  }

  /**
   * Runs the current filters against the backend.
   * Only the most recent call may apply its result: a response that arrives
   * after a newer request was issued is dropped. `filters.page` is committed
   * only when a page was actually applied, so a failed or superseded
   * "load more" never leaves the page counter ahead of what is on screen.
   */
  async load(more = false) {
    if (!this.filters) return;
    // Any request already in flight is either the same page or a newer view.
    if (more && this.loading) return;
    const token = this.loadGuard.next();
    const page = more ? this.filters.page + 1 : 1;
    const request: Filters = {
      ...this.filters,
      source_ids: [...this.filters.source_ids],
      media_types: [...this.filters.media_types],
      page: page,
    };
    this.loading = true;
    this.loadError = undefined;
    const started = performance.now();
    try {
      let channels: Channel[] = await invoke("search", { filters: request });
      if (!this.loadGuard.isCurrent(token)) return;
      if (request.query) this.lastQueryMs = performance.now() - started;
      this.filters.page = page;
      if (!more) {
        this.channels = channels;
        // prevent flicker of hiding opacity
        this.viewType = request.view_type;
      } else {
        this.channels = this.channels.concat(channels);
      }
      this.reachedMax = channels.length < this.PAGE_SIZE;
      this.emptyMessage = this.channels.length == 0 ? this.describeEmpty(request) : undefined;
      this.recheckLoadMore();
    } catch (e) {
      if (!this.loadGuard.isCurrent(token)) return;
      console.error(e);
      this.loadError = { more: more, error: e };
      // With no tiles there is nothing else for a remote to land on. Never
      // take focus away from someone who is typing.
      if (!more && this.channels.length == 0 && !this.searchFocused())
        setTimeout(() => this.retryButton?.nativeElement.focus());
    }
    // Whatever was on screen stays on screen, including after a failure.
    this.channelsVisible = true;
    this.loading = false;
  }

  showLoadErrorDetails() {
    if (this.loadError) this.error.showDetails(this.loadError.error);
  }

  private describeEmpty(request: Filters): { title: string; hint?: string } {
    if (request.media_types.length == 0)
      return { title: "Nothing to show", hint: "Turn on at least one media type above." };
    if (request.query)
      return {
        title: `No results for "${request.query}"`,
        hint: request.use_keywords
          ? "Keyword search is on. Try fewer words, or turn it off."
          : "Check the spelling, or try a shorter search.",
      };
    switch (request.view_type) {
      case ViewMode.Favorites:
        return { title: "No favorites yet", hint: "Open a channel's menu and choose Favorite." };
      case ViewMode.History:
        return { title: "Nothing watched yet" };
      case ViewMode.Hidden:
        return { title: "Nothing is hidden" };
      default:
        return { title: "Nothing to show here" };
    }
  }

  /**
   * Replaces a window scroll listener: the browser tells us when the end of
   * the list comes within reach and when the top of the page leaves the view.
   */
  private observeScroll() {
    this.loadMoreObserver = new IntersectionObserver(
      (entries) => {
        if (!entries.some((entry) => entry.isIntersecting)) return;
        // The entry describes the layout when it was observed; a page may
        // have been added since, so measure again before asking for more.
        const top = this.loadMoreSentinel.nativeElement.getBoundingClientRect().top;
        if (top > window.innerHeight + this.LOAD_MORE_MARGIN_PX) return;
        // Rows of the last page not rendered yet: the re-check that follows
        // every page will ask again once they are.
        if (this.tiles.length !== this.channels.length) return;
        this.zone.run(() => {
          if (this.reachedMax || this.loading || this.channels.length == 0) return;
          this.loadMore();
        });
      },
      { rootMargin: `0px 0px ${this.LOAD_MORE_MARGIN_PX}px 0px` },
    );
    this.loadMoreObserver.observe(this.loadMoreSentinel.nativeElement);
    this.topObserver = new IntersectionObserver(
      (entries) => {
        const atTop = entries[entries.length - 1].isIntersecting;
        if (this.showScrollTop !== !atTop) this.zone.run(() => (this.showScrollTop = !atTop));
      },
      { rootMargin: "300px 0px 0px 0px" },
    );
    this.topObserver.observe(this.topMarker.nativeElement);
  }

  /**
   * An observer only reports changes. If the sentinel is still within reach
   * after a page was added (tall window, short page), ask again.
   */
  private recheckLoadMore() {
    if (!this.loadMoreObserver || this.reachedMax) return;
    // After the next frame, so the new rows are laid out before measuring.
    requestAnimationFrame(() =>
      setTimeout(() => {
        const sentinel = this.loadMoreSentinel?.nativeElement;
        if (!sentinel || !this.loadMoreObserver) return;
        this.loadMoreObserver.unobserve(sentinel);
        this.loadMoreObserver.observe(sentinel);
      }),
    );
  }

  ngAfterViewInit(): void {
    this.observeScroll();
    this.addEvents().then((_) => _);
    this.subscriptions.push(
      fromEvent(this.search.nativeElement, "input")
        .pipe(
          map((event: any) => (event.target.value ?? "") as string),
          tap(() => {
            this.focus = 0;
            this.focusArea = FocusArea.Tiles;
          }),
          debounce((term) => timer(searchDebounceMs(term, this.lastQueryMs))),
          // Read the box again: it may have been cleared from code while the
          // debounce was pending. Compare against the applied query rather
          // than the previous emission for the same reason.
          map(() => (this.search.nativeElement.value ?? "") as string),
          filter((term) => term !== (this.filters?.query ?? "")),
        )
        .subscribe(async (term: string) => {
          if (!this.filters) return;
          this.filters.query = term;
          await this.load();
        }),
    );

    this.shortcuts.push(
      {
        key: ["ctrl + f", "ctrl + space", "cmd + f"],
        label: "Search",
        description: "Go to search",
        preventDefault: true,
        allowInInput: true,
        command: (_) => this.focusSearch(),
      },
      {
        key: ["ctrl + a", "cmd + a"],
        label: "Switching modes",
        description: "Selects the all channels view",
        preventDefault: true,
        command: async (_) => await this.switchMode(this.viewModeEnum.All),
      },
      {
        key: ["ctrl + s", "cmd + s"],
        label: "Switching modes",
        description: "Selects the categories view",
        command: async (_) => await this.switchMode(this.viewModeEnum.Categories),
      },
      {
        key: ["ctrl + d", "cmd + d"],
        label: "Switching modes",
        description: "Selects the history view",
        command: async (_) => await this.switchMode(this.viewModeEnum.History),
      },
      {
        key: ["ctrl + r", "cmd + r"],
        label: "Switching modes",
        description: "Selects the favorites view",
        command: async (_) => await this.switchMode(this.viewModeEnum.Favorites),
      },
      {
        key: "ctrl + q",
        label: "Media Type Filters",
        description: "Enable/Disable livestreams",
        preventDefault: true,
        allowInInput: true,
        command: async (_) => {
          this.chkLiveStream = !this.chkLiveStream;
          this.updateMediaTypes(MediaType.livestream);
        },
      },
      {
        key: "ctrl + w",
        label: "Media Type Filters",
        description: "Enable/Disable movies",
        preventDefault: true,
        allowInInput: true,
        command: async (_) => {
          this.chkMovie = !this.chkMovie;
          this.updateMediaTypes(MediaType.movie);
        },
      },
      {
        key: "ctrl + e",
        label: "Media Type Filters",
        description: "Enable/Disable series",
        preventDefault: true,
        allowInInput: true,
        command: async (_) => {
          this.chkSerie = !this.chkSerie;
          this.updateMediaTypes(MediaType.serie);
        },
      },
      {
        key: ["m", "shift + f10"],
        label: "Navigation",
        description: "Open the menu of the selected channel",
        preventDefault: true,
        command: (_) => this.openFocusedTileMenu(),
      },
      {
        key: "left",
        label: "Navigation",
        description: "Go left",
        allowInInput: true,
        command: async (_) => await this.nav("ArrowLeft"),
      },
      {
        key: "right",
        label: "Navigation",
        description: "Go right",
        allowInInput: true,
        command: async (_) => await this.nav("ArrowRight"),
      },
      {
        key: "up",
        label: "Navigation",
        description: "Go up",
        allowInInput: true,
        preventDefault: true,
        command: async (_) => await this.nav("ArrowUp"),
      },
      {
        key: "down",
        label: "Navigation",
        description: "Go down",
        allowInInput: true,
        preventDefault: true,
        command: async (_) => await this.nav("ArrowDown"),
      },
    );
  }

  updateMediaTypes(mediaType: MediaType) {
    let index = this.filters!.media_types.indexOf(mediaType);
    if (index == -1) this.filters!.media_types.push(mediaType);
    else this.filters!.media_types.splice(index, 1);
    this.load();
  }

  filtersVisible() {
    return !this.filters?.series_id;
  }

  async switchMode(viewMode: ViewMode) {
    if (viewMode == this.filters?.view_type) return;
    this.filters!.series_id = undefined;
    this.filters!.group_id = undefined;
    this.filters!.view_type = viewMode;
    this.filters!.season = undefined;
    this.clearSearch();
    this.nodeStack.clear();
    await this.load();
  }

  searchFocused(): boolean {
    return document.activeElement?.id == "search";
  }

  focusSearch() {
    this.toolbarIndex = null;
    if (this.searchFocused()) {
      this.selectFirstChannel();
      return;
    } else {
      this.focus = 0;
      this.focusArea = FocusArea.Tiles;
    }
    window.scrollTo({ top: 0, behavior: "smooth" });
    this.search.nativeElement.focus({
      preventScroll: true,
    });
  }

  async goBackHotkey() {
    if (this.memory.ModalRef) {
      if (
        this.memory.ModalRef.componentInstance.name != "RestreamModalComponent" ||
        !this.memory.ModalRef.componentInstance.started
      )
        this.memory.ModalRef.close("close");
      return;
    } else if (this.memory.currentContextMenu?.menuOpen) {
      this.closeContextMenu();
    } else if (this.searchFocused()) {
      this.selectFirstChannel();
    } else if (this.filters?.query) {
      if (this.filters?.query) {
        this.clearSearch();
        await this.load();
      }
      this.selectFirstChannelDelayed(100);
    } else if (this.nodeStack.hasNodes()) {
      await this.goBack();
      this.selectFirstChannelDelayed(100);
    } else {
      this.selectFirstChannel();
    }
  }

  selectFirstChannelDelayed(milliseconds: number) {
    setTimeout(() => this.selectFirstChannel(), milliseconds);
  }

  async goBack() {
    var node = this.nodeStack.pop();
    if (node.type == NodeType.Category) this.filters!.group_id = undefined;
    else if (node.type == NodeType.Series) {
      this.filters!.series_id = undefined;
      this.filters!.source_ids = Array.from(this.memory.Sources.keys());
    } else if (node.type == NodeType.Season) {
      this.filters!.season = undefined;
    }
    if (node.query) {
      this.search.nativeElement.value = node.query;
      this.filters!.query = node.query;
    }
    if (node.fromViewType && this.filters!.view_type !== node.fromViewType) {
      this.filters!.view_type = node.fromViewType;
    }
    await this.load();
  }

  openSettings() {
    this.router.navigateByUrl("settings");
  }

  /** Opens the action menu of whichever tile currently has keyboard focus. */
  openFocusedTileMenu() {
    if (this.memory.currentContextMenu?.menuOpen || this.memory.ModalRef) return;
    const match = /^tile-(\d+)$/.exec(document.activeElement?.id ?? "");
    if (!match) return;
    const index = parseInt(match[1]);
    this.tiles.find((tile) => tile.id() === index)?.openMenuFromKeyboard();
  }

  private focusToolbar(index: number) {
    this.toolbarIndex = Math.max(0, Math.min(this.TOOLBAR_SIZE - 1, index));
    document.getElementById(`toolbar-${this.toolbarIndex}`)?.focus();
  }

  private focusViewModes() {
    this.toolbarIndex = null;
    this.focusArea = FocusArea.ViewMode;
    this.focus = 0;
    document.getElementById(`${FocusAreaPrefix[FocusArea.ViewMode]}0`)?.focus();
  }

  private navToolbar(key: string) {
    const index = this.toolbarIndex ?? 0;
    switch (key) {
      case "ShiftTab":
      case "ArrowLeft":
        this.focusToolbar(index - 1);
        break;
      case "Tab":
      case "ArrowRight":
        this.focusToolbar(index + 1);
        break;
      case "ArrowUp":
        this.toolbarIndex = null;
        this.search.nativeElement.focus();
        break;
      case "ArrowDown":
        this.focusViewModes();
        break;
    }
  }

  /**
   * Rows from top to bottom: search box, toolbar icons (reload, sort,
   * keywords, bulk actions, settings), view modes, media filters, tiles.
   */
  async nav(key: string) {
    if (this.searchFocused()) {
      // Left/right/up stay with the text cursor; down leaves the box.
      if (key == "ArrowDown") this.focusViewModes();
      return;
    }
    if (this.memory.currentContextMenu?.menuOpen || this.memory.ModalRef) {
      return;
    }
    if (this.toolbarIndex !== null) {
      this.navToolbar(key);
      return;
    }
    if (this.focusArea != FocusArea.Tiles && (key == "ArrowUp" || key == "ArrowDown")) {
      // The view-mode and filter rows are one row high: up/down leaves them.
      if (key == "ArrowUp" && this.focusArea == FocusArea.ViewMode) this.focusToolbar(0);
      else this.changeFocusArea(key == "ArrowDown");
      return;
    }
    const rowStep = this.tileColumns();
    let tmpFocus = 0;
    switch (key) {
      case "ArrowUp":
        tmpFocus -= rowStep;
        break;
      case "ArrowDown":
        tmpFocus += rowStep;
        break;
      case "ShiftTab":
      case "ArrowLeft":
        tmpFocus -= 1;
        break;
      case "Tab":
      case "ArrowRight":
        tmpFocus += 1;
        break;
    }
    let goOverSize = this.shortFiltersMode() ? 1 : 2;
    tmpFocus += this.focus;
    if (tmpFocus < 0) {
      this.changeFocusArea(false);
    } else if (tmpFocus > goOverSize && this.focusArea == FocusArea.Filters) {
      this.changeFocusArea(true);
    } else if (tmpFocus > 4 && this.focusArea == FocusArea.ViewMode) {
      this.changeFocusArea(true);
    } else if (
      this.focusArea == FocusArea.Tiles &&
      tmpFocus >= this.filters!.page * this.PAGE_SIZE &&
      !this.reachedMax
    )
      await this.loadMore();
    else {
      if (tmpFocus >= this.channels.length && this.focusArea == FocusArea.Tiles)
        tmpFocus = (this.channels.length == 0 ? 1 : this.channels.length) - 1;
      this.focus = tmpFocus;
      setTimeout(() => {
        document.getElementById(`${FocusAreaPrefix[this.focusArea]}${this.focus}`)?.focus();
      }, 0);
    }
  }

  /** How many tiles the grid currently shows per row (1 on narrow screens). */
  private tileColumns(): number {
    const first = document.getElementById(`${FocusAreaPrefix[FocusArea.Tiles]}0`);
    if (!first) return 1;
    const top = first.getBoundingClientRect().top;
    let columns = 1;
    while (columns < this.channels.length) {
      const next = document.getElementById(`${FocusAreaPrefix[FocusArea.Tiles]}${columns}`);
      if (!next || Math.abs(next.getBoundingClientRect().top - top) > 1) break;
      columns++;
    }
    return columns;
  }

  shortFiltersMode() {
    return this.filters?.source_ids.findIndex((x) => this.memory.XtreamSourceIds.has(x)) == -1;
  }

  anyXtream() {
    return Array.from(this.memory.Sources.values()).findIndex((x) => x.source_type == SourceType.Xtream) != -1;
  }

  changeFocusArea(down: boolean) {
    let increment = down ? 1 : -1;
    this.focusArea += increment;
    if (this.focusArea == FocusArea.Filters && !this.filtersVisible()) this.focusArea += increment;
    if (this.focusArea < 0) this.focusArea = 0;
    this.applyFocusArea(down);
  }

  applyFocusArea(down: boolean) {
    this.toolbarIndex = null;
    this.focus = down
      ? 0
      : this.focusArea == FocusArea.Filters
        ? this.shortFiltersMode()
          ? 1
          : 2
        : 4;
    let id = FocusAreaPrefix[this.focusArea] + this.focus;
    document.getElementById(id)?.focus();
  }

  @HostListener("document:keydown", ["$event"])
  onKeyDown(event: KeyboardEvent) {
    if (event.key == "F1") {
      this.helpOpen = !this.helpOpen;
      event.preventDefault();
      return;
    }
    if (this.helpOpen) {
      // The help overlay swallows keys; Escape or Back closes it.
      if (event.key == "Escape" || event.key == "BrowserBack") {
        this.helpOpen = false;
        event.preventDefault();
      }
      return;
    }
    const shortcut = findShortcut(this.shortcuts, event, isTextEntry(event.target));
    if (shortcut) {
      if (shortcut.preventDefault) event.preventDefault();
      shortcut.command(event);
    }
    if (
      event.key == "Escape" ||
      event.key == "BrowserBack" ||
      (event.key == "Backspace" && !isInputFocused())
    ) {
      this.goBackHotkey();
      event.preventDefault();
    }
    if (event.key == "Tab" && !this.memory.ModalRef) {
      event.preventDefault();
      this.nav(event.shiftKey ? "ShiftTab" : "Tab");
    }
    if (event.key == "Enter" && this.focusArea == FocusArea.Filters)
      (document.activeElement as any).click();
  }

  selectFirstChannel() {
    this.toolbarIndex = null;
    this.focusArea = FocusArea.Tiles;
    this.focus = 0;
    (document.getElementById("first")?.firstChild as HTMLElement)?.focus();
  }

  closeContextMenu() {
    if (this.memory.currentContextMenu?.menuOpen) {
      this.memory.currentContextMenu?.closeMenu();
    }
  }

  ngOnDestroy() {
    this.loadMoreObserver?.disconnect();
    this.topObserver?.disconnect();
    this.subscriptions.forEach((x) => x.unsubscribe());
  }

  async toggleKeywords() {
    this.filters!.use_keywords = !this.filters!.use_keywords;
    await this.load();
  }

  async bulkAction(action: BulkActionType) {
    if (this.filters?.series_id && !this.filters?.season) {
      return;
    }
    const actionName = BulkActionType[action].toLowerCase();
    try {
      await invoke("bulk_update", { filters: this.filters, action: action });
      await this.load();
      this.toast.success(`Successfully executed bulk update: ${actionName}`);
    } catch (e) {
      this.error.handleError(e);
    }
  }
}
