import { Injectable, signal } from "@angular/core";
import { Candidate, Direction, pickTargets } from "./spatial";

/**
 * Arrow-key and remote focus movement for the new shell.
 *
 * Markup contract (plain attributes, so any element can take part):
 * - `data-f` on every focusable control, with a stable `data-k` key
 * - `data-zone="name"` on a region; movement stays inside a zone while it
 *   can, and each zone remembers the key that was focused in it last
 *
 * Zone rules when crossing sideways: entering "side" lands on the current
 * category, entering "content" lands on the item focused there last.
 */
const NATIVELY_FOCUSABLE = "button, a[href], input, select, textarea, [tabindex]";

@Injectable({ providedIn: "root" })
export class FocusService {
  private memory = new Map<string, string>();
  /**
   * When set (a sheet or dialog is open) movement is confined to this
   * element, plus the now-playing bar.
   */
  readonly scope = signal<HTMLElement | null>(null);

  /** Call on every focusin: remembers the key per zone. */
  noteFocus(target: EventTarget | null) {
    const element = (target as HTMLElement | null)?.closest?.<HTMLElement>("[data-f]");
    const key = element?.dataset?.["k"];
    const zone = element?.closest?.<HTMLElement>("[data-zone]")?.dataset["zone"];
    if (key && zone) this.memory.set(zone, key);
  }

  /**
   * Where an element is on screen. A wrapper that has no box of its own (a
   * component host with display: contents) is measured by its control.
   */
  /** Where an element is on screen; for a wrapper with no box of its own, where its control is. */
  rectOf(element: HTMLElement): DOMRect {
    const rect = element.getBoundingClientRect();
    if (rect.width > 1 && rect.height > 1) return rect;
    return element.querySelector<HTMLElement>(NATIVELY_FOCUSABLE)?.getBoundingClientRect() ?? rect;
  }

  isVisible(element: HTMLElement): boolean {
    if (element.hidden || element.closest("[hidden],[inert]")) return false;
    const rect = this.rectOf(element);
    return rect.width > 1 && rect.height > 1;
  }

  focusables(root: ParentNode = document): HTMLElement[] {
    return Array.from(root.querySelectorAll<HTMLElement>("[data-f]:not(:disabled)")).filter((el) =>
      this.isVisible(el),
    );
  }

  /** First focusable control inside the element matching `selector`. */
  first(selector: string): HTMLElement | undefined {
    const root = document.querySelector(selector);
    return root ? this.focusables(root)[0] : undefined;
  }

  byKey(key: string | null | undefined, root: ParentNode = document): HTMLElement | undefined {
    if (!key) return undefined;
    const element = root.querySelector<HTMLElement>(`[data-k="${CSS.escape(key)}"]`);
    return element && this.isVisible(element) ? element : undefined;
  }

  focus(element: HTMLElement | null | undefined): boolean {
    if (!element) return false;
    // A wrapper marked data-f (a switch component, say) passes focus to its control.
    const target = element.matches(NATIVELY_FOCUSABLE)
      ? element
      : (element.querySelector<HTMLElement>(NATIVELY_FOCUSABLE) ?? element);
    target.focus({ preventScroll: true });
    element.scrollIntoView({ block: "nearest", inline: "nearest" });
    return true;
  }

  /**
   * Runs `change` (something that re-renders) and puts focus back on the
   * control with the same key afterwards, if focus was lost.
   */
  keepFocus(change: () => void) {
    const key = (document.activeElement as HTMLElement | null)?.dataset?.["k"];
    change();
    if (!key) return;
    requestAnimationFrame(() => {
      const active = document.activeElement as HTMLElement | null;
      if (active?.dataset?.["k"] === key && active.isConnected) return;
      this.byKey(key)?.focus({ preventScroll: true });
    });
  }

  move(direction: Direction) {
    const scope = this.scope();
    const elements = this.focusables(scope ?? document);
    if (scope) {
      const bar = document.querySelector('[data-zone="np"]');
      if (bar) elements.push(...this.focusables(bar));
    }
    const current =
      (document.activeElement as HTMLElement | null)?.closest<HTMLElement>("[data-f]") ?? null;
    if (!current || !elements.includes(current)) {
      // Nothing sensible is focused: start in the main area.
      const start =
        elements.find((el) => el.closest('[data-zone="list"],[data-zone="content"],[data-zone="sheet"]')) ??
        elements[0];
      this.focus(start);
      return;
    }
    // Down from an expanded line goes to the first control of what it expanded.
    if (direction === "down" && current.getAttribute("aria-expanded") === "true") {
      const panel = current.parentElement?.querySelector<HTMLElement>("[data-expansion]");
      const first = panel ? this.focusables(panel)[0] : undefined;
      if (first) {
        this.focus(first);
        return;
      }
    }
    const zone = current.closest<HTMLElement>("[data-zone]");
    const candidates: Candidate<HTMLElement>[] = elements
      .filter((el) => el !== current)
      .map((el) => ({
        item: el,
        box: this.rectOf(el),
        sameZone: el.closest("[data-zone]") === zone,
      }));
    const { inZone, outOfZone } = pickTargets(this.rectOf(current), candidates, direction);
    let target = inZone;
    if (!target && outOfZone) {
      target = outOfZone;
      const targetZone = outOfZone.closest<HTMLElement>("[data-zone]");
      const name = targetZone?.dataset["zone"];
      const sideways = direction === "left" || direction === "right";
      if (sideways && targetZone && name === "side") {
        target = targetZone.querySelector<HTMLElement>('[aria-current="true"]') ?? outOfZone;
      }
      // The preview pane is entered at its main action, and left for the line it shows.
      if (sideways && targetZone && name === "pane") {
        const play = this.byKey("play", targetZone) as HTMLButtonElement | undefined;
        target = (play && !play.disabled ? play : undefined) ?? this.focusables(targetZone)[0] ?? outOfZone;
      }
      if (direction === "left" && zone?.dataset["zone"] === "pane") {
        target = this.byKey(this.memory.get("list")) ?? outOfZone;
      }
      // Rows of chips are entered at the chosen chip of the nearest row, else at its first chip.
      if (!sideways && targetZone && name === "filters") {
        const rows = Array.from(targetZone.children) as HTMLElement[];
        const row = direction === "down" ? rows[0] : rows[rows.length - 1];
        const inRow = row ? this.focusables(row) : [];
        target = inRow.find((el) => el.getAttribute("aria-pressed") === "true") ?? inRow[0] ?? outOfZone;
      }
      if (sideways && targetZone && name === "content") {
        target =
          this.byKey(this.memory.get("content"), targetZone) ??
          this.focusables(targetZone)[0] ??
          outOfZone;
      }
    }
    this.focus(target);
  }
}
