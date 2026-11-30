import { MediaType } from "./mediaType";

export class Channel {
  id?: number;
  name?: string;
  group_id?: number;
  image?: string;
  url?: string;
  media_type?: MediaType;
  source_id?: number;
  favorite?: boolean;
  stream_id?: number;
  tv_archive?: boolean;
  hidden?: boolean;
  /** On a season row: the provider's id of its series. Episode rows do not carry it. */
  series_id?: number;
  /** On an episode: its season's row and its number in the season. */
  season_id?: number;
  episode_num?: number;
  /** On a season row its own number, on an episode row its season's; absent when the provider gave none. */
  season_number?: number;
}
