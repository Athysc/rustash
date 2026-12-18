// The exclusion editor's model (mockup: presets, extension chips, path/glob
// rules, unchecked folders, skip hidden, size limit) mapped losslessly onto
// the config's `[sources.exclude]` lists (plan §6.1):
//
//   preset            → its folders / files / patterns entries
//   extension chip    → extensions
//   path rule  "A/B"  → patterns "/A/B"   (anchored; file or folder)
//   glob rule         → patterns verbatim (gitignore syntax)
//   unchecked folder  → `[sources.deselected]` folders "A/B"   ("What to back up" tree)
//   unchecked file    → `[sources.deselected]` files   "A/b.txt"
//   hand-written folders/files entries stay as "folder"/"file" rules.
//
// Unchecked tree items are exclusions, not an include list: anything new
// that appears later inside a checked folder is backed up automatically.
// The tri-state logic lives in ./selection.ts.
//
// Rules (everything on the Exclusions tab) keep their matches' copies at a
// destination. Tree unchecks do not: copies already backed up are moved to
// the destination's trash on the next run (deletion limit applies).
//
// Backward compatibility: before `deselected` existed, the tree (and the old
// "Choose subfolders" list) stored unchecks as anchored literal entries in
// `folders` ("/A/B") / `files` ("/A/b.txt"), which keep their copies. Those
// still load as unchecked tree items, are remembered in `ExclDraft.kept`, and
// are written back to the same place (same behaviour) until the user changes
// that item in the tree; then it becomes a `deselected` entry.
import type { DeselectedDto, ExcludeDto } from "../services/types";

export interface Preset {
  id: string;
  label: string;
  folders?: string[];
  files?: string[];
  patterns?: string[];
}

export const PRESETS: Preset[] = [
  { id: "node_modules", label: "node_modules", folders: ["node_modules"] },
  { id: "git", label: ".git", folders: [".git"] },
  { id: "ds_store", label: ".DS_Store", files: [".DS_Store"] },
  { id: "thumbs", label: "Thumbs.db · desktop.ini", files: ["Thumbs.db", "desktop.ini"] },
  { id: "tmp", label: "*.tmp · *.swp · ~$*", patterns: ["*.tmp", "*.temp", "*.swp", "~$*"] },
  { id: "caches", label: "Caches (.cache, __pycache__)", folders: [".cache", "__pycache__", ".pytest_cache", ".gradle"] },
  { id: "build", label: "Build output (target/, dist/)", folders: ["target", "dist", "build", ".next"] },
  { id: "venv", label: "Virtualenvs (.venv)", folders: [".venv", "venv"] },
];

/** Presets switched on for a brand-new source. */
export const NEW_SOURCE_PRESETS = ["git", "ds_store", "thumbs", "tmp", "caches"];

export type RuleKind = "path" | "glob" | "folder" | "file";
export interface Rule {
  kind: RuleKind;
  v: string;
}

export const UNIT = { MB: 1e6, GB: 1e9 } as const;
export type Unit = keyof typeof UNIT;

export interface ExclDraft {
  presets: string[];
  exts: string[];
  rules: Rule[];
  /** Folders unchecked in the tree (source-relative, `/`-separated). */
  unchecked: string[];
  /** Files unchecked in the tree. */
  uncheckedFiles: string[];
  /** Unchecks saved before `deselected` existed (anchored `folders`/`files`
   *  entries): these and anything under them keep their destination copies.
   *  An item drops out of this list once the user changes it in the tree. */
  kept: string[];
  skipHidden: boolean;
  maxSize: { on: boolean; val: number; unit: Unit };
  respectGitignore: boolean;
  caseInsensitive: ExcludeDto["caseInsensitive"];
  /** Kept as written: `exclude_junk` and an explicit `exclude_hidden = false`. */
  excludeJunk: boolean | null;
  hiddenExplicitOff: boolean;
}

const GLOB = /[*?[\]!]/;

export function normExt(v: string): string {
  return v.trim().replace(/^\*?\./, "").toLowerCase();
}

/** Normalise a source-relative path typed or picked by the user. */
export function normRel(v: string): string {
  return v.trim().replace(/\\/g, "/").replace(/^\/+|\/+$/g, "");
}

export function emptyDraft(): ExclDraft {
  return {
    presets: [],
    exts: [],
    rules: [],
    unchecked: [],
    uncheckedFiles: [],
    kept: [],
    skipHidden: false,
    maxSize: { on: false, val: 2, unit: "GB" },
    respectGitignore: false,
    caseInsensitive: null,
    excludeJunk: null,
    hiddenExplicitOff: false,
  };
}

export function newSourceDraft(): ExclDraft {
  return { ...emptyDraft(), presets: [...NEW_SOURCE_PRESETS] };
}

function take(list: string[], items: string[] | undefined): boolean {
  return (items ?? []).every((i) => list.includes(i));
}

export function fromDto(dto: ExcludeDto, deselected?: DeselectedDto): ExclDraft {
  const folders = [...dto.folders];
  const files = [...dto.files];
  const patterns = [...dto.patterns];
  const d = emptyDraft();
  for (const p of PRESETS) {
    if (!p.folders && !p.files && !p.patterns) continue;
    if (take(folders, p.folders) && take(files, p.files) && take(patterns, p.patterns)) {
      d.presets.push(p.id);
      for (const [list, items] of [[folders, p.folders], [files, p.files], [patterns, p.patterns]] as const) {
        for (const i of items ?? []) list.splice(list.indexOf(i), 1);
      }
    }
  }
  const once = (list: string[], v: string) => {
    if (v && !list.includes(v)) list.push(v);
  };
  for (const f of folders) {
    if (f.startsWith("/") && !GLOB.test(f) && normRel(f)) {
      once(d.unchecked, normRel(f));
      once(d.kept, normRel(f));
    } else d.rules.push({ kind: "folder", v: f });
  }
  for (const f of files) {
    if (f.startsWith("/") && !GLOB.test(f) && normRel(f)) {
      once(d.uncheckedFiles, normRel(f));
      once(d.kept, normRel(f));
    } else d.rules.push({ kind: "file", v: f });
  }
  for (const f of deselected?.folders ?? []) once(d.unchecked, normRel(f));
  for (const f of deselected?.files ?? []) once(d.uncheckedFiles, normRel(f));
  for (const p of patterns) {
    if (p.startsWith("/") && !GLOB.test(p)) d.rules.push({ kind: "path", v: normRel(p) });
    else d.rules.push({ kind: "glob", v: p });
  }
  d.exts = dto.extensions.map(normExt);
  if (dto.maxFileSize != null) {
    const gb = dto.maxFileSize % UNIT.GB === 0;
    d.maxSize = { on: true, unit: gb ? "GB" : "MB", val: dto.maxFileSize / (gb ? UNIT.GB : UNIT.MB) };
  }
  d.skipHidden = dto.excludeHidden === true;
  d.hiddenExplicitOff = dto.excludeHidden === false;
  d.respectGitignore = dto.respectGitignore === true;
  d.caseInsensitive = dto.caseInsensitive;
  d.excludeJunk = dto.excludeJunk;
  return d;
}

export function toDto(d: ExclDraft): ExcludeDto {
  const folders: string[] = [];
  const files: string[] = [];
  const patterns: string[] = [];
  const add = (list: string[], v: string) => {
    if (v && !list.includes(v)) list.push(v);
  };
  for (const id of d.presets) {
    const p = PRESETS.find((x) => x.id === id);
    if (!p) continue;
    p.folders?.forEach((v) => add(folders, v));
    p.files?.forEach((v) => add(files, v));
    p.patterns?.forEach((v) => add(patterns, v));
  }
  // Only unchecks saved before `deselected` existed stay here (see top).
  for (const u of d.unchecked) if (isKept(d, u)) add(folders, "/" + normRel(u));
  for (const u of d.uncheckedFiles) if (isKept(d, u)) add(files, "/" + normRel(u));
  for (const r of d.rules) {
    if (r.kind === "folder") add(folders, r.v);
    else if (r.kind === "file") add(files, r.v);
    else if (r.kind === "path") add(patterns, "/" + normRel(r.v));
    else add(patterns, r.v.trim());
  }
  return {
    folders,
    files,
    extensions: [...new Set(d.exts.map(normExt).filter(Boolean))],
    patterns,
    maxFileSize: d.maxSize.on ? Math.round(d.maxSize.val * UNIT[d.maxSize.unit]) : null,
    excludeHidden: d.skipHidden ? true : d.hiddenExplicitOff ? false : null,
    excludeJunk: d.excludeJunk,
    respectGitignore: d.respectGitignore ? true : null,
    caseInsensitive: d.caseInsensitive,
  };
}

const within = (p: string, dir: string): boolean => p === dir || p.startsWith(dir + "/");

/**
 * Move the tree's unchecks and the path rules to another root: `map` returns
 * the new source-relative path, or null to drop the entry. Used when a
 * source goes from one folder to several items (paths gain the folder's name
 * as their first segment) and back.
 */
export function rebase(d: ExclDraft, map: (rel: string) => string | null): void {
  const each = (v: string[]) => v.map(map).filter((x): x is string => !!x);
  d.unchecked = each(d.unchecked);
  d.uncheckedFiles = each(d.uncheckedFiles);
  d.kept = each(d.kept);
  d.rules = d.rules.flatMap((r) => {
    if (r.kind !== "path") return [r];
    const v = map(r.v);
    return v ? [{ ...r, v }] : [];
  });
}

/** An unchecked item whose destination copies are kept (saved before
 *  `deselected` existed, and not changed in the tree since). */
export function isKept(d: Pick<ExclDraft, "kept">, path: string): boolean {
  return d.kept.some((k) => within(normRel(path), k));
}

/** `[sources.deselected]`: the tree unchecks whose destination copies are
 *  trashed on the next run. */
export function toDeselected(d: ExclDraft): DeselectedDto {
  const out: DeselectedDto = { folders: [], files: [] };
  for (const [from, to] of [
    [d.unchecked, out.folders],
    [d.uncheckedFiles, out.files],
  ] as const) {
    for (const u of from) {
      const v = normRel(u);
      if (v && !isKept(d, v) && !to.includes(v)) to.push(v);
    }
  }
  return out;
}

/** The config text a rule compiles to (matches `RuleHits.text` in the preview). */
export function ruleText(r: Rule): string {
  return r.kind === "path" ? "/" + normRel(r.v) : r.v;
}

/** Number of active exclusion settings (the editor's tab badge). Items
 *  unchecked in the "What to back up" tree are summarised on General. */
export function exclCount(d: ExclDraft): number {
  return d.presets.length + d.exts.length + d.rules.length + (d.skipHidden ? 1 : 0) + (d.maxSize.on ? 1 : 0);
}

/**
 * Why a folder in the tree is excluded without being unchecked: a preset or
 * folder rule naming it, or the skip-hidden option. Mirrors what the engine
 * does for whole folders; the live preview shows the engine's exact answer.
 */
export function autoExcluded(d: ExclDraft, name: string, hidden: boolean, isDir = true): string {
  for (const id of d.presets) {
    const p = PRESETS.find((x) => x.id === id);
    if ((isDir ? p?.folders : p?.files)?.includes(name)) return p!.label;
  }
  const kind = isDir ? "folder" : "file";
  const rule = d.rules.find((r) => r.kind === kind && !r.v.includes("/") && r.v.replace(/\/$/, "") === name);
  if (rule) return rule.v;
  if (!isDir && d.exts.some((e) => name.toLowerCase().endsWith("." + e))) return "." + name.split(".").pop()!.toLowerCase();
  if (d.skipHidden && hidden) return "hidden";
  return "";
}
