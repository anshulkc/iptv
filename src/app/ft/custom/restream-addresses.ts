import { NetworkInfo } from "../../models/networkInfo";

export interface RestreamAddress {
  /** Complete address, exactly as the backend gave it. */
  url: string;
  label: string;
}

/**
 * The backend's `get_network_info` already returns complete addresses
 * (`http://ip:port/stream.m3u8`) in `local_ips` and `wan_ip`. They are shown,
 * copied and shared as given.
 */
export function restreamAddresses(network: NetworkInfo | null): RestreamAddress[] {
  if (!network) return [];
  const wan = network.wan_ip as unknown as string | string[] | null | undefined;
  const wans = (Array.isArray(wan) ? wan : [wan]).filter((url): url is string => !!url);
  return [
    ...(network.local_ips ?? []).map((url) => ({ url, label: "on your network" })),
    ...wans.map((url) => ({ url, label: "from the internet" })),
  ];
}
