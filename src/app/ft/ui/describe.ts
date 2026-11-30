import { EventInfo, Item, displayName, kindOf } from "../models";

/**
 * What a line says about an item, as plain data: its kind, a tidy title,
 * a status for events, facts and quality chips. Pure functions, so the same
 * wording is used by lines, cards and the preview pane, and can be tested.
 */

/** The kind marker shown on every line. */
export type Marker = "Live" | "Event" | "Film" | "Series";

export type EventState = EventInfo["state"];

export interface Status {
  state: EventState;
  /** "Live now · started 8:30 PM", "Starts in 25 min", "Today 8:30 PM", "Ended", "No event". Empty when nothing is known. */
  text: string;
}

export interface Description {
  marker: Marker;
  title: string;
  /** Events only. */
  status?: Status;
  /** Short facts for the second row, most telling first. */
  facts: string[];
  /** Quality tags, drawn as small chips: "FHD", "4K". */
  chips: string[];
  /** Ended events and empty slots step back. */
  muted: boolean;
}

/** Kept in capitals when a name arrives all in capitals. */
const ABBREVIATIONS = new Set(
  "VOD LA NY NJ DC SF KC OKC FC CF SC AC AFC CD RB UFC NBA WNBA NFL NHL MLB MLS NCAA WWE AEW PFL F1 F2 F3 PPV USA UK US EU UAE TV HD FHD UHD SD HDR ESPN DAZN TNT TBS BT ITV BBC NBC CBS ABC CNN HBO PSG II III IV VI VII VIII IX".split(
    " ",
  ),
);
/** Lower case inside a title. */
const SMALL = new Set("vs v at of the and in on de la le du da di el y a an for to".split(" "));

function tidyWord(word: string, first: boolean): string {
  if (!/[A-Za-z]/.test(word)) return word;
  const bare = word.replace(/[^A-Za-z0-9]/g, "");
  if (/\d/.test(bare) || ABBREVIATIONS.has(bare.toUpperCase())) return word.toUpperCase();
  const lower = word.toLowerCase();
  if (!first && SMALL.has(bare.toLowerCase())) {
    // "LA" is Los Angeles before a name, an article elsewhere; the list above wins for it.
    return lower;
  }
  // Capitalise the first letter; what follows a hyphen stays lower ("In-arena").
  return lower.replace(/[a-zà-ÿ]/, (letter) => letter.toUpperCase());
}

/**
 * Providers shout: "GOLDEN STATE WARRIORS @ LA CLIPPERS". This gives
 * "Golden State Warriors @ LA Clippers". A name that already has lower-case
 * letters is left as it is. The stored name is never changed.
 */
export function tidyCase(text: string): string {
  const trimmed = text.trim();
  if (!trimmed || /[a-zà-ÿ]/.test(trimmed)) return trimmed;
  return trimmed
    .split(/\s+/)
    .map((word, index) => tidyWord(word, index === 0))
    .join(" ");
}

/** "US | SPORTS" as providers write categories, for running text: "US · Sports". */
export function tidyCategory(name: string | undefined, dropKind = false): string {
  if (!name) return "";
  const parts = name
    .split("|")
    // A short first part is a country code ("FR | SPORTS") and stays in capitals.
    .map((part, index) => (index === 0 && /^\s*[A-Z]{2,3}\s*$/.test(part) ? part.trim() : tidyCase(part)))
    .filter(Boolean);
  // "VOD | Drama" on a line already marked Film: the first part says nothing.
  if (dropKind && parts.length > 1 && /^(vod|movies?|films?|series|tv shows?|shows)$/i.test(parts[0])) parts.shift();
  return parts.join(" · ");
}

/** The state of an event at a given moment (the server's answer goes stale while a list is open). */
export function eventState(event: EventInfo, now: number): EventState {
  if (event.state === "empty") return "empty";
  if (event.starts_at == null) return event.state === "upcoming" ? "unknown" : event.state;
  if (now < event.starts_at) return "upcoming";
  if (event.ends_at_estimate != null) return now >= event.ends_at_estimate ? "ended" : "live";
  return event.state === "ended" ? "ended" : "live";
}

function clock(seconds: number): string {
  return new Date(seconds * 1000).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
}

function daysFromToday(seconds: number, now: number): number {
  const day = (s: number) => {
    const date = new Date(s * 1000);
    date.setHours(0, 0, 0, 0);
    return date.getTime();
  };
  return Math.round((day(seconds) - day(now)) / 86_400_000);
}

/** In the user's local time. The estimated end is never stated. */
export function eventStatus(event: EventInfo, now: number): Status {
  const state = eventState(event, now);
  const start = event.starts_at;
  switch (state) {
    case "live":
      return { state, text: start != null ? `Live now · started ${clock(start)}` : "Live now" };
    case "upcoming": {
      const minutes = Math.ceil((start! - now) / 60);
      if (minutes <= 60) return { state, text: `Starts in ${Math.max(1, minutes)} min` };
      const days = daysFromToday(start!, now);
      if (days === 0) return { state, text: `Today ${clock(start!)}` };
      if (days === 1) return { state, text: `Tomorrow ${clock(start!)}` };
      // A date guessed from a bare time is not shown as a fact.
      if (event.date_inferred) return { state, text: clock(start!) };
      const date = new Date(start! * 1000).toLocaleDateString([], { weekday: "short", day: "numeric", month: "short" });
      return { state, text: `${date} · ${clock(start!)}` };
    }
    case "ended":
      return { state, text: "Ended" };
    case "empty":
      return { state, text: "No event" };
    default:
      return { state, text: "" };
  }
}

/** The next moment (unix seconds) at which an event's state changes, if any. */
export function nextEventChange(event: EventInfo | undefined, now: number): number | undefined {
  if (!event) return undefined;
  return [event.starts_at, event.ends_at_estimate].filter((t): t is number => t != null && t > now).sort((a, b) => a - b)[0];
}

/** "Main broadcast", or the feed's note tidied: "LA Clippers In-arena". */
export function feedName(event: EventInfo): string {
  return event.note ? tidyCase(event.note) : "Main broadcast";
}

/** The title to show: an event's title (its slot when the slot is empty), else the parsed name. */
export function titleOf(item: Item): string {
  const event = item.event;
  if (event) return tidyCase(event.title || event.slot || displayName(item));
  return displayName(item);
}

function versions(item: Item, word: string): string {
  const count = item.variant_count ?? 1;
  return count > 1 ? `${count} ${word}s` : "";
}

/**
 * @param now unix seconds
 * @param category the name of the item's category, when known
 */
export function describe(item: Item, now: number, category = ""): Description {
  const kind = kindOf(item);
  const chips = [...(item.quality ?? [])];
  const place = tidyCategory(category, kind !== "live");
  if (kind === "live" && item.event) {
    const event = item.event;
    const status = eventStatus(event, now);
    const feeds = versions(item, "feed") || (event.note ? feedName(event) : "");
    return {
      marker: "Event",
      title: titleOf(item),
      status,
      facts: [event.title ? tidyCase(event.slot) : "", feeds, item.prefix ?? ""].filter(Boolean),
      chips,
      muted: status.state === "ended" || status.state === "empty",
    };
  }
  if (kind === "live") {
    return {
      marker: "Live",
      title: titleOf(item),
      facts: [item.always_on ? "Always on" : "", place || (item.prefix ?? ""), versions(item, "version")].filter(Boolean),
      chips,
      muted: false,
    };
  }
  return {
    marker: kind === "series" ? "Series" : "Film",
    title: titleOf(item),
    facts: [item.year ? String(item.year) : "", place, ...(item.tags ?? []).map(tidyCase), versions(item, "version")].filter(Boolean),
    chips,
    muted: false,
  };
}
