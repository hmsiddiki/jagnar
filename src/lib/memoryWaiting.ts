import type { MemoryEntry } from "$lib/api";

/**
 * The agents' suggestions that wait for the user, of every project: the sidebar counts them and the Memory page lists
 * them, whatever project is open (the page showed only the open project's, so a count of 5 could show none).
 */
export function waitingSuggestions(all: MemoryEntry[]): MemoryEntry[] {
  return all.filter((e) => e.status === "suggested");
}
