import { Box, Candidate, pickTargets } from "./spatial";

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
