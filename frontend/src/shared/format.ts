import type { Election, ElectionLabel } from "./api";

export const STATUS_TEXT: Record<ElectionLabel, string> = {
  draft: "Draft",
  scheduled: "Scheduled",
  open: "Voting open",
  ending: "Ending",
  ended: "Ended",
};

export const short = (hex: string) => `${hex.slice(0, 12)}…${hex.slice(-6)}`;

export const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

export const formatTime = (seconds: number) =>
  new Date(seconds * 1000).toLocaleString([], { dateStyle: "medium", timeStyle: "short" });

/** Unix seconds → value for <input type="datetime-local"> in local time. */
export function toInput(seconds: number | null): string {
  if (!seconds) return "";
  const d = new Date(seconds * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export const fromInput = (value: string): number | null =>
  value ? Math.floor(new Date(value).getTime() / 1000) : null;

export function scheduleText(e: Election): string {
  const parts: string[] = [];
  if (e.starts_at) parts.push(`starts ${formatTime(e.starts_at)}`);
  if (e.ends_at) parts.push(`ends ${formatTime(e.ends_at)}`);
  return parts.length ? parts.join(" · ") : "Started and ended by hand";
}
