import { ElementRef, Injectable, afterNextRender, inject } from "@angular/core";
import { Router } from "@angular/router";
import { DetailsService } from "../details/details.service";
import { FocusService } from "../focus/focus.service";

/** Paths of the pages in this folder: History, Hidden categories, a selection, re-streaming, a custom list. */
export function isMorePath(url: string): boolean {
  const path = url.split(/[?#]/)[0];
  return /^\/(history|hidden-categories|restream|custom)(\/|$)/.test(path) || /^\/browse\/[^/]+\/[^/]+\/select$/.test(path);
}

/** Where the user was before entering one of these pages, to go back to. */
@Injectable({ providedIn: "root" })
export class MoreNavService {
  /** The last address that is not one of these pages. */
  origin = "/";
}

export interface MorePage {
  /** Leaves the page for where the user came from (or `to`). */
  back(to?: string): void;
  /** Puts focus on the control with this key, or on the first control of the page. */
  focus(key?: string): void;
  /**
   * Bind to the host's keydown. Escape, Back and Backspace call `back`
   * (default: leave the page) before the shell sees them, and Up and Down
   * leave a text field, which the shell would not do.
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
  const previous = router.currentNavigation()?.previousNavigation?.finalUrl?.toString();
  if (previous && !isMorePath(previous)) nav.origin = previous;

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
      handleMoreKey(event, focus, back ?? (() => page.back()));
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

/** The key rules of MorePage.onKey, on their own. */
export function handleMoreKey(event: KeyboardEvent, focus: FocusService, back: () => void) {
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
  if (inField && (key === "ArrowUp" || key === "ArrowDown") && !target?.matches("textarea, select")) {
    event.preventDefault();
    event.stopPropagation();
    document.body.dataset["kbd"] = "1";
    focus.move(key === "ArrowUp" ? "up" : "down");
  }
}
