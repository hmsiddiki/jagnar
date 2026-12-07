import type { HistoryPage } from "$lib/api";

/** The master's `agent_session_page` over lines held in a test (no snapping of where a part starts). */
export function pageOf(
  lines: string[],
  at: { before?: number; limit?: number; from?: number } = {},
  times: number[] = lines.map(() => 0),
): HistoryPage {
  const total = lines.length;
  const end = at.from !== undefined ? total : Math.min(at.before ?? total, total);
  const from = at.from !== undefined ? Math.min(at.from, total) : Math.max(0, end - Math.max(1, at.limit ?? 300));
  return { lines: lines.slice(from, end), times: times.slice(from, end), from, total };
}
