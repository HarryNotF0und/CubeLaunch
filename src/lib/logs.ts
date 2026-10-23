import type { LogLine } from "./api";

export const LOG_LIMIT = 5000;

/** Bound allocation even when a single event contains a very large burst. */
export function appendLogs(previous: LogLine[], incoming: LogLine[]): LogLine[] {
  if (!incoming.length) return previous;
  if (incoming.length >= LOG_LIMIT) return incoming.slice(-LOG_LIMIT);
  return previous.slice(-Math.min(previous.length, LOG_LIMIT - incoming.length)).concat(incoming);
}

export function parseLogFile(text: string): LogLine[] {
  if (!text) return [];
  return text.split(/\r?\n/).map((text) => ({
    level: /\/(ERROR|FATAL)\]|^\s+at |Exception/.test(text) ? "ERROR" : /\/WARN\]/.test(text) ? "WARN" : "INFO",
    text,
  }));
}

export function filterLogs(lines: LogLine[], query: string, onlyProblems: boolean): LogLine[] {
  const search = query.trim().toLowerCase();
  if (!search && !onlyProblems) return lines;
  return lines.filter((line) => (!onlyProblems || ["WARN", "ERROR", "FATAL", "STDERR"].includes(line.level)) && (!search || line.text.toLowerCase().includes(search)));
}
