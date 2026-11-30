import { MediaType } from "../../models/mediaType";
import { categoryNameError, channelDraftOf, channelErrors, customChannelOf, emptyChannelDraft, groupOf, identityChanged } from "./custom";

describe("custom channel form", () => {
  it("requires a name and an address", () => {
    expect(channelErrors(emptyChannelDraft())).toEqual({ name: "Give the channel a name.", url: "Enter the address of the stream." });
    expect(channelErrors({ ...emptyChannelDraft(), name: "  ", url: "http://x" })).toEqual({ name: "Give the channel a name." });
    expect(channelErrors({ ...emptyChannelDraft(), name: "Cam", url: "http://x" })).toEqual({});
  });

  it("builds a new channel for a source, trimmed, without headers when none is set", () => {
    const draft = { ...emptyChannelDraft(), name: " Garden ", url: " http://cam/1.m3u8 ", image: " " };
    expect(customChannelOf(draft, { source_id: 2 })).toEqual({
      data: { name: "Garden", url: "http://cam/1.m3u8", image: undefined, media_type: MediaType.livestream, source_id: 2, group_id: undefined, favorite: false },
    });
  });

  it("sends headers when one is set, with the ids of the stored ones", () => {
    const draft = { ...emptyChannelDraft(), name: "Cam", url: "http://x", userAgent: " VLC ", ignoreSsl: true, groupId: 7, mediaType: MediaType.movie as const };
    const result = customChannelOf(draft, { id: 5, source_id: 2, favorite: true, name: "Old", url: "http://old" }, { id: 9, channel_id: 5 });
    expect(result.data).toEqual({ id: 5, name: "Cam", url: "http://x", image: undefined, media_type: MediaType.movie, source_id: 2, group_id: 7, favorite: true });
    expect(result.headers).toEqual({ id: 9, channel_id: 5, referrer: undefined, user_agent: "VLC", http_origin: undefined, ignore_ssl: true });
  });

  it("starts an edit from the stored channel and its headers", () => {
    expect(channelDraftOf({ name: "Cam", url: "http://x", media_type: MediaType.movie, group_id: 3 }, { referrer: "r", ignore_ssl: true })).toEqual({
      name: "Cam",
      url: "http://x",
      image: "",
      mediaType: MediaType.movie,
      groupId: 3,
      userAgent: "",
      origin: "",
      referrer: "r",
      ignoreSsl: true,
    });
  });

  it("asks for a duplicate check only when the name or address changed", () => {
    const original = { name: "Cam", url: "http://x" };
    expect(identityChanged({ ...emptyChannelDraft(), name: "Cam ", url: "http://x" }, original)).toBe(false);
    expect(identityChanged({ ...emptyChannelDraft(), name: "Cam 2", url: "http://x" }, original)).toBe(true);
    expect(identityChanged(emptyChannelDraft(), null)).toBe(true);
  });
});

describe("custom category form", () => {
  it("requires a name that the list does not have yet", () => {
    expect(categoryNameError(" ", false)).toBe("Give the category a name.");
    expect(categoryNameError("Radio", true)).toBe("This list already has a category with this name.");
    expect(categoryNameError("Radio", false)).toBeUndefined();
  });

  it("builds the category for the backend", () => {
    expect(groupOf({ name: " Radio ", image: "" }, { source_id: 2 })).toEqual({ name: "Radio", image: undefined, source_id: 2 });
    expect(groupOf({ name: "Radio", image: " http://i/r.png " }, { id: 5001, source_id: 2 })).toEqual({ id: 5001, name: "Radio", image: "http://i/r.png", source_id: 2 });
  });
});
