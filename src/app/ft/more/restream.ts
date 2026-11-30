import { CHANNEL_EXTENSION } from "../../models/extensions";
import { sanitizeFileName } from "../../utils";

/** `get_network_info`, as the backend returns it: whole addresses, not bare IPs. */
export interface NetworkInfo {
  port: number;
  /** "http://192.168.1.20:3000/stream.m3u8", one per network interface. */
  local_ips: string[];
  /** The same for the public address; needs the port forwarded on the router. */
  wan_ip: string | string[];
}

export interface RestreamAddress {
  address: string;
  /** Where it can be reached from. */
  reach: "home" | "internet";
}

/** The addresses another device can open, the ones on the home network first. */
export function restreamAddresses(network: NetworkInfo | null | undefined): RestreamAddress[] {
  if (!network) return [];
  const seen = new Set<string>();
  const list: RestreamAddress[] = [];
  const add = (address: string | undefined, reach: RestreamAddress["reach"]) => {
    const value = address?.trim();
    if (!value || seen.has(value)) return;
    seen.add(value);
    list.push({ address: value, reach });
  };
  for (const address of network.local_ips ?? []) add(address, "home");
  for (const address of [network.wan_ip].flat()) add(address, "internet");
  return list;
}

/** Suggested name for the file that shares a re-stream, as the classic screen named it. */
export function restreamFileName(channelName: string | undefined): string {
  return `${sanitizeFileName(channelName ?? "channel")}_rst${CHANNEL_EXTENSION}`;
}
