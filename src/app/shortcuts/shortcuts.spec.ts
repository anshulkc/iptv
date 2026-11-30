import { Shortcut, findShortcut, matchesCombo, parseCombo } from "./shortcuts";

function key(key: string, mods: Partial<Record<"ctrl" | "meta" | "shift" | "alt", boolean>> = {}) {
  return {
    key,
    ctrlKey: !!mods.ctrl,
    metaKey: !!mods.meta,
    shiftKey: !!mods.shift,
    altKey: !!mods.alt,
  };
}

describe("parseCombo", () => {
  it("reads modifiers and the key", () => {
    expect(parseCombo("ctrl + f")).toEqual({ key: "f", ctrl: true, meta: false, shift: false, alt: false });
    expect(parseCombo("cmd + a").meta).toBeTrue();
    expect(parseCombo("shift + f10")).toEqual({ key: "f10", ctrl: false, meta: false, shift: true, alt: false });
  });

  it("maps the short names used for arrows and space", () => {
    expect(parseCombo("left").key).toBe("arrowleft");
    expect(parseCombo("down").key).toBe("arrowdown");
    expect(parseCombo("ctrl + space").key).toBe(" ");
  });
});

describe("matchesCombo", () => {
  it("requires the exact modifiers", () => {
    const combo = parseCombo("ctrl + f");
    expect(matchesCombo(key("f", { ctrl: true }), combo)).toBeTrue();
    expect(matchesCombo(key("F", { ctrl: true }), combo)).toBeTrue();
    expect(matchesCombo(key("f"), combo)).toBeFalse();
    expect(matchesCombo(key("f", { ctrl: true, shift: true }), combo)).toBeFalse();
  });

  it("does not fire a plain key when a modifier is held", () => {
    const combo = parseCombo("m");
    expect(matchesCombo(key("m"), combo)).toBeTrue();
    expect(matchesCombo(key("m", { meta: true }), combo)).toBeFalse();
    expect(matchesCombo(key("M", { shift: true }), combo)).toBeFalse();
  });
});

describe("findShortcut", () => {
  const noop = () => {};
  const shortcuts: Shortcut[] = [
    { key: ["ctrl + f", "cmd + f"], label: "Search", description: "", allowInInput: true, command: noop },
    { key: "m", label: "Menu", description: "", command: noop },
    { key: "down", label: "Navigation", description: "", allowInInput: true, command: noop },
  ];

  it("finds a shortcut by any of its keys", () => {
    expect(findShortcut(shortcuts, key("f", { meta: true }), false)?.label).toBe("Search");
    expect(findShortcut(shortcuts, key("ArrowDown"), false)?.label).toBe("Navigation");
    expect(findShortcut(shortcuts, key("x"), false)).toBeUndefined();
  });

  it("skips shortcuts not allowed while typing", () => {
    expect(findShortcut(shortcuts, key("m"), true)).toBeUndefined();
    expect(findShortcut(shortcuts, key("m"), false)?.label).toBe("Menu");
    expect(findShortcut(shortcuts, key("f", { ctrl: true }), true)?.label).toBe("Search");
  });
});
