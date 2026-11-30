import { MediaType } from "../../models/mediaType";
import {
  EMPTY_CHANNEL,
  channelPayload,
  exportFileName,
  groupPayload,
  needsExistsCheck,
  needsGroupCheck,
  requiredError,
} from "./validation";

describe("custom list validation", () => {
  it("treats spaces as empty", () => {
    expect(requiredError("   ")).not.toBeNull();
    expect(requiredError(" Garden ")).toBeNull();
  });

  it("trims a channel and leaves out empty headers", () => {
    const payload = channelPayload({ ...EMPTY_CHANNEL, name: " Garden ", url: " http://x/a " }, 2);
    expect(payload.data).toEqual({
      id: undefined,
      name: "Garden",
      url: "http://x/a",
      image: undefined,
      media_type: MediaType.livestream,
      source_id: 2,
      group_id: undefined,
      favorite: false,
    });
    expect(payload.headers).toBeUndefined();
  });

  it("keeps headers when any is set, including ignoring SSL alone", () => {
    const withAgent = channelPayload({ ...EMPTY_CHANNEL, name: "a", url: "b", userAgent: " VLC " }, 2, 7);
    expect(withAgent.data.id).toBe(7);
    expect(withAgent.headers?.user_agent).toBe("VLC");
    const sslOnly = channelPayload({ ...EMPTY_CHANNEL, name: "a", url: "b", ignoreSsl: true }, 2);
    expect(sslOnly.headers?.ignore_ssl).toBe(true);
  });

  it("sends the chosen category and media type", () => {
    const payload = channelPayload({ ...EMPTY_CHANNEL, name: "a", url: "b", groupId: 5000, mediaType: MediaType.movie }, 2);
    expect(payload.data.group_id).toBe(5000);
    expect(payload.data.media_type).toBe(MediaType.movie);
  });

  it("asks whether a channel exists only when both fields are filled and one changed", () => {
    expect(needsExistsCheck("a", "", undefined)).toBe(false);
    expect(needsExistsCheck("a", "b", undefined)).toBe(true);
    expect(needsExistsCheck("a ", " b", { name: "a", url: "b" })).toBe(false);
    expect(needsExistsCheck("a2", "b", { name: "a", url: "b" })).toBe(true);
  });

  it("asks about a category name only when it is new", () => {
    expect(needsGroupCheck("", undefined)).toBe(false);
    expect(needsGroupCheck("Radio", "Radio")).toBe(false);
    expect(needsGroupCheck(" Radio2 ", "Radio")).toBe(true);
  });

  it("builds a category", () => {
    expect(groupPayload(" Radio ", " ", 2)).toEqual({ id: undefined, name: "Radio", image: undefined, source_id: 2 });
    expect(groupPayload("Radio", "http://i/p.png", 2, 9).id).toBe(9);
  });

  it("makes safe export file names", () => {
    expect(exportFileName("a/b:c", ".otv")).toBe("a_b_c.otv");
    expect(exportFileName("  ", ".otvg")).toBe("untitled.otvg");
    expect(exportFileName("..hidden..", ".otv")).toBe("hidden.otv");
  });
});
