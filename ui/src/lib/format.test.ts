import { describe, expect, it } from "vitest";
import { ago, baseName, bytes, dur, esc, tilde, ts } from "./format";

describe("format", () => {
  it("escapes HTML", () => {
    expect(esc(`<a href="x">'&'</a>`)).toBe("&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;&lt;/a&gt;");
    expect(esc(null)).toBe("");
  });
  it("formats sizes and durations", () => {
    expect(bytes(0)).toBe("0 B");
    expect(bytes(2_500_000)).toBe("2.5 MB");
    expect(bytes(63_000_000)).toBe("63 MB");
    expect(dur(1500)).toBe("2s");
    expect(dur(65_000)).toBe("1m 05s");
    expect(dur(3_720_000)).toBe("1h 02m");
  });
  it("relative times", () => {
    const now = 1_000_000_000_000;
    expect(ago(now - 10_000, now)).toBe("just now");
    expect(ago(now - 5 * 60_000, now)).toBe("5 min ago");
    expect(ago(now - 86_400_000, now)).toBe("yesterday");
    expect(ts("2026-12-03T01:00:00Z")).toBe(Date.UTC(2026, 11, 3, 1));
    expect(ts(null)).toBe(0);
  });
  it("paths", () => {
    expect(baseName("/home/a/Documents/")).toBe("Documents");
    expect(baseName("C:\\Users\\a\\Pictures")).toBe("Pictures");
    expect(tilde("/home/a/x", "/home/a")).toBe("~/x");
    expect(tilde("/home/ab/x", "/home/a")).toBe("/home/ab/x");
  });
});
