import { EventInfo, Item } from "../models";
import { MediaType } from "../../models/mediaType";
import { describe as describeItem, eventState, eventStatus, nextEventChange, tidyCase, tidyCategory, titleOf } from "./describe";

// 2026-11-29 20:00 local time
const NOW = Math.floor(new Date(2026, 10, 29, 20, 0, 0).getTime() / 1000);
const at = (hours: number, minutes = 0, dayOffset = 0) =>
  Math.floor(new Date(2026, 10, 29 + dayOffset, hours, minutes, 0).getTime() / 1000);
const event = (over: Partial<EventInfo>): EventInfo => ({ slot: "NBA GAME 09", title: "GOLDEN STATE WARRIORS @ LA CLIPPERS", state: "unknown", ...over });

describe("tidyCase", () => {
  it("turns shouted names into title case, keeping abbreviations and @", () => {
    expect(tidyCase("GOLDEN STATE WARRIORS @ LA CLIPPERS")).toBe("Golden State Warriors @ LA Clippers");
    expect(tidyCase("ARSENAL VS PSG")).toBe("Arsenal vs PSG");
    expect(tidyCase("NBA GAME 09")).toBe("NBA Game 09");
    expect(tidyCase("LA CLIPPERS IN-ARENA")).toBe("LA Clippers In-arena");
    expect(tidyCase("UFC 310 : PANTOJA VS ASAKURA")).toBe("UFC 310 : Pantoja vs Asakura");
  });

  it("leaves names that are not all capitals alone", () => {
    expect(tidyCase("Northlight Sports 1")).toBe("Northlight Sports 1");
  });

  it("tidies categories", () => {
    expect(tidyCategory("US | SPORTS")).toBe("US · Sports");
    expect(tidyCategory(undefined)).toBe("");
  });
});

describe("event status", () => {
  it("recomputes the state from the times", () => {
    const e = event({ starts_at: at(20, 30), ends_at_estimate: at(23, 0), state: "upcoming" });
    expect(eventState(e, NOW)).toBe("upcoming");
    expect(eventState(e, at(20, 30))).toBe("live");
    expect(eventState(e, at(23, 0))).toBe("ended");
    expect(eventState(event({ state: "empty", title: "" }), NOW)).toBe("empty");
    expect(eventState(event({ state: "unknown" }), NOW)).toBe("unknown");
  });

  it("says when, in words that fit how soon it is", () => {
    expect(eventStatus(event({ starts_at: at(20, 25), state: "upcoming" }), NOW).text).toBe("Starts in 25 min");
    expect(eventStatus(event({ starts_at: at(23, 30), state: "upcoming" }), NOW).text).toMatch(/^Today /);
    expect(eventStatus(event({ starts_at: at(22, 0, 1), state: "upcoming" }), NOW).text).toMatch(/^Tomorrow /);
    expect(eventStatus(event({ starts_at: at(19, 0), ends_at_estimate: at(22, 0), state: "live" }), NOW).text).toMatch(/^Live now · started /);
    expect(eventStatus(event({ starts_at: at(10, 0), ends_at_estimate: at(13, 0), state: "ended" }), NOW).text).toBe("Ended");
    expect(eventStatus(event({ state: "unknown" }), NOW).text).toBe("");
  });

  it("never states an end time, and no date when the date was guessed", () => {
    const live = eventStatus(event({ starts_at: at(19, 0), ends_at_estimate: at(22, 0), state: "live" }), NOW).text;
    expect(live).not.toMatch(/end|until/i);
    const far = eventStatus(event({ starts_at: at(18, 0, 5), date_inferred: true, state: "upcoming" }), NOW).text;
    expect(far).not.toMatch(/Dec|Fri|Sat|Thu|Wed|Tue|Mon|Sun/);
  });

  it("knows the next moment the state changes", () => {
    const e = event({ starts_at: at(20, 30), ends_at_estimate: at(23, 0), state: "upcoming" });
    expect(nextEventChange(e, NOW)).toBe(at(20, 30));
    expect(nextEventChange(e, at(21, 0))).toBe(at(23, 0));
    expect(nextEventChange(e, at(23, 30))).toBeUndefined();
  });
});

describe("describe", () => {
  const live: Item = { id: 1, name: "US - NBA GAME 09 : ...", media_type: MediaType.livestream, prefix: "US", quality: ["FHD"] };

  it("describes an event by its title, status, slot and feeds", () => {
    const d = describeItem({ ...live, variant_count: 3, event: event({ starts_at: at(19, 0), ends_at_estimate: at(22, 0), state: "live" }) }, NOW);
    expect(d.marker).toBe("Event");
    expect(d.title).toBe("Golden State Warriors @ LA Clippers");
    expect(d.status?.state).toBe("live");
    expect(d.facts).toEqual(["NBA Game 09", "Main feed + 2 more"]);
    expect(d.note).toBe("3 feeds");
    expect(d.plate).toEqual({ family: "NBA", number: "09" });
    expect(d.status?.tone).toBe("live");
    expect(d.muted).toBeFalse();
  });

  it("mutes ended events and empty slots", () => {
    expect(describeItem({ ...live, event: event({ starts_at: at(10, 0), ends_at_estimate: at(13, 0), state: "ended" }) }, NOW).muted).toBeTrue();
    const empty = describeItem({ ...live, event: event({ title: "", state: "empty" }) }, NOW);
    expect(empty.muted).toBeTrue();
    expect(empty.title).toBe("NBA Game 09");
    expect(empty.status?.text).toBe("No event scheduled");
  });

  it("describes channels, films and series", () => {
    expect(describeItem({ ...live, title: "Golden State Warriors", always_on: true }, NOW, "US | NBA TEAMS")).toEqual(
      jasmine.objectContaining({ marker: "Live", facts: ["Always on", "US · NBA Teams"], chips: ["FHD"] }),
    );
    const film: Item = { id: 2, name: "x", title: "Midnight Harbor", media_type: MediaType.movie, year: 2020, quality: ["4K"], variant_count: 2 };
    expect(describeItem(film, NOW, "VOD | DRAMA")).toEqual(
      jasmine.objectContaining({ marker: "Film", facts: ["2020", "Drama"], note: "2 versions", chips: ["4K"] }),
    );
    expect(describeItem({ ...film, media_type: MediaType.serie }, NOW).marker).toBe("Series");
    expect(titleOf(film)).toBe("Midnight Harbor");
  });
});
