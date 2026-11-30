import { isMorePath } from "./more-page";

describe("isMorePath", () => {
  it("knows the pages of this folder", () => {
    for (const url of ["/history", "/hidden-categories", "/restream/12", "/custom/2?edit=5", "/browse/live/all/select", "/browse/movie/1004/select?p=US"]) {
      expect(isMorePath(url)).withContext(url).toBe(true);
    }
  });

  it("leaves the rest of the app alone", () => {
    for (const url of ["/", "/hidden", "/browse/live", "/browse/live/all", "/settings", "/events?f=NBA", "/historyx"]) {
      expect(isMorePath(url)).withContext(url).toBe(false);
    }
  });
});
