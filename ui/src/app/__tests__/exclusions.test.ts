import { describe, expect, it } from "vitest";
import type { ExcludeDto } from "../../services/types";
import { autoExcluded, emptyDraft, exclCount, fromDto, isKept, newSourceDraft, normExt, normRel, rebase, ruleText, toDeselected, toDto } from "../exclusions";
import { setChecked, type Children } from "../selection";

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
    // Tree unchecks go to `deselected`, not to the exclusion lists.
    expect(out.folders).toEqual([".git", ".cache", "__pycache__", ".pytest_cache", ".gradle", "cache"]);
    expect(toDeselected(d)).toEqual({ folders: ["Photos/Raw"], files: [] });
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
    const back = fromDto(toDto(d), toDeselected(d));
    expect(new Set(back.presets)).toEqual(new Set(d.presets));
    expect(back.exts).toEqual(["mkv"]);
    expect(back.rules).toEqual(d.rules);
    expect(back.unchecked).toEqual(["Archive"]);
    expect(back.maxSize).toEqual({ on: true, val: 500, unit: "MB" });
    expect(back.respectGitignore).toBe(true);
    // Same config, up to list order (presets come back in display order).
    const sorted = (x: ExcludeDto) => ({ ...x, folders: [...x.folders].sort(), files: [...x.files].sort(), patterns: [...x.patterns].sort() });
    expect(sorted(toDto(back))).toEqual(sorted(toDto(d)));
    expect(toDeselected(back)).toEqual({ folders: ["Archive"], files: [] });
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

  it("maps unchecked tree items to deselected and back", () => {
    const d = emptyDraft();
    d.unchecked = ["Archive"];
    d.uncheckedFiles = ["Work/draft.txt"];
    const out = toDto(d);
    expect(out.folders).toEqual([]);
    expect(out.files).toEqual([]);
    const sel = toDeselected(d);
    expect(sel).toEqual({ folders: ["Archive"], files: ["Work/draft.txt"] });
    const back = fromDto(out, sel);
    expect(back.unchecked).toEqual(["Archive"]);
    expect(back.uncheckedFiles).toEqual(["Work/draft.txt"]);
    expect(back.kept).toEqual([]);
    // Unanchored or glob file entries stay rules.
    const h = fromDto(dto({ files: ["secret.txt", "/a*.txt"] }));
    expect(h.uncheckedFiles).toEqual([]);
    expect(h.rules).toEqual([
      { kind: "file", v: "secret.txt" },
      { kind: "file", v: "/a*.txt" },
    ]);
    // Tree items are summarised on General, not counted as exclusion rules.
    expect(exclCount(d)).toBe(0);
  });

  it("keeps unchecks saved by older versions where they were, until changed in the tree", () => {
    // An old config: the tree stored unchecks as anchored exclusion entries.
    const old = dto({ folders: ["/Archive", "/Work/Old"], files: ["/notes.txt"] });
    const d = fromDto(old, { folders: ["Music"], files: [] });
    expect(d.unchecked).toEqual(["Archive", "Work/Old", "Music"]);
    expect(d.uncheckedFiles).toEqual(["notes.txt"]);
    expect(d.kept).toEqual(["Archive", "Work/Old", "notes.txt"]);
    expect(isKept(d, "Archive/x")).toBe(true);
    expect(isKept(d, "Music")).toBe(false);
    // Saved unchanged: the exact same config (copies stay kept).
    expect(toDto(d)).toEqual(old);
    expect(toDeselected(d)).toEqual({ folders: ["Music"], files: [] });

    // Checking one item inside an old uncheck: its siblings stay "kept".
    const kids: Record<string, { name: string; isDir: boolean }[]> = {
      "": [
        { name: "Archive", isDir: true },
        { name: "Work", isDir: true },
        { name: "Music", isDir: true },
        { name: "notes.txt", isDir: false },
      ],
      Archive: [
        { name: "2023", isDir: true },
        { name: "2024", isDir: true },
      ],
      Work: [{ name: "Old", isDir: true }, { name: "Now", isDir: true }],
    };
    const children = ((dir: string) => kids[dir]?.map((k) => ({ ...k, hidden: false, size: 0, expandable: k.isDir, depthLimited: false }))) as Children;
    expect(setChecked(d, children, "Archive/2024", true, true)).toBe(true);
    expect(d.unchecked).toContain("Archive/2023");
    expect(toDto(d).folders).toEqual(["/Work/Old", "/Archive/2023"]);

    // Re-checking and unchecking an old item in the tree makes it a tree
    // uncheck: its copies will be trashed.
    setChecked(d, children, "notes.txt", false, true);
    setChecked(d, children, "notes.txt", false, false);
    expect(toDto(d).files).toEqual([]);
    expect(toDeselected(d).files).toEqual(["notes.txt"]);
    // Unchecking a folder that holds an old uncheck takes it over too.
    setChecked(d, children, "Work", true, false);
    expect(toDto(d).folders).toEqual(["/Archive/2023"]);
    expect(toDeselected(d).folders).toEqual(["Music", "Work"]);
  });

  it("explains folders excluded by presets, rules or hidden", () => {
    const d = newSourceDraft();
    d.rules.push({ kind: "folder", v: "logs" });
    expect(autoExcluded(d, ".git", true)).toBe(".git");
    expect(autoExcluded(d, "logs", false)).toBe("logs");
    expect(autoExcluded(d, ".config", true)).toBe("");
    d.skipHidden = true;
    expect(autoExcluded(d, ".config", true)).toBe("hidden");
    // Files: preset file names and extension chips.
    expect(autoExcluded(d, ".DS_Store", true, false)).toBe(".DS_Store");
    d.exts = ["iso"];
    expect(autoExcluded(d, "disk.ISO", false, false)).toBe(".iso");
    expect(autoExcluded(d, ".git", true, false)).toBe("hidden");
    d.exts = [];
    expect(exclCount(d)).toBe(5 + 1 + 1);
  });
});

describe("rebase", () => {
  it("moves tree unchecks and path rules, and drops what maps to null", () => {
    const d = { ...newSourceDraft(), unchecked: ["A", "B/c"], uncheckedFiles: ["x.txt"], kept: ["A"], rules: [{ kind: "path" as const, v: "B/c" }, { kind: "glob" as const, v: "*.log" }] };
    rebase(d, (r) => `Docs/${r}`);
    expect(d.unchecked).toEqual(["Docs/A", "Docs/B/c"]);
    expect(d.uncheckedFiles).toEqual(["Docs/x.txt"]);
    expect(d.kept).toEqual(["Docs/A"]);
    expect(d.rules).toEqual([{ kind: "path", v: "Docs/B/c" }, { kind: "glob", v: "*.log" }]);
    rebase(d, (r) => (r.startsWith("Docs/B") ? null : r.slice(5)));
    expect(d.unchecked).toEqual(["A"]);
    expect(d.rules).toEqual([{ kind: "glob", v: "*.log" }]);
  });
});
