/** The inline panels this folder adds to an expanded line. */
export type CustomPanel = "restream" | "edit-channel" | "delete-channel";

/** What a failed backend call says, as a sentence to show inline. */
export function messageOf(error: unknown): string {
  if (typeof error === "string") return error.trim() || "Something went wrong.";
  if (error && typeof error === "object" && "message" in error) return String((error as { message: unknown }).message);
  return "Something went wrong.";
}
