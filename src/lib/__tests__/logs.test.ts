import { describe, expect, it } from "vitest";
import { appendLogs, filterLogs, LOG_LIMIT, parseLogFile } from "../logs";
const line = (text: string, level = "INFO") => ({ text, level });

describe("log buffers", () => {
  it("keeps the newest lines in order across the capacity boundary", () => {
    const previous = Array.from({ length: LOG_LIMIT }, (_, i) => line(String(i)));
    const next = appendLogs(previous, [line("new")]);
    expect(next).toHaveLength(LOG_LIMIT);
    expect(next[0].text).toBe("1");
    expect(next.at(-1)?.text).toBe("new");
    expect(previous[0].text).toBe("0");
  });
  it("bounds a burst larger than the entire buffer", () => {
    const burst = Array.from({ length: LOG_LIMIT * 2 }, (_, i) => line(String(i)));
    expect(appendLogs([line("old")], burst)).toEqual(burst.slice(-LOG_LIMIT));
    expect(appendLogs([], [line("first")])).toEqual([line("first")]);
  });
  it("avoids copying for empty events or an inactive filter", () => {
    const lines = [line("one")];
    expect(appendLogs(lines, [])).toBe(lines);
    expect(filterLogs(lines, "  ", false)).toBe(lines);
  });
  it("only includes problem levels and searches without case sensitivity", () => {
    const lines = [line("debug", "DEBUG"), line("info"), line("Warning", "WARN"), line("fatal", "FATAL"), line("error", "ERROR"), line("stderr", "STDERR")];
    expect(filterLogs(lines, "", true)).toEqual(lines.slice(2));
    expect(filterLogs(lines, " WARN ", true)).toEqual([lines[2]]);
    expect(filterLogs(lines, "missing", false)).toEqual([]);
  });
  it("parses empty files, CRLF, warnings and exception stack lines", () => {
    expect(parseLogFile("")).toEqual([]);
    expect(parseLogFile("[main/WARN] warn\r\n  at method\r\ninfo").map(l => l.level)).toEqual(["WARN", "ERROR", "INFO"]);
  });
});
