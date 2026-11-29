/** One keyboard shortcut; `key` uses the form "ctrl + f", "left", "m". */
export interface Shortcut {
  key: string | string[];
  label: string;
  description: string;
  preventDefault?: boolean;
  /** Also fire while a text field has focus. Off by default. */
  allowInInput?: boolean;
  command: (event: KeyboardEvent) => void;
}

export interface KeyCombo {
  key: string;
  ctrl: boolean;
  meta: boolean;
  shift: boolean;
  alt: boolean;
}

const KEY_ALIASES: Record<string, string> = {
  left: "arrowleft",
  right: "arrowright",
  up: "arrowup",
  down: "arrowdown",
  space: " ",
  esc: "escape",
};

/** Parses "ctrl + shift + f" into its key and modifiers. */
export function parseCombo(combo: string): KeyCombo {
  const result: KeyCombo = { key: "", ctrl: false, meta: false, shift: false, alt: false };
  for (const raw of combo.split("+")) {
    const part = raw.trim().toLowerCase();
    switch (part) {
      case "ctrl":
      case "control":
        result.ctrl = true;
        break;
      case "cmd":
      case "meta":
      case "command":
        result.meta = true;
        break;
      case "shift":
        result.shift = true;
        break;
      case "alt":
      case "option":
        result.alt = true;
        break;
      default:
        result.key = KEY_ALIASES[part] ?? part;
    }
  }
  return result;
}

type KeyLike = Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey">;

/** True when the event is exactly this combination, modifiers included. */
export function matchesCombo(event: KeyLike, combo: KeyCombo): boolean {
  return (
    (event.key ?? "").toLowerCase() === combo.key &&
    event.ctrlKey === combo.ctrl &&
    event.metaKey === combo.meta &&
    event.shiftKey === combo.shift &&
    event.altKey === combo.alt
  );
}

export function isTextEntry(target: EventTarget | null): boolean {
  const element = target as HTMLElement | null;
  if (!element || !element.tagName) return false;
  const tag = element.tagName.toLowerCase();
  return tag === "input" || tag === "textarea" || tag === "select" || element.isContentEditable;
}

/** The first shortcut that applies to this key event, if any. */
export function findShortcut(
  shortcuts: Shortcut[],
  event: KeyLike,
  inTextEntry: boolean,
): Shortcut | undefined {
  return shortcuts.find((shortcut) => {
    if (inTextEntry && !shortcut.allowInInput) return false;
    const keys = Array.isArray(shortcut.key) ? shortcut.key : [shortcut.key];
    return keys.some((key) => matchesCombo(event, parseCombo(key)));
  });
}
