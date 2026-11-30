import { ChangeDetectionStrategy, Component, ElementRef, OnDestroy, effect, inject, untracked, viewChild } from "@angular/core";
import { NavigationEnd, Router, RouterOutlet } from "@angular/router";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { ErrorService } from "../../error.service";
import { invoke } from "../../ipc";
import { ToastService } from "../../toast/toast.service";
import { ActionMenuComponent } from "../actions/action-menu.component";
import { ActionMenuService } from "../actions/action-menu.service";
import { CatalogService } from "../data/catalog.service";
import { DetailsService } from "../details/details.service";
import { FocusService } from "../focus/focus.service";
import { Direction } from "../focus/spatial";
import { useFtLook } from "../ft-look";
import { SearchService } from "../search/search.service";
import { SearchViewComponent } from "../search/search-view.component";
import { ViewPrefsService } from "../view-prefs.service";
import { FiltersComponent } from "../filters/filters.component";
import { CustomListsService } from "../custom/custom-lists.service";
import { DownloadsStore } from "../downloads/downloads.store";
import { FiltersService } from "../filters/filters.service";
import { PaneService } from "../pane/pane.service";
import { PreviewPaneComponent } from "../pane/preview-pane.component";
import { NowPlayingComponent } from "./now-playing.component";

/** How long Enter is held before the action menu opens instead of the item. */
const HOLD_FOR_MENU_MS = 550;

const ARROWS: Record<string, Direction> = {
  ArrowUp: "up",
  ArrowDown: "down",
  ArrowLeft: "left",
  ArrowRight: "right",
};

/**
 * The frame of the interface: one column with the now-playing line, the
 * search line and, beneath it, a list. The list is the routed page (the
 * user's own things, or a category being browsed) until something is typed;
 * then it is the search results. The shell also owns the keyboard: arrow
 * movement, the step-back chain and the ways into search.
 */
@Component({
  selector: "ft-shell",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [
    FiltersComponent,
    PreviewPaneComponent,
    RouterOutlet,
    SearchViewComponent,
    NowPlayingComponent,
    ActionMenuComponent,
  ],
  templateUrl: "./shell.component.html",
  host: {
    "(document:keydown)": "onKeyDown($event)",
    "(document:keyup)": "onKeyUp($event)",
    "(document:mousedown)": "onMouseDown()",
    "(document:focusin)": "onFocusIn($event)",
  },
})
export class ShellComponent implements OnDestroy {
  private router = inject(Router);
  private catalog = inject(CatalogService);
  private error = inject(ErrorService);
  private toast = inject(ToastService);
  private focus = inject(FocusService);
  private menu = inject(ActionMenuService);
  protected details = inject(DetailsService);
  protected search = inject(SearchService);
  protected prefs = inject(ViewPrefsService);
  private filters = inject(FiltersService);
  private downloads = inject(DownloadsStore);
  private customLists = inject(CustomListsService);
  protected pane = inject(PaneService);

  private readonly box = viewChild.required<ElementRef<HTMLInputElement>>("q");
  private readonly scroller = viewChild.required<ElementRef<HTMLElement>>("scroller");
  /** An Enter press on an item that has a menu: held long enough, it opens the menu. */
  private heldEnter: { element: HTMLElement; timer: ReturnType<typeof setTimeout> | null } | null = null;

  constructor() {
    useFtLook();
    this.start();
    // A search held in the address (a reload, a link) is taken up again.
    const initial = this.filters.initialSearch();
    if (initial.query) {
      this.search.setQuery(initial.query);
      this.search.scope.set(initial.kind);
    }
    // The pane shows the best match while the user is still in the search line; a new list empties it.
    effect(() => {
      const active = this.search.active();
      const top = this.search.result()?.top;
      untracked(() => {
        if (active && top && !this.pane.engaged()) this.pane.show(top, "t" + top.id);
        else if (!active) this.pane.clear();
      });
    });
    // Going to another page from a search result (a link to Downloads, say) leaves the search.
    let path = this.router.url.split(/[?#]/)[0];
    this.router.events.subscribe((event) => {
      if (!(event instanceof NavigationEnd)) return;
      const next = event.urlAfterRedirects.split(/[?#]/)[0];
      if (next !== path && this.search.active()) this.setQuery("", false);
      path = next;
      if (!this.search.active()) this.pane.clear();
    });
    // A custom channel or category changed: search results and the pane may be stale.
    let customSeen = this.customLists.revision();
    effect(() => {
      const revision = this.customLists.revision();
      if (revision !== customSeen) {
        untracked(() => {
          this.pane.clear();
          this.catalog.loadCategoryNames();
          if (this.search.active()) this.search.retry();
        });
      }
      customSeen = revision;
    });
    // The address follows the search once it has settled, and forgets it when it ends.
    let wasActive = !!initial.query;
    effect(() => {
      const active = this.search.active();
      const settled = this.search.result()?.requested;
      untracked(() => {
        if (active !== wasActive) {
          wasActive = active;
          this.filters.searchToggled();
        } else if (active && settled) {
          this.filters.syncSearch();
        }
      });
    });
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
      // Lines say which category an item is in.
      this.catalog.loadCategoryNames();
      // What is downloaded, for the marks on items; followed from here on.
      this.downloads.load();
      if (settings.zoom) getCurrentWebview().setZoom(Math.trunc(settings.zoom * 100) / 10000);
      if (sources.some((s) => s.source_type === 2) && !sessionStorage.getItem("epgCheckedOnStart")) {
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

  // ---- the search line ----

  protected onSearchInput(value: string) {
    this.details.close();
    this.search.setQuery(value);
    this.scroller().nativeElement.scrollTop = 0;
  }

  /** Sets the query from code and optionally focuses the search line. */
  protected setQuery(query: string, focusBox: boolean) {
    this.box().nativeElement.value = query;
    this.search.setQuery(query);
    if (focusBox) this.box().nativeElement.focus();
  }

  /** Leaves search for a place in the browse tree. */
  protected goTo(path: string) {
    this.setQuery("", false);
    this.router.navigateByUrl(path).then(() => this.focusList());
  }

  private focusList() {
    requestAnimationFrame(() => this.focus.focus(this.focus.first('[data-zone="list"]')));
  }

  // ---- keyboard ----

  protected onMouseDown() {
    delete document.body.dataset["kbd"];
  }

  protected onFocusIn(event: FocusEvent) {
    this.focus.noteFocus(event.target);
  }

  private focusSearch() {
    const box = this.box().nativeElement;
    box.focus();
    box.select();
  }

  /** Escape, Backspace or the remote's Back: one step out at a time. */
  back() {
    if (this.menu.state()) {
      this.menu.close();
      return;
    }
    // From the preview pane back to the line it shows.
    const shown = this.pane.shown();
    if (shown && (document.activeElement as HTMLElement | null)?.closest('[data-zone="pane"]')) {
      this.focus.focus(this.focus.byKey(shown.key));
      return;
    }
    const open = this.details.open();
    if (open) {
      // Close the expanded line and stay on it.
      this.details.close();
      requestAnimationFrame(() => this.focus.focus(this.focus.byKey(open.key)));
      return;
    }
    if (this.search.active()) {
      if (this.search.scope()) this.filters.setKind(null);
      else this.setQuery("", true);
      return;
    }
    // One level up in the browse tree: items, categories, the user's own things.
    const path = this.router.url.split(/[?#]/)[0].split("/").filter(Boolean);
    if (path.length > 0) {
      const up = path[0] === "browse" && path.length > 2 ? `/browse/${path[1]}` : "/";
      this.router.navigateByUrl(up).then(() => this.focusList());
      return;
    }
    const box = this.box().nativeElement;
    if (document.activeElement === box) {
      box.blur();
      this.focusList();
    }
  }

  protected onKeyDown(event: KeyboardEvent) {
    const key = event.key;
    const box = this.box().nativeElement;
    const inBox = event.target === box;
    const target = event.target as HTMLElement | null;
    // Another text field keeps its keys.
    const inOtherField = !inBox && !!target?.matches?.("input, textarea, select, [contenteditable]");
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
        // The top result, else the first line.
        const first =
          document.querySelector<HTMLElement>('[data-zone="list"] [data-top]') ??
          this.focus.first('[data-zone="list"]');
        if (this.search.active() && first) {
          event.preventDefault();
          first.click();
        }
        return;
      }
      if (direction === "down") {
        event.preventDefault();
        this.focus.move("down");
      }
      return;
    }
    if (direction) {
      event.preventDefault();
      this.focus.move(direction);
      return;
    }
    // Type anywhere to search: the key itself lands in the search line.
    if (key.length === 1 && key !== " " && !this.menu.state()) box.focus();
  }

  protected onKeyUp(event: KeyboardEvent) {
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
