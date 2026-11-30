import { returnsToOrigin } from "./more-page";

describe("returnsToOrigin", () => {
  it("knows the pages that go back to where the user came from", () => {
    for (const url of ["/restream/12", "/custom/2", "/custom/2?edit=5"]) {
      expect(returnsToOrigin(url)).withContext(url).toBe(true);
    }
  });

  it("treats every other address as a place to go back to", () => {
    for (const url of ["/", "/history", "/hidden-categories", "/browse/live/all", "/settings", "/events?f=NBA", "/customs", "/browse/live/1000/select"]) {
      expect(returnsToOrigin(url)).withContext(url).toBe(false);
    }
  });
});
