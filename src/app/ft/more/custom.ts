import { Channel } from "../../models/channel";
import { ChannelHeaders } from "../../models/channelHeaders";
import { CustomChannel } from "../../models/customChannel";
import { Group } from "../../models/group";
import { MediaType } from "../../models/mediaType";

/** A channel of the user's own, as the form holds it. */
export interface ChannelDraft {
  name: string;
  url: string;
  image: string;
  /** A custom entry is a live channel or a film. */
  mediaType: MediaType.livestream | MediaType.movie;
  groupId: number | null;
  userAgent: string;
  origin: string;
  referrer: string;
  ignoreSsl: boolean;
}

export interface CategoryDraft {
  name: string;
  image: string;
}

export function emptyChannelDraft(): ChannelDraft {
  return { name: "", url: "", image: "", mediaType: MediaType.livestream, groupId: null, userAgent: "", origin: "", referrer: "", ignoreSsl: false };
}

/** The form's starting point when an existing channel is edited. */
export function channelDraftOf(channel: Channel, headers?: ChannelHeaders | null): ChannelDraft {
  return {
    name: channel.name ?? "",
    url: channel.url ?? "",
    image: channel.image ?? "",
    mediaType: channel.media_type === MediaType.movie ? MediaType.movie : MediaType.livestream,
    groupId: channel.group_id ?? null,
    userAgent: headers?.user_agent ?? "",
    origin: headers?.http_origin ?? "",
    referrer: headers?.referrer ?? "",
    ignoreSsl: !!headers?.ignore_ssl,
  };
}

export interface ChannelErrors {
  name?: string;
  url?: string;
}

/** What keeps a channel from being saved. Name and address are required, as on the classic form. */
export function channelErrors(draft: ChannelDraft): ChannelErrors {
  const errors: ChannelErrors = {};
  if (!draft.name.trim()) errors.name = "Give the channel a name.";
  if (!draft.url.trim()) errors.url = "Enter the address of the stream.";
  return errors;
}

/** Whether the name or address differ from the channel being edited (then a duplicate check is due). */
export function identityChanged(draft: ChannelDraft, original: Channel | null | undefined): boolean {
  if (!original) return true;
  return draft.name.trim() !== (original.name ?? "") || draft.url.trim() !== (original.url ?? "");
}

/**
 * The channel as the backend takes it: trimmed, with the headers left out
 * when none is set. `base` carries what the form does not edit: the source
 * for a new channel, the stored row for an existing one.
 */
export function customChannelOf(draft: ChannelDraft, base: Channel, headerIds?: Pick<ChannelHeaders, "id" | "channel_id"> | null): CustomChannel {
  const text = (value: string) => value.trim() || undefined;
  const data: Channel = {
    ...(base.id != null ? { id: base.id } : {}),
    name: draft.name.trim(),
    url: draft.url.trim(),
    image: text(draft.image),
    media_type: draft.mediaType,
    source_id: base.source_id,
    group_id: draft.groupId ?? undefined,
    favorite: !!base.favorite,
  };
  const headers: ChannelHeaders = {
    ...(headerIds?.id != null ? { id: headerIds.id } : {}),
    ...(headerIds?.channel_id != null ? { channel_id: headerIds.channel_id } : {}),
    referrer: text(draft.referrer),
    user_agent: text(draft.userAgent),
    http_origin: text(draft.origin),
    ignore_ssl: draft.ignoreSsl,
  };
  const any = !!(headers.referrer || headers.user_agent || headers.http_origin || headers.ignore_ssl);
  return any ? { data, headers } : { data };
}

export function categoryDraftOf(group: Group | null | undefined): CategoryDraft {
  return { name: group?.name ?? "", image: group?.image ?? "" };
}

/** The message for a category name that cannot be saved, if any. `taken`: another category of the list has it. */
export function categoryNameError(name: string, taken: boolean): string | undefined {
  if (!name.trim()) return "Give the category a name.";
  if (taken) return "This list already has a category with this name.";
  return undefined;
}

/** The category as the backend takes it. */
export function groupOf(draft: CategoryDraft, base: Pick<Group, "id" | "source_id">): Group {
  return {
    ...(base.id != null ? { id: base.id } : {}),
    name: draft.name.trim(),
    image: draft.image.trim() || undefined,
    source_id: base.source_id,
  };
}
