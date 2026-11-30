import { highlight, normalize, queryTokens } from "./highlight";

describe("queryTokens", () => {
  it("splits on anything that is not a letter or digit and strips accents", () => {
    expect(queryTokens("  Télé  sports-4k ")).toEqual(["tele", "sports", "4k"]);
    expect(queryTokens("   ")).toEqual([]);
  });
});

describe("highlight", () => {
  it("marks the start of words that begin with a token", () => {
    expect(highlight("Harbor Sports 1", ["har", "sp"])).toEqual([
      { text: "Har", mark: true },
      { text: "bor ", mark: false },
      { text: "Sp", mark: true },
      { text: "orts 1", mark: false },
    ]);
  });

  it("does not mark the middle of a word", () => {
    expect(highlight("Seaharbor", ["harbor"])).toEqual([{ text: "Seaharbor", mark: false }]);
  });

  it("uses the longest token that fits", () => {
    expect(highlight("Sports", ["s", "spo"])[0]).toEqual({ text: "Spo", mark: true });
  });

  it("keeps separators and returns the text untouched without tokens", () => {
    expect(highlight("FR - TF1 HEVC", ["tf1"]).map((p) => p.text).join("")).toBe("FR - TF1 HEVC");
    expect(highlight("FR - TF1 HEVC", [])).toEqual([{ text: "FR - TF1 HEVC", mark: false }]);
  });

  it("matches accented words by their plain form", () => {
    expect(normalize("Télé")).toBe("tele");
    expect(highlight("Tele Azahar", ["tele"])[0]).toEqual({ text: "Tele", mark: true });
  });
});
