export interface NormalizedUrl {
  url: string;
  /** The address had no http:// or https:// and http was assumed. */
  assumedHttp: boolean;
  /** The address had no path and /player_api.php was added. */
  addedApiPath: boolean;
}

/**
 * Turns what a user types for an Xtream server into the API address.
 * Providers usually hand out "http://host:port"; the API lives at
 * /player_api.php on that host. Throws if the text is not an address.
 */
export function normalizeXtreamUrl(input: string): NormalizedUrl {
  let text = input.trim();
  const assumedHttp = !/^https?:\/\//i.test(text);
  if (assumedHttp) text = `http://${text}`;
  const url = new URL(text);
  const addedApiPath = url.pathname === "/" || url.pathname === "";
  if (addedApiPath) url.pathname = "/player_api.php";
  return { url: url.toString(), assumedHttp, addedApiPath };
}
