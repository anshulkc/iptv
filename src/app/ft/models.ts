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

/** Top-bar tabs; "home" reads "All" while a search is active. */
export type TabId = "home" | "live" | "movies" | "series";

export const TAB_KIND: Record<Exclude<TabId, "home">, MediaKind> = {
  live: "live",
  movies: "movie",
  series: "series",
};

export const KIND_TAB: Record<MediaKind, Exclude<TabId, "home">> = {
  live: "live",
  movie: "movies",
  series: "series",
};

export const KIND_LABEL: Record<MediaKind, string> = {
  live: "Live",
  movie: "Movies",
  series: "Series",
};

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
  /** How many versions of this title exist; 1 when it stands alone. */
  variant_count?: number;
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
  channels: Channel[];
  progress?: ContinueProgress[];
}

/** `get_category_counts` */
export interface CategoryCount {
  group_id: number;
  media_type: number;
  count: number;
}
