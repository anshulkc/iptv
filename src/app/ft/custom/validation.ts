import { ChannelHeaders } from "../../models/channelHeaders";
import { CustomChannel } from "../../models/customChannel";
import { Group } from "../../models/group";
import { MediaType } from "../../models/mediaType";

/** What the channel form holds while it is being filled in. */
export interface ChannelFields {
  name: string;
  url: string;
  image: string;
  mediaType: MediaType.livestream | MediaType.movie;
  /** Id of the chosen category, none when null. */
  groupId: number | null;
  userAgent: string;
  httpOrigin: string;
  referrer: string;
  ignoreSsl: boolean;
}

export const EMPTY_CHANNEL: ChannelFields = {
  name: "",
  url: "",
  image: "",
  mediaType: MediaType.livestream,
  groupId: null,
  userAgent: "",
  httpOrigin: "",
  referrer: "",
  ignoreSsl: false,
};

export const REQUIRED = "This is required.";
export const CHANNEL_EXISTS = "This list already has a channel with this name and address.";
export const GROUP_EXISTS = "This list already has a category with this name.";

/** A required text field: its error, or null. Spaces alone do not count. */
export function requiredError(value: string): string | null {
  return value.trim() ? null : REQUIRED;
}

/** The backend wants nothing for an empty text field. */
function textOrUndefined(value: string): string | undefined {
  return value.trim() || undefined;
}

/**
 * The command argument for adding or editing a channel. Empty headers are
 * left out altogether: for an edit the backend then removes the old ones.
 */
export function channelPayload(fields: ChannelFields, sourceId: number, id?: number): CustomChannel {
  const headers: ChannelHeaders = {
    user_agent: textOrUndefined(fields.userAgent),
    http_origin: textOrUndefined(fields.httpOrigin),
    referrer: textOrUndefined(fields.referrer),
    ignore_ssl: fields.ignoreSsl || undefined,
  };
  const hasHeaders = !!(headers.user_agent || headers.http_origin || headers.referrer || headers.ignore_ssl);
  return {
    data: {
      id,
      name: fields.name.trim(),
      url: fields.url.trim(),
      image: textOrUndefined(fields.image),
      media_type: fields.mediaType,
      source_id: sourceId,
      group_id: fields.groupId ?? undefined,
      favorite: false,
    },
    headers: hasHeaders ? headers : undefined,
  };
}

/** The command argument for adding or editing a category. */
export function groupPayload(name: string, image: string, sourceId: number, id?: number): Group {
  return { id, name: name.trim(), image: textOrUndefined(image), source_id: sourceId };
}

/**
 * Whether a name or address check against the backend is needed: not while
 * either is empty, and not for an edit that changed neither.
 */
export function needsExistsCheck(
  name: string,
  url: string,
  original?: { name?: string; url?: string },
): boolean {
  if (!name.trim() || !url.trim()) return false;
  return !(original && original.name === name.trim() && original.url === url.trim());
}

/** A category name needs a check unless empty or unchanged by an edit. */
export function needsGroupCheck(name: string, originalName?: string): boolean {
  const value = name.trim();
  return !!value && value !== originalName;
}

/** A file name for an exported channel or category: safe on every system. */
export function exportFileName(name: string | undefined, extension: string): string {
  const safe = (name ?? "")
    .replace(/[\/\\:*?"<>|]/g, "_")
    .replace(/[\x00-\x1F\x7F]/g, "")
    .replace(/^\.+/, "")
    .replace(/\.+$/, "")
    .trim();
  return (safe || "untitled") + extension;
}
