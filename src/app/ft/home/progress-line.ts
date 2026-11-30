import { ContinueProgress } from "../models";

export interface ProgressLine {
  /** One line of context under the title. */
  text: string;
  /** How far through, 1 to 100, when it is known. */
  percent: number | null;
}

const DAY = 86400;

/** "today", "yesterday", "Friday", or a date for anything older than a week. */
export function relativeDay(timestampSecs: number, now: Date): string {
  const then = new Date(timestampSecs * 1000);
  const startOfDay = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime() / 1000;
  const days = Math.round((startOfDay(now) - startOfDay(then)) / DAY);
  if (days <= 0) return "today";
  if (days === 1) return "yesterday";
  if (days < 7) return then.toLocaleDateString(undefined, { weekday: "long" });
  return then.toLocaleDateString(undefined, { day: "numeric", month: "short" });
}

/** "52 min left", "1 h 20 min left". */
export function timeLeft(seconds: number): string {
  const minutes = Math.max(1, Math.round(seconds / 60));
  if (minutes < 60) return `${minutes} min left`;
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return rest ? `${hours} h ${rest} min left` : `${hours} h left`;
}

/** The line and progress bar for one "Continue watching" entry. */
export function progressLine(progress: ContinueProgress | undefined, now: Date): ProgressLine {
  if (!progress) return { text: "", percent: null };
  const { position_secs: position, duration_secs: duration } = progress;
  const known = position != null && duration != null && duration > 0;
  const percent = known ? Math.min(100, Math.max(1, Math.round((position / duration) * 100))) : null;
  const episode = progress.last_name?.trim();
  if (progress.action === "next") {
    return { text: [episode, "next episode"].filter(Boolean).join(" · "), percent: null };
  }
  if (progress.action === "open_series") {
    return { text: episode || `Watched ${relativeDay(progress.last_watched, now)}`, percent: null };
  }
  if (known) {
    return { text: [episode, timeLeft(duration - position)].filter(Boolean).join(" · "), percent };
  }
  return { text: `Watched ${relativeDay(progress.last_watched, now)}`, percent: null };
}
