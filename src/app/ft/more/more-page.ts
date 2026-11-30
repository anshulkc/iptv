import { ElementRef, Injectable, afterNextRender, inject } from "@angular/core";
import { Router } from "@angular/router";
import { DetailsService } from "../details/details.service";
import { FocusService } from "../focus/focus.service";
import { pickByRow } from "../focus/spatial";

/**
 * Whether an address is a page that goes back to where the user came from
 * (re-streaming, a custom list). Such a page is never itself a place to go
 * back to; the other pages here return to a fixed place.
 */
export function returnsToOrigin(url: string): boolean {
  return /^\/(restream|custom)(\/|$)/.test(url.split(/[?#]/)[0]);
}

/** Where the user was before entering a page that returns there. */
@Injectable({ providedIn: "root" })
export class MoreNavService {
  /** The last address the user came from that is not such a page itself. */
  origin = "/";
}

export interface MorePage {
  /** Leaves the page for where the user came from (or `to`). */
  back(to?: string): void;
  /** Puts focus on the control with this key, or on the first control of the page. */
  focus(key?: string): void;
  /**
   * Bind to the host's keydown. Escape, Back and Backspace call `back`
   * (default: leave the page) before the shell sees them; Up and Down go row
   * by row, also out of a text field, which the shell would not do.
   */
  onKey(event: KeyboardEvent, back?: () => void): void;
}

/**
 * What every page here shares: it takes focus when it opens, remembers where
 * the user came from, and steps back there. Call in a field initializer.
 */
export function useMorePage(): MorePage {
  const router = inject(Router);
  const focus = inject(FocusService);
  const nav = inject(MoreNavService);
  const details = inject(DetailsService);
  const host = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  // Inside a shell that was just created, the page is built after the navigation has ended.
  const navigation = router.currentNavigation() ?? router.lastSuccessfulNavigation();
  const previous = navigation?.previousNavigation?.finalUrl?.toString();
  if (previous && !returnsToOrigin(previous)) nav.origin = previous;

  const page: MorePage = {
    back(to?: string) {
      router.navigateByUrl(to ?? nav.origin).then(() =>
        requestAnimationFrame(() => {
          const active = document.activeElement as HTMLElement | null;
          if (!active || active === document.body || !active.isConnected) focus.focus(focus.first('[data-zone="list"]') ?? focus.focusables()[0]);
        }),
      );
    },
    focus(key?: string) {
      // The control may be rendered a frame or two after the state that shows it was set.
      let tries = 0;
      const attempt = () => {
        const wanted = key ? focus.byKey(key, host) : undefined;
        if (wanted || !key || ++tries > 12) focus.focus(wanted ?? focus.focusables(host)[0]);
        else requestAnimationFrame(attempt);
      };
      requestAnimationFrame(attempt);
    },
    onKey(event: KeyboardEvent, back?: () => void) {
      // An expanded line closes first; that step is the shell's.
      if (details.open()) return;
      handleMoreKey(event, focus, back ?? (() => page.back()), host);
    },
  };
  // The page takes focus when it opens, unless it has put focus somewhere itself by then.
  afterNextRender(() =>
    requestAnimationFrame(() => {
      if (!host.contains(document.activeElement)) focus.focus(focus.focusables(host)[0]);
    }),
  );
  return page;
}

/**
 * The key rules of MorePage.onKey, on their own. These pages are rows under
 * one another, so Up and Down go row by row inside `host` (the first control
 * of the row when several line up); at the page's edge the shell takes over.
 */
export function handleMoreKey(event: KeyboardEvent, focus: FocusService, back: () => void, host?: HTMLElement) {
  if (event.metaKey || event.ctrlKey || event.altKey) return;
  const target = event.target as HTMLElement | null;
  const inField = !!target?.matches?.("input, textarea, select");
  const key = event.key;
  if (key === "Escape" || key === "BrowserBack" || (key === "Backspace" && !inField)) {
    event.preventDefault();
    event.stopPropagation();
    back();
    return;
  }
  if (key !== "ArrowUp" && key !== "ArrowDown") return;
  // A textarea's lines, a select's options and a slider keep their arrows.
  if (target?.matches?.("textarea, select, input[type=range]")) return;
  const direction = key === "ArrowUp" ? "up" : "down";
  const from = target?.closest<HTMLElement>("[data-f]");
  const next =
    host && from
      ? pickByRow(
          focus.rectOf(from),
          focus
            .focusables(host)
            .filter((element) => element !== from)
            .map((item) => ({ item, box: focus.rectOf(item) })),
          direction,
        )
      : undefined;
  // Out of a text field the shell would not move at all.
  if (!next && !inField) return;
  event.preventDefault();
  event.stopPropagation();
  document.body.dataset["kbd"] = "1";
  if (next) focus.focus(next);
  else focus.move(direction);
}
