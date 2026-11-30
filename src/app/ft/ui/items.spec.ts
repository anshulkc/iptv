import { MediaType } from "../../models/mediaType";
import { displayName } from "../models";
import { channelFacts, titleFacts } from "./items";

describe("item text", () => {
  it("prefers the clean title and falls back to the stored name", () => {
    expect(displayName({ name: "EN - John Wick (2014) 4K", title: "John Wick" })).toBe("John Wick");
    expect(displayName({ name: "Plain name" })).toBe("Plain name");
    expect(displayName({ name: "Plain name", title: "  " })).toBe("Plain name");
  });

  it("describes a title by year and versions, or by quality when it stands alone", () => {
    expect(titleFacts({ media_type: MediaType.movie, year: 2014, variant_count: 3, quality: ["4K"] })).toBe("2014 · 3 versions");
    expect(titleFacts({ media_type: MediaType.movie, year: 2014, variant_count: 1, quality: ["4K", "HDR"] })).toBe("2014 · 4K HDR");
    expect(titleFacts({ media_type: MediaType.movie })).toBe("");
  });

  it("describes a channel by prefix and quality or versions", () => {
    expect(channelFacts({ media_type: MediaType.livestream, prefix: "US", quality: ["FHD"], variant_count: 1 })).toBe("US · FHD");
    expect(channelFacts({ media_type: MediaType.livestream, prefix: "US", quality: ["FHD"], variant_count: 2 })).toBe("US · 2 versions");
    expect(channelFacts({ media_type: MediaType.livestream })).toBe("");
  });
});
