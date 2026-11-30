import { EPG } from "../../models/epg";
import { EPGNotify } from "../../models/epgNotify";

/** A reminder can be set for a programme that has not started, while the tray icon (which shows it) is on. */
export function canRemind(programme: Pick<EPG, "start_timestamp">, nowSeconds: number, trayEnabled: boolean | undefined): boolean {
  return trayEnabled !== false && programme.start_timestamp > nowSeconds;
}

/** What the backend stores for a reminder. */
export function reminderOf(programme: Pick<EPG, "epg_id" | "title" | "start_timestamp">, channelName: string): EPGNotify {
  return {
    epg_id: programme.epg_id,
    title: programme.title,
    start_timestamp: programme.start_timestamp,
    channel_name: channelName,
  };
}
