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
  /** On an episode: the series it belongs to, its season's row and its number in the season. */
  series_id?: number;
  season_id?: number;
  episode_num?: number;
}
