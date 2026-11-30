import { canRemind, reminderOf } from "./reminders";

describe("programme reminders", () => {
  const programme = { epg_id: "e7", title: "Evening News", start_timestamp: 2_000, description: "x", has_archive: false };

  it("are offered for programmes that have not started", () => {
    expect(canRemind(programme, 1_999, true)).toBe(true);
    expect(canRemind(programme, 2_000, true)).toBe(false);
    expect(canRemind(programme, 2_500, true)).toBe(false);
  });

  it("need the tray icon, and assume it while the setting is unknown", () => {
    expect(canRemind(programme, 0, false)).toBe(false);
    expect(canRemind(programme, 0, undefined)).toBe(true);
  });

  it("send the backend exactly the four fields it stores", () => {
    expect(reminderOf(programme, "Northlight News")).toEqual({
      epg_id: "e7",
      title: "Evening News",
      start_timestamp: 2_000,
      channel_name: "Northlight News",
    });
  });
});
