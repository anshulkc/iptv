import { Channel } from "../models/channel";
import { MediaType } from "../models/mediaType";

/** The three kinds of thing a user browses. */
export type MediaKind = "live" | "movie" | "series";

export const MEDIA_KINDS: readonly MediaKind[] = ["live", "movie", "series"];

export const KIND_TO_MEDIA_TYPE: Record<MediaKind, MediaType> = {
  live: MediaType.livestream,
  movie: MediaType.movie,
  series: MediaType.serie,
};

export function kindOf(channel: Pick<Channel, "media_type">): MediaKind | undefined {
  switch (channel.media_type) {
    case MediaType.livestream:
      return "live";
    case MediaType.movie:
      return "movie";
    case MediaType.serie:
      return "series";
    default:
      return undefined;
  }
}

/** How each kind is named in the interface. */
export const KIND_LABEL: Record<MediaKind, string> = {
  live: "Channels",
  movie: "Films",
  series: "Series",
};

/** The same in running text: "Browse films by category", "All 15 films". */
export const KIND_WORD: Record<MediaKind, string> = {
  live: "channels",
  movie: "films",
  series: "series",
};

export function isMediaKind(value: unknown): value is MediaKind {
  return value === "live" || value === "movie" || value === "series";
}

/**
 * A channel, film or series as the browse API returns it: the stored row
 * plus what was parsed out of its name. The older commands return a plain
 * Channel, so every extra field is optional here.
 */
export interface Item extends Channel {
  /** The name without prefix, year and quality tags, e.g. "John Wick". */
  title?: string;
  /** Country or label prefix, e.g. "EN", "US", "VIP". */
  prefix?: string;
  year?: number;
  /** e.g. ["4K", "HDR"] */
  quality?: string[];
  /** e.g. ["MULTI-SUB"] */
  tags?: string[];
  /** e.g. "EN · 4K · MULTI-SUB", or "". */
  variant_label?: string;
  /** How many versions of this title (or feeds of this event) exist; 1 when it stands alone. */
  variant_count?: number;
  /** Set when the live stream carries one scheduled event (a game, a fight). */
  event?: EventInfo;
  /** A permanent live channel, as opposed to a stream that exists for one event. */
  always_on?: true;
  /** Why the personalised event list has it (from list_events only). */
  reason?: "team" | "family" | "history" | "country" | "big_event";
  /** The team, family or country that reason is about, in the provider's spelling. */
  reason_name?: string;
}

/** A scheduled event read from a live stream's name. Names arrive in capitals. */
export interface EventInfo {
  /** "NBA GAME 09"; "" when the name has no slot label. */
  slot: string;
  /** "GOLDEN STATE WARRIORS @ LA CLIPPERS"; "" for an empty slot. */
  title: string;
  /** "LA CLIPPERS IN-ARENA", "ESPAÑOL"; absent for the main feed. */
  note?: string;
  /** Unix seconds. */
  starts_at?: number;
  /** Unix seconds; an estimate, never shown as a fact. */
  ends_at_estimate?: number;
  /** The name had a time but no date. */
  date_inferred?: true;
  /** As of when the request was served; recomputed from the times while shown. */
  state: "live" | "upcoming" | "ended" | "unknown" | "empty";
}

/** The name to show for an item. */
export function displayName(item: Item): string {
  return item.title?.trim() || item.name || "";
}

/** One group of search results. */
export interface SearchGroup {
  items: Item[];
  /** Number of matching titles. */
  total: number;
}

export interface CategoryMatch {
  id: number;
  name: string;
  kind?: MediaKind;
  count?: number;
}

/** What the search page needs for one query. */
export interface GroupedSearch {
  /** The text that was asked for. */
  requested: string;
  /** The query the results are for: `requested`, or its correction. */
  query: string;
  /** Set when nothing matched as typed and `query` is a correction of this. */
  correctedFrom?: string;
  /** False while the search index is being rebuilt; results may be incomplete. */
  indexReady: boolean;
  top?: Item;
  groups: Record<MediaKind, SearchGroup>;
  categories: CategoryMatch[];
}

/** `get_home_rows` */
export interface ContinueProgress {
  action: "resume" | "next" | "open_series";
  last_name: string;
  last_watched: number;
  watched_secs: number;
  position_secs: number | null;
  duration_secs: number | null;
}

export interface HomeRow {
  kind: "continue" | "favorites" | "usual" | "most_watched" | "category";
  title: string;
  group_id?: number;
  media_type?: number;
  channels: Item[];
  progress?: ContinueProgress[];
}
