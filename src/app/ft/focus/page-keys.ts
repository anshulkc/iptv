import { FocusService } from "./focus.service";
import { Direction, pickByRow } from "./spatial";

const ARROWS: Record<string, Direction> = {
  ArrowUp: "up",
  ArrowDown: "down",
  ArrowLeft: "left",
  ArrowRight: "right",
};

/**
 * Keyboard handling for a full page outside the shell (Setup, Settings):
 * arrows move focus, Escape/Back/Backspace call `back`. Inside a text field
 * left, right and Backspace keep editing the text.
 */
export function handlePageKey(event: KeyboardEvent, focus: FocusService, back: () => void) {
  if (event.metaKey || event.ctrlKey || event.altKey) return;
  document.body.dataset["kbd"] = "1";
  const target = event.target as HTMLElement | null;
  const inField = !!target?.matches?.("input:not([type=range]), textarea");
  if (event.key === "Escape" || event.key === "BrowserBack" || (event.key === "Backspace" && !inField)) {
    event.preventDefault();
    back();
    return;
  }
  const direction = ARROWS[event.key];
  if (!direction) return;
  const sideways = direction === "left" || direction === "right";
  // The text cursor, a slider's value and the lines of a textarea come first.
  if (inField && sideways) return;
  if (target?.matches?.("input[type=range]") && sideways) return;
  if (target?.matches?.("textarea")) return;
  event.preventDefault();
  // These pages are rows under one another: Up and Down go row by row.
  const from = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>("[data-f]");
  if (!sideways && from) {
    const next = pickByRow(
      focus.rectOf(from),
      focus
        .focusables(document)
        .filter((element) => element !== from)
        .map((item) => ({ item, box: focus.rectOf(item) })),
      direction,
    );
    if (next) focus.focus(next);
    return;
  }
  focus.move(direction);
}
