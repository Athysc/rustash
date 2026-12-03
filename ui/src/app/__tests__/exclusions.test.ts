import { describe, expect, it } from "vitest";
import type { ExcludeDto } from "../../services/types";
import { autoExcluded, emptyDraft, exclCount, fromDto, isUnchecked, newSourceDraft, normExt, normRel, ruleText, toDto, toggleUnchecked } from "../exclusions";

const dto = (over: Partial<ExcludeDto> = {}): ExcludeDto => ({
  folders: [],
  files: [],
  extensions: [],
  patterns: [],
  maxFileSize: null,
  excludeHidden: null,
  excludeJunk: null,
  respectGitignore: null,
  caseInsensitive: null,
  ...over,
});

describe("exclusion draft <-> config mapping", () => {
  it("maps every UI control onto the config lists", () => {
    const d = newSourceDraft();
    d.exts = ["*.LOG", ".iso"];
    d.rules = [
      { kind: "path", v: "Archive/Old Scans/" },
      { kind: "glob", v: "**/*.bak" },
      { kind: "folder", v: "cache" },
      { kind: "file", v: "secret.txt" },
    ];
    d.unchecked = ["Photos/Raw"];
    d.skipHidden = true;
    d.maxSize = { on: true, val: 2, unit: "GB" };
    const out = toDto(d);
    expect(out.folders).toEqual([".git", ".cache", "__pycache__", ".pytest_cache", ".gradle", "/Photos/Raw", "cache"]);
    expect(out.files).toEqual([".DS_Store", "Thumbs.db", "desktop.ini", "secret.txt"]);
    expect(out.patterns).toEqual(["*.tmp", "*.temp", "*.swp", "~$*", "/Archive/Old Scans", "**/*.bak"]);
    expect(out.extensions).toEqual(["log", "iso"]);
    expect(out.maxFileSize).toBe(2_000_000_000);
    expect(out.excludeHidden).toBe(true);
    expect(out.respectGitignore).toBeNull();
  });

  it("round-trips through the config shape", () => {
    const d = newSourceDraft();
    d.presets.push("node_modules");
    d.exts = ["mkv"];
    d.rules = [
      { kind: "path", v: "Videos/raw" },
      { kind: "glob", v: "*.part" },
    ];
    d.unchecked = ["Archive"];
    d.maxSize = { on: true, val: 500, unit: "MB" };
    d.respectGitignore = true;
    const back = fromDto(toDto(d));
    expect(new Set(back.presets)).toEqual(new Set(d.presets));
    expect(back.exts).toEqual(["mkv"]);
    expect(back.rules).toEqual(d.rules);
    expect(back.unchecked).toEqual(["Archive"]);
    expect(back.maxSize).toEqual({ on: true, val: 500, unit: "MB" });
    expect(back.respectGitignore).toBe(true);
    // Same config, up to list order (presets come back in display order).
    const sorted = (x: ExcludeDto) => ({ ...x, folders: [...x.folders].sort(), files: [...x.files].sort(), patterns: [...x.patterns].sort() });
    expect(sorted(toDto(back))).toEqual(sorted(toDto(d)));
  });

  it("keeps hand-written entries that are not presets", () => {
    const d = fromDto(dto({ folders: [".git", "node_modules", "logs", "/Old/Stuff", "/build-*"], files: ["Thumbs.db"], patterns: ["/notes.txt"] }));
    expect(d.presets).toEqual(["node_modules", "git"]);
    // A partial preset (Thumbs.db without desktop.ini) stays a plain file rule.
    expect(d.rules).toContainEqual({ kind: "file", v: "Thumbs.db" });
    expect(d.rules).toContainEqual({ kind: "folder", v: "logs" });
    expect(d.rules).toContainEqual({ kind: "folder", v: "/build-*" });
    expect(d.rules).toContainEqual({ kind: "path", v: "notes.txt" });
    expect(d.unchecked).toEqual(["Old/Stuff"]);
    const out = toDto(d);
    expect(new Set(out.folders)).toEqual(new Set([".git", "node_modules", "logs", "/Old/Stuff", "/build-*"]));
    expect(out.files).toEqual(["Thumbs.db"]);
    expect(out.patterns).toEqual(["/notes.txt"]);
  });

  it("preserves an explicit exclude_hidden = false and exclude_junk", () => {
    const d = fromDto(dto({ excludeHidden: false, excludeJunk: false }));
    expect(d.skipHidden).toBe(false);
    expect(toDto(d).excludeHidden).toBe(false);
    expect(toDto(d).excludeJunk).toBe(false);
    expect(toDto(emptyDraft()).excludeHidden).toBeNull();
  });
});

describe("exclusion helpers", () => {
  it("normalises extensions and paths", () => {
    expect(normExt(" *.MKV ")).toBe("mkv");
    expect(normExt(".iso")).toBe("iso");
    expect(normRel("\\Archive\\Old\\")).toBe("Archive/Old");
    expect(ruleText({ kind: "path", v: "A/B/" })).toBe("/A/B");
    expect(ruleText({ kind: "glob", v: "**/*.bak" })).toBe("**/*.bak");
  });

  it("tracks unchecked tree folders", () => {
    const d = emptyDraft();
    toggleUnchecked(d, "A/B", false);
    toggleUnchecked(d, "A/B/C", false);
    expect(isUnchecked(d, "A/B/C/D")).toBe(true);
    expect(isUnchecked(d, "A/Bee")).toBe(false);
    toggleUnchecked(d, "A", false);
    expect(d.unchecked).toEqual(["A"]);
    toggleUnchecked(d, "A", true);
    expect(d.unchecked).toEqual([]);
  });

  it("explains folders excluded by presets, rules or hidden", () => {
    const d = newSourceDraft();
    d.rules.push({ kind: "folder", v: "logs" });
    expect(autoExcluded(d, ".git", true)).toBe(".git");
    expect(autoExcluded(d, "logs", false)).toBe("logs");
    expect(autoExcluded(d, ".config", true)).toBe("");
    d.skipHidden = true;
    expect(autoExcluded(d, ".config", true)).toBe("hidden");
    expect(exclCount(d)).toBe(5 + 1 + 1);
  });
});
