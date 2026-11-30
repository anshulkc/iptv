/** Width class requested from TMDB for the 50px tile image box. */
export const TMDB_TILE_SIZE = "w92";
/** Width class requested from TMDB for poster cards (about 120-190px wide). */
export const TMDB_POSTER_SIZE = "w342";

const TMDB_IMAGE = /^(https?:\/\/image\.tmdb\.org\/t\/p\/)[^\/?#]+(\/[^?#]+)/i;

/**
 * Returns the URL a tile should load for a channel image.
 * TMDB serves every image in several widths under `/t/p/<size>/`; providers
 * usually link the large ones (w500, w600_and_h900_bestv2, original), which
 * are far bigger than a tile needs. Any other URL is returned untouched.
 */
export function tileImageUrl(
  url: string | undefined | null,
  size: string = TMDB_TILE_SIZE,
): string | undefined {
  const trimmed = url?.trim();
  if (!trimmed) return undefined;
  const match = TMDB_IMAGE.exec(trimmed);
  if (!match) return trimmed;
  return `${match[1]}${size}${match[2]}`;
}

/**
 * Up to two characters standing in for a missing image: the first letter or
 * digit of the first two words of the name.
 */
export function nameInitials(name: string | undefined | null): string {
  if (!name) return "";
  const words = name.split(/[^\p{L}\p{N}]+/u).filter((word) => word.length > 0);
  return words
    .slice(0, 2)
    .map((word) => Array.from(word)[0].toUpperCase())
    .join("");
}
