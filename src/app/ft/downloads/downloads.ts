export type DownloadState = "queued" | "downloading" | "paused" | "done" | "failed" | "missing";

/** A film or an episode saved, or being saved, for watching offline. As the backend sends it. */
export interface Download {
  id: number;
  /** The catalogue row it belongs to, while there is one. */
  channel_id?: number;
  source_id: number;
  /** 1 film, 3 episode. */
  kind: 1 | 3;
  title: string;
  series_title?: string;
  series_id?: number;
  season_number?: number;
  episode_num?: number;
  image?: string;
  path: string;
  bytes_total?: number;
  bytes_done: number;
  state: DownloadState;
  paused_reason?: "watching" | "user";
  error?: string;
  /** Unix seconds. */
  created_at: number;
  finished_at?: number;
}

export interface DownloadsSummary {
  used_bytes: number;
  free_bytes?: number;
  folder: string;
}

const UNITS = ["bytes", "KB", "MB", "GB", "TB"];

/** A size in plain units: "350 MB", "1.4 GB". One decimal from a gigabyte up. */
export function formatBytes(bytes: number | undefined | null): string {
  if (bytes == null || !Number.isFinite(bytes) || bytes < 0) return "";
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < UNITS.length - 1) {
    value /= 1000;
    unit++;
  }
  const digits = unit >= 3 && value < 100 ? 1 : 0;
  return `${value.toFixed(digits).replace(/\.0$/, "")} ${UNITS[unit]}`;
}

/** 0 to 100, or null while the size is not known. */
export function percentOf(download: Pick<Download, "bytes_done" | "bytes_total" | "state">): number | null {
  if (download.state === "done") return 100;
  if (!download.bytes_total || download.bytes_total <= 0) return null;
  return Math.max(0, Math.min(100, Math.floor((download.bytes_done / download.bytes_total) * 100)));
}

/** "350 MB of 1.4 GB", or just what is done while the total is unknown. */
export function sizeLine(download: Pick<Download, "bytes_done" | "bytes_total">): string {
  const done = formatBytes(download.bytes_done);
  return download.bytes_total ? `${done} of ${formatBytes(download.bytes_total)}` : done;
}

/**
 * The state in a few words, as it stands in place of "Download":
 * "Queued", "42%", "Paused while watching", "Downloaded", "Failed".
 */
export function stateLabel(download: Pick<Download, "state" | "paused_reason" | "bytes_done" | "bytes_total">): string {
  switch (download.state) {
    case "queued":
      return "Queued";
    case "downloading": {
      const percent = percentOf(download);
      return percent == null ? "Downloading" : `${percent}%`;
    }
    case "paused":
      return download.paused_reason === "watching" ? "Paused while watching" : "Paused";
    case "done":
      return "Downloaded";
    case "failed":
      return "Failed";
    case "missing":
      return "File not found";
  }
}

/** "S2 E4" when both are known. */
export function episodeCode(download: Pick<Download, "season_number" | "episode_num">): string {
  const season = download.season_number != null ? `S${download.season_number}` : "";
  const episode = download.episode_num != null ? `E${download.episode_num}` : "";
  return [season, episode].filter(Boolean).join(" ");
}

export const isFinished = (download: Download) => download.state === "done" || download.state === "missing";

/** What is being fetched or waiting: the one in progress first, then paused, then the queue in order, then failures. */
export function queueOf(downloads: readonly Download[]): Download[] {
  const rank: Record<DownloadState, number> = { downloading: 0, paused: 1, queued: 2, failed: 3, done: 9, missing: 9 };
  return downloads
    .filter((download) => !isFinished(download))
    .sort((a, b) => rank[a.state] - rank[b.state] || a.created_at - b.created_at || a.id - b.id);
}

export interface SeasonGroup {
  season: number | null;
  episodes: Download[];
}

export interface SeriesGroup {
  key: string;
  title: string;
  seasons: SeasonGroup[];
}

export interface Library {
  films: Download[];
  series: SeriesGroup[];
}

/** Finished files: films by title; episodes by series, then season and episode. */
export function libraryOf(downloads: readonly Download[]): Library {
  const finished = downloads.filter(isFinished);
  const films = finished.filter((download) => download.kind === 1).sort((a, b) => a.title.localeCompare(b.title));
  const bySeries = new Map<string, Download[]>();
  for (const episode of finished.filter((download) => download.kind === 3)) {
    const key = episode.series_id != null ? `id:${episode.series_id}` : `t:${episode.series_title ?? ""}`;
    bySeries.set(key, [...(bySeries.get(key) ?? []), episode]);
  }
  const series = [...bySeries.entries()]
    .map(([key, episodes]) => {
      const bySeason = new Map<number | null, Download[]>();
      for (const episode of episodes) {
        const season = episode.season_number ?? null;
        bySeason.set(season, [...(bySeason.get(season) ?? []), episode]);
      }
      const seasons = [...bySeason.entries()]
        .sort(([a], [b]) => (a ?? Infinity) - (b ?? Infinity))
        .map(([season, list]) => ({
          season,
          episodes: list.sort((a, b) => (a.episode_num ?? Infinity) - (b.episode_num ?? Infinity) || a.title.localeCompare(b.title)),
        }));
      return { key, title: episodes.find((episode) => episode.series_title)?.series_title ?? "Other episodes", seasons };
    })
    .sort((a, b) => a.title.localeCompare(b.title));
  return { films, series };
}
