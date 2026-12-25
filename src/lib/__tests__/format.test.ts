import { describe, expect, it } from "vitest";
import { formatBytes, formatCount, formatPlayTime } from "../format";
import { mdToSafeForTest } from "../../components/Markdown";

describe("format", () => {
  it("bytes", () => {
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(1536)).toBe("1.5 KB");
    expect(formatBytes(5 * 1024 * 1024 * 1024)).toBe("5.0 GB");
    expect(formatBytes(null)).toBe("—");
  });
  it("counts and play time", () => {
    expect(formatCount(12345)).toBe("1.2 万");
    expect(formatCount(320_000_000)).toBe("3.2 亿");
    expect(formatPlayTime(0)).toBe("0 分钟");
    expect(formatPlayTime(30)).toBe("不到 1 分钟");
    expect(formatPlayTime(7200)).toBe("2.0 小时");
  });
});

describe("markdown sanitizing", () => {
  it("escapes raw html and scripts", () => {
    const out = mdToSafeForTest('<script>alert(1)</script>\n**bold** [x](javascript:alert(1)) [ok](https://modrinth.com)');
    expect(out).not.toContain("<script>");
    expect(out).toContain("<strong>bold</strong>");
    expect(out).toContain('href="#"');
    expect(out).toContain('href="https://modrinth.com"');
  });
  it("blocks attribute injection in images", () => {
    const out = mdToSafeForTest('![a](https://x.com/a.png" onerror="alert(1))');
    expect(out).not.toContain("onerror=\"alert");
  });
});
