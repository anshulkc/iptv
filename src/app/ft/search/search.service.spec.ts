import { SEARCH_DEBOUNCE_DEFAULT_MS } from "../../home/search-pipeline";
import { debounceFor } from "./search.service";

describe("debounceFor", () => {
  it("waits at least a quarter of a second for one- and two-letter queries", () => {
    expect(debounceFor("t")).toBe(250);
    expect(debounceFor("th", 5)).toBe(250);
  });

  it("uses the normal adaptive delay for longer queries", () => {
    expect(debounceFor("the")).toBe(SEARCH_DEBOUNCE_DEFAULT_MS);
    expect(debounceFor("the", 5)).toBe(60);
  });

  it("applies an emptied box at once", () => {
    expect(debounceFor("")).toBe(0);
  });
});
