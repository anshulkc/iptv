import { nameInitials, tileImageUrl } from "./tile-image";

describe("tileImageUrl", () => {
  it("requests the small TMDB rendition whatever size the provider linked", () => {
    expect(tileImageUrl("https://image.tmdb.org/t/p/w600_and_h900_bestv2/abc123.jpg")).toBe(
      "https://image.tmdb.org/t/p/w92/abc123.jpg",
    );
    expect(tileImageUrl("http://image.tmdb.org/t/p/original/x/y.png")).toBe(
      "http://image.tmdb.org/t/p/w92/x/y.png",
    );
    expect(tileImageUrl("https://image.tmdb.org/t/p/w92/abc123.jpg")).toBe(
      "https://image.tmdb.org/t/p/w92/abc123.jpg",
    );
  });

  it("requests another size when asked", () => {
    expect(tileImageUrl("https://image.tmdb.org/t/p/original/abc.jpg", "w342")).toBe(
      "https://image.tmdb.org/t/p/w342/abc.jpg",
    );
  });

  it("leaves every other URL alone", () => {
    const urls = [
      "http://provider.example:8080/images/logo.png",
      "https://www.themoviedb.org/t/p/w500/abc.jpg",
      "https://image.tmdb.org/other/path.jpg",
      "https://image.tmdb.org/t/p/w500",
      "https://example.com/?u=https://image.tmdb.org/t/p/w500/abc.jpg",
    ];
    for (const url of urls) expect(tileImageUrl(url)).toBe(url);
  });

  it("treats blank values as no image", () => {
    expect(tileImageUrl(undefined)).toBeUndefined();
    expect(tileImageUrl(null)).toBeUndefined();
    expect(tileImageUrl("   ")).toBeUndefined();
  });
});

describe("nameInitials", () => {
  it("uses the first letter or digit of the first two words", () => {
    expect(nameInitials("FR - TF1 HEVC")).toBe("FT");
    expect(nameInitials("##### GENERAL #####")).toBe("G");
    expect(nameInitials("13ème rue")).toBe("1R");
    expect(nameInitials("élysée")).toBe("É");
  });

  it("returns nothing when there is nothing to show", () => {
    expect(nameInitials(undefined)).toBe("");
    expect(nameInitials("---")).toBe("");
  });
});
