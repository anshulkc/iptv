import { Injectable, inject, signal } from "@angular/core";
import { FocusService } from "../focus/focus.service";
import { Item } from "../models";

/** The window is wide enough for the preview pane beside the list. */
const WIDE = "(min-width: 1000px)";
/** How long focus or the pointer rests on a line before its details are fetched. */
const SETTLE_MS = 180;
const HOVER_MS = 120;

export interface Previewed {
  item: Item;
  /** Focus key of the line it belongs to. */
  key: string;
  /** Listed because it was watched. */
  history: boolean;
}

/**
 * What the preview pane shows: the line that has focus or the pointer.
 * On windows too narrow for the pane, lines expand in place instead.
 */
@Injectable({ providedIn: "root" })
export class PaneService {
  private focus = inject(FocusService);
  private readonly media = window.matchMedia(WIDE);
  readonly enabled = signal(this.media.matches);
  /** Follows focus and the pointer at once: the name, artwork and facts. */
  readonly shown = signal<Previewed | null>(null);
  /** The same, once it has rested there: versions and feeds are fetched for this one. */
  readonly settled = signal<Previewed | null>(null);
  /**
   * The user went for this item (Enter, Right, or focus inside the pane).
   * Only then is a series' episode list asked from the provider.
   */
  readonly engaged = signal(false);
  private settleTimer?: ReturnType<typeof setTimeout>;
  private hoverTimer?: ReturnType<typeof setTimeout>;

  constructor() {
    this.media.addEventListener("change", (event) => this.enabled.set(event.matches));
  }

  show(item: Item, key: string, history = false) {
    clearTimeout(this.hoverTimer);
    if (!this.enabled() || this.shown()?.key === key) return;
    const entry = { item, key, history };
    this.shown.set(entry);
    this.engaged.set(false);
    clearTimeout(this.settleTimer);
    this.settleTimer = setTimeout(() => this.settled.set(entry), SETTLE_MS);
  }

  /** The pointer came to rest on a line. Passing over lines on the way elsewhere changes nothing. */
  hover(item: Item, key: string, history = false) {
    clearTimeout(this.hoverTimer);
    this.hoverTimer = setTimeout(() => this.show(item, key, history), HOVER_MS);
  }

  /** Enter on a film or series: its details are in the pane already, so focus goes there. */
  engage(item: Item, key: string, history = false) {
    const entry = this.shown()?.key === key ? this.shown()! : { item, key, history };
    clearTimeout(this.settleTimer);
    clearTimeout(this.hoverTimer);
    this.shown.set(entry);
    this.settled.set(entry);
    this.engaged.set(true);
    // Twice: the pane renders, then its actions do.
    requestAnimationFrame(() => requestAnimationFrame(() => this.focusPane()));
  }

  focusPane(): boolean {
    const pane = document.querySelector<HTMLElement>('[data-zone="pane"]');
    if (!pane) return false;
    // The main action, unless it is still waiting for an episode list.
    const play = this.focus.byKey("play", pane) as HTMLButtonElement | undefined;
    return this.focus.focus(play && !play.disabled ? play : this.focus.focusables(pane)[0]);
  }

  clear() {
    clearTimeout(this.settleTimer);
    clearTimeout(this.hoverTimer);
    this.shown.set(null);
    this.settled.set(null);
    this.engaged.set(false);
  }
}
