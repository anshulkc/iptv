import { Box, Candidate, pickByRow, pickTargets } from "./spatial";

const box = (left: number, top: number, width = 100, height = 40): Box => ({
  left,
  top,
  right: left + width,
  bottom: top + height,
});
const at = (item: string, b: Box, sameZone = true): Candidate<string> => ({ item, box: b, sameZone });

describe("pickTargets", () => {
  // A 3x2 grid of tiles, 100x40 with 10px gaps.
  const grid = [
    at("a", box(0, 0)),
    at("b", box(110, 0)),
    at("c", box(220, 0)),
    at("d", box(0, 50)),
    at("e", box(110, 50)),
    at("f", box(220, 50)),
  ];
  const others = (name: string) => grid.filter((c) => c.item !== name);

  it("moves to the neighbour in each direction", () => {
    expect(pickTargets(box(110, 0), others("b"), "right").inZone).toBe("c");
    expect(pickTargets(box(110, 0), others("b"), "left").inZone).toBe("a");
    expect(pickTargets(box(110, 0), others("b"), "down").inZone).toBe("e");
    expect(pickTargets(box(110, 50), others("e"), "up").inZone).toBe("b");
  });

  it("returns nothing at an edge", () => {
    const right = pickTargets(box(220, 0), others("c"), "right");
    expect(right.inZone).toBeUndefined();
    expect(right.outOfZone).toBeUndefined();
    expect(pickTargets(box(0, 0), others("a"), "up").inZone).toBeUndefined();
  });

  it("prefers an aligned element over a nearer one that is off to the side", () => {
    const candidates = [at("aligned", box(0, 200)), at("offside", box(300, 60))];
    expect(pickTargets(box(0, 0), candidates, "down").inZone).toBe("aligned");
  });

  it("reports the best element of another zone separately", () => {
    const candidates = [at("same", box(110, 0)), at("other", box(400, 0), false)];
    expect(pickTargets(box(0, 0), candidates, "right")).toEqual({ inZone: "same", outOfZone: "other" });
    const onlyOther = pickTargets(box(110, 0), [at("other", box(400, 0), false)], "right");
    expect(onlyOther.inZone).toBeUndefined();
    expect(onlyOther.outOfZone).toBe("other");
  });
});

describe("pickByRow", () => {
  // Tabs at the left, then settings whose controls sit at the right, then a wide field.
  const page = [
    { item: "tab", box: box(0, 0, 80, 30) },
    { item: "switch1", box: box(600, 50, 40, 24) },
    { item: "switch2", box: box(600, 100, 40, 24) },
    { item: "save", box: box(0, 150, 60, 30) },
    { item: "cancel", box: box(80, 152, 60, 26) },
    { item: "wide", box: box(0, 200, 640, 80) },
  ];
  const from = (name: string) => page.find((c) => c.item === name)!.box;
  const others = (name: string) => page.filter((c) => c.item !== name);

  it("goes to the next row even when its control is at the other side", () => {
    expect(pickByRow(from("tab"), others("tab"), "down")).toBe("switch1");
    expect(pickByRow(from("switch1"), others("switch1"), "down")).toBe("switch2");
  });

  it("picks the element of the row that is closest sideways", () => {
    expect(pickByRow(from("switch2"), others("switch2"), "down")).toBe("cancel");
    expect(pickByRow(from("wide"), others("wide"), "up")).toBe("save");
  });

  it("goes back up row by row", () => {
    expect(pickByRow(from("switch1"), others("switch1"), "up")).toBe("tab");
  });

  it("returns nothing at the edge", () => {
    expect(pickByRow(from("wide"), others("wide"), "down")).toBeUndefined();
  });
});

