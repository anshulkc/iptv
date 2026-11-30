/** Lower-cases and strips accents, so "Télé" matches "tele". */
export function normalize(text: string): string {
  return text
    .normalize("NFD")
    .replace(/[̀-ͯ]/g, "")
    .toLowerCase();
}

/** The words of a query, as used for matching and highlighting. */
export function queryTokens(query: string): string[] {
  return normalize(query)
    .split(/[^a-z0-9]+/)
    .filter((token) => token.length > 0);
}

export interface TextPart {
  text: string;
  mark: boolean;
}

/**
 * Splits a name into parts, marking the start of each word that begins with
 * one of the query tokens (the longest matching token wins).
 */
export function highlight(text: string, tokens: readonly string[]): TextPart[] {
  if (!text) return [];
  if (tokens.length === 0) return [{ text, mark: false }];
  const parts: TextPart[] = [];
  const push = (value: string, mark: boolean) => {
    if (!value) return;
    const last = parts[parts.length - 1];
    if (last && last.mark === mark) last.text += value;
    else parts.push({ text: value, mark });
  };
  // Words and the separators between them, both kept.
  for (const piece of text.split(/([^\p{L}\p{N}]+)/u)) {
    if (!piece) continue;
    const normalized = normalize(piece);
    // Accent stripping can change the length; only mark when it does not.
    const token =
      normalized.length === piece.length
        ? tokens.filter((t) => normalized.startsWith(t)).sort((a, b) => b.length - a.length)[0]
        : undefined;
    if (token) {
      push(piece.slice(0, token.length), true);
      push(piece.slice(token.length), false);
    } else push(piece, false);
  }
  return parts;
}
