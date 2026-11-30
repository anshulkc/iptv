import { ContinueProgress } from "../models";
import { progressLine, relativeDay, timeLeft } from "./progress-line";

const now = new Date(2026, 10, 29, 20, 0, 0);
const at = (date: Date) => Math.floor(date.getTime() / 1000);
const entry = (over: Partial<ContinueProgress>): ContinueProgress => ({
  action: "resume",
  last_name: "",
  last_watched: at(now) - 3600,
  watched_secs: 0,
  position_secs: null,
  duration_secs: null,
  ...over,
});

describe("timeLeft", () => {
  it("uses minutes below an hour and hours above", () => {
    expect(timeLeft(52 * 60)).toBe("52 min left");
    expect(timeLeft(80 * 60)).toBe("1 h 20 min left");
    expect(timeLeft(120 * 60)).toBe("2 h left");
    expect(timeLeft(5)).toBe("1 min left");
  });
});

describe("relativeDay", () => {
  it("names today and yesterday by calendar day, not by 24 hours", () => {
    expect(relativeDay(at(new Date(2026, 10, 29, 0, 5)), now)).toBe("today");
    expect(relativeDay(at(new Date(2026, 10, 28, 23, 55)), now)).toBe("yesterday");
  });

  it("uses the weekday within a week", () => {
    const friday = new Date(2026, 10, 27, 12, 0);
    expect(relativeDay(at(friday), now)).toBe(friday.toLocaleDateString(undefined, { weekday: "long" }));
  });
});

describe("progressLine", () => {
  it("shows time left and a bar when position and duration are known", () => {
    const line = progressLine(entry({ position_secs: 3100, duration_secs: 6200 }), now);
    expect(line).toEqual({ text: "52 min left", percent: 50 });
  });

  it("falls back to when it was watched when there is no position", () => {
    expect(progressLine(entry({}), now)).toEqual({ text: "Watched today", percent: null });
  });

  it("points at the next episode of a series", () => {
    const line = progressLine(entry({ action: "next", last_name: "S02 E04", position_secs: 10, duration_secs: 100 }), now);
    expect(line).toEqual({ text: "S02 E04 · next episode", percent: null });
  });

  it("keeps the episode name for a series to reopen", () => {
    expect(progressLine(entry({ action: "open_series", last_name: "S01 E07" }), now).text).toBe("S01 E07");
  });

  it("never shows an empty or overfull bar", () => {
    expect(progressLine(entry({ position_secs: 1, duration_secs: 100000 }), now).percent).toBe(1);
    expect(progressLine(entry({ position_secs: 200, duration_secs: 100 }), now).percent).toBe(100);
  });

  it("returns nothing for a missing entry", () => {
    expect(progressLine(undefined, now)).toEqual({ text: "", percent: null });
  });
});
