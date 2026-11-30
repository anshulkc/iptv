import { normalizeXtreamUrl } from "./xtream-url";

describe("normalizeXtreamUrl", () => {
  it("adds the API path to a bare server address", () => {
    expect(normalizeXtreamUrl("http://example.com:8080")).toEqual({
      url: "http://example.com:8080/player_api.php",
      assumedHttp: false,
      addedApiPath: true,
    });
  });

  it("assumes http when no protocol is given", () => {
    expect(normalizeXtreamUrl(" example.com ")).toEqual({
      url: "http://example.com/player_api.php",
      assumedHttp: true,
      addedApiPath: true,
    });
  });

  it("keeps a path the user gave", () => {
    const result = normalizeXtreamUrl("https://example.com/custom/player_api.php");
    expect(result.url).toBe("https://example.com/custom/player_api.php");
    expect(result.addedApiPath).toBeFalse();
  });

  it("throws for something that is not an address", () => {
    expect(() => normalizeXtreamUrl("example.com:99999")).toThrow();
  });
});
