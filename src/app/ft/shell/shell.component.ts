import {
  ChangeDetectionStrategy,
  Component,
  OnDestroy,
  computed,
  inject,
  signal,
  viewChild,
} from "@angular/core";
import { toSignal } from "@angular/core/rxjs-interop";
import { NavigationEnd, Router, RouterOutlet } from "@angular/router";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { filter, map } from "rxjs";
import { ErrorService } from "../../error.service";
import { invoke } from "../../ipc";
import { ToastService } from "../../toast/toast.service";
import { ActionMenuComponent } from "../actions/action-menu.component";
import { ActionMenuService } from "../actions/action-menu.service";
import { CatalogService } from "../data/catalog.service";
import { DetailsService } from "../details/details.service";
import { DetailsSheetComponent } from "../details/details-sheet.component";
import { FocusService } from "../focus/focus.service";
import { Direction } from "../focus/spatial";
import { useFtLook } from "../ft-look";
import { FT_OPTIONS } from "../ft-options";
import { KIND_TAB, MEDIA_KINDS, TabId } from "../models";
import { PlayerService } from "../player/player.service";
import { SearchService } from "../search/search.service";
import { SearchViewComponent } from "../search/search-view.component";
import { NowPlayingComponent } from "./now-playing.component";
import { TopBarComponent } from "./top-bar.component";

/** How long Enter is held before the action menu opens instead of the item. */
const HOLD_FOR_MENU_MS = 550;

const ARROWS: Record<string, Direction> = {
  ArrowUp: "up",
  ArrowDown: "down",
  ArrowLeft: "left",
  ArrowRight: "right",
};

function tabOfUrl(url: string): TabId {
  const first = url.split(/[?#]/)[0].split("/").filter(Boolean)[0];
  return first === "live" || first === "movies" || first === "series" ? first : "home";
}

/**
 * The frame of the new interface: top bar (search, section tabs, settings),
 * the routed page, and the now-playing bar. It also owns the keyboard: arrow
 * movement, the back chain and the ways into search.
 */
@Component({
  selector: "ft-shell",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [
    RouterOutlet,
    TopBarComponent,
    SearchViewComponent,
    NowPlayingComponent,
    DetailsSheetComponent,
    ActionMenuComponent,
  ],
  templateUrl: "./shell.component.html",
  host: {
    class: "grid h-dvh grid-rows-[auto_minmax(0,1fr)_auto] overflow-hidden",
    "(document:keydown)": "onKeyDown($event)",
    "(document:keyup)": "onKeyUp($event)",
    "(document:mousedown)": "onMouseDown()",
    "(document:focusin)": "onFocusIn($event)",
    "(document:focusout)": "onFocusOut()",
  },
})
export class ShellComponent implements OnDestroy {
  private router = inject(Router);
  private catalog = inject(CatalogService);
  private error = inject(ErrorService);
  private toast = inject(ToastService);
  private focus = inject(FocusService);
  private player = inject(PlayerService);
  protected details = inject(DetailsService);
  private menu = inject(ActionMenuService);
  /** An Enter press on an item that has a menu: held long enough, it opens the menu. */
  private heldEnter: { element: HTMLElement; timer: ReturnType<typeof setTimeout> | null } | null = null;
  protected search = inject(SearchService);

  private readonly topBar = viewChild.required(TopBarComponent);

  private readonly url = toSignal(
    this.router.events.pipe(
      filter((event) => event instanceof NavigationEnd),
      map(() => this.router.url),
    ),
    { initialValue: this.router.url },
  );
  /** The section the route shows. */
  readonly routeTab = computed(() => tabOfUrl(this.url()));
  /** The highlighted tab: the search scope while searching, else the section. */
  readonly currentTab = computed(() => (this.search.active() ? this.search.scope() : this.routeTab()));
  readonly tabs = computed(() => {
    const result = this.search.active() ? this.search.result() : null;
    const count = (id: TabId): string | null => {
      if (!result) return null;
      const groups =
        id === "home" ? MEDIA_KINDS.map((k) => result.groups[k]) : [result.groups[MEDIA_KINDS.find((k) => KIND_TAB[k] === id)!]];
      return String(groups.reduce((sum, group) => sum + group.total, 0));
    };
    return (
      [
        ["home", this.search.active() ? "All" : "Home"],
        ["live", "Live"],
        ["movies", "Movies"],
        ["series", "Series"],
      ] as [TabId, string][]
    ).map(([id, label]) => ({ id, label, count: count(id) }));
  });

  private readonly searchFocused = signal(false);
  readonly showRecents = computed(
    () =>
      this.searchFocused() &&
      !this.search.active() &&
      this.search.recents().length > 0 &&
      !this.details.detail(),
  );

  constructor() {
    useFtLook();
    this.start();
  }

  ngOnDestroy() {
    delete document.body.dataset["kbd"];
  }

  /** What the old home screen did on start, minus what the backend now does itself. */
  private async start() {
    this.catalog.invalidate();
    try {
      const { settings, sources } = await this.catalog.loadLibrary();
      if (sources.length === 0) {
        this.router.navigateByUrl("setup");
        return;
      }
      if (settings.zoom) getCurrentWebview().setZoom(Math.trunc(settings.zoom * 100) / 10000);
      if (
        sources.some((s) => s.source_type === 2) &&
        !sessionStorage.getItem("epgCheckedOnStart")
      ) {
        sessionStorage.setItem("epgCheckedOnStart", "true");
        invoke("on_start_check_epg").catch((e) => console.error(e));
      }
      if (settings.refresh_on_start === true && !sessionStorage.getItem("refreshedOnStart")) {
        sessionStorage.setItem("refreshedOnStart", "true");
        this.toast.info("Refreshing all sources...");
        invoke("refresh_all").then(
          () => this.toast.success("All sources refreshed"),
          (e) => this.error.handleError(e, "Failed to refresh all sources"),
        );
      }
    } catch (e) {
      this.error.handleError(e);
      this.router.navigateByUrl("setup");
    }
  }

  // ---- top bar ----

  onSearchInput(value: string) {
    this.search.setQuery(value);
    document.querySelector('[data-zone="content"]')?.scrollTo({ top: 0 });
  }

  /** Sets the query from code (a recent search, Clear) and optionally focuses the box. */
  setQuery(query: string, focusBox: boolean) {
    this.topBar().searchBox.value = query;
    this.search.setQuery(query);
    if (focusBox) this.topBar().searchBox.focus();
  }

  selectTab(tab: TabId) {
    if (this.search.active()) {
      if (FT_OPTIONS.tabsAreSearchScopes) {
        this.search.scope.set(tab);
        return;
      }
      this.setQuery("", false);
    }
    this.router.navigateByUrl(tab === "home" ? "/" : `/${tab}`);
  }

  openSettings() {
    this.router.navigateByUrl("/settings");
  }

  /** Leaves search and opens a section, optionally on one category. */
  goTo(tab: Exclude<TabId, "home">, categoryId?: number) {
    this.setQuery("", false);
    this.router.navigate([`/${tab}`], {
      queryParams: categoryId == null ? {} : { cat: categoryId },
    });
  }

  // ---- keyboard ----

  onMouseDown() {
    delete document.body.dataset["kbd"];
  }

  onFocusIn(event: FocusEvent) {
    this.focus.noteFocus(event.target);
    this.searchFocused.set(this.topBar().ownsSearchFocus(event.target as Element));
  }

  onFocusOut() {
    // The next focusin (if any) follows at once; decide after it.
    setTimeout(() =>
      this.searchFocused.set(this.topBar().ownsSearchFocus(document.activeElement)),
    );
  }

  private focusSearch() {
    if (this.details.detail()) this.details.close();
    const box = this.topBar().searchBox;
    box.focus();
    box.select();
  }

  /** Escape, Backspace or the remote's Back: one step out at a time. */
  back() {
    if (this.menu.state()) {
      this.menu.close();
      return;
    }
    if (this.details.detail()) {
      this.details.close();
      return;
    }
    if (this.search.active()) {
      this.setQuery("", true);
      return;
    }
    const active = document.activeElement as HTMLElement | null;
    const box = this.topBar().searchBox;
    if (active?.closest('[data-zone="content"]')) {
      const category = document.querySelector<HTMLElement>('[data-zone="side"] [aria-current="true"]');
      if (category) {
        this.focus.focus(category);
        return;
      }
    }
    if (active === box) {
      box.blur();
      this.focus.focus(this.focus.first('[data-zone="content"]') ?? this.focus.first("main"));
      return;
    }
    if (this.routeTab() !== "home") {
      this.router.navigateByUrl("/").then(() =>
        requestAnimationFrame(() => this.focus.focus(this.focus.first("main"))),
      );
    }
  }

  onKeyDown(event: KeyboardEvent) {
    const key = event.key;
    const box = this.topBar().searchBox;
    const inBox = event.target === box;
    const target = event.target as HTMLElement | null;
    // Another text field (none in the shell today) keeps its keys.
    const inOtherField =
      !inBox && !!target?.matches?.("input, textarea, select, [contenteditable]");
    document.body.dataset["kbd"] = "1";

    if ((key === "k" && (event.metaKey || event.ctrlKey)) || (key === "/" && !inBox && !inOtherField)) {
      event.preventDefault();
      this.focusSearch();
      return;
    }
    if (event.metaKey || event.ctrlKey || event.altKey || inOtherField) return;
    if (key === "Escape" || key === "BrowserBack" || (key === "Backspace" && !inBox)) {
      event.preventDefault();
      this.back();
      return;
    }
    // The action menu of the focused item: the Menu key or Shift+F10.
    if (key === "ContextMenu" || (key === "F10" && event.shiftKey)) {
      event.preventDefault();
      this.openMenuOf(target);
      return;
    }
    // Enter on an item that has a menu acts on release, so that holding it
    // (the way a remote opens options) can open the menu instead.
    if (key === "Enter" && !inBox && target?.matches?.("[data-menu]")) {
      event.preventDefault();
      if (!event.repeat && !this.heldEnter) {
        const held = {
          element: target,
          timer: setTimeout(() => {
            held.timer = null;
            this.openMenuOf(target);
          }, HOLD_FOR_MENU_MS) as ReturnType<typeof setTimeout> | null,
        };
        this.heldEnter = held;
      }
      return;
    }
    const direction = ARROWS[key];
    if (inBox) {
      if (key === "Enter") {
        const first =
          this.focus.byKey("top") ?? this.focus.first('ft-search-view [data-zone="content"]');
        if (this.search.active() && first) {
          event.preventDefault();
          first.click();
        }
        return;
      }
      if (direction === "down") {
        event.preventDefault();
        const recent = this.focus.first('[data-zone="pop"]');
        if (recent) this.focus.focus(recent);
        else this.focus.move("down");
        return;
      }
      if (
        direction === "right" &&
        box.selectionStart === box.value.length &&
        box.selectionEnd === box.value.length
      ) {
        event.preventDefault();
        this.focus.move("right");
      }
      return;
    }
    if (direction) {
      event.preventDefault();
      this.focus.move(direction);
      return;
    }
    // Type anywhere to search: the key itself lands in the box.
    if (key.length === 1 && key !== " " && !this.details.detail() && !this.menu.state()) box.focus();
  }

  onKeyUp(event: KeyboardEvent) {
    if (event.key !== "Enter" || !this.heldEnter) return;
    const { element, timer } = this.heldEnter;
    this.heldEnter = null;
    // Released before the hold time: an ordinary press.
    if (timer) {
      clearTimeout(timer);
      if (element.isConnected) element.click();
    }
  }

  private openMenuOf(target: HTMLElement | null) {
    const element = target?.closest<HTMLElement>("[data-menu]");
    if (!element || this.menu.state()) return;
    // The item opens its own menu, as it does for a right-click.
    element.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
  }
}
