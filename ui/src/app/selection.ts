// "What to back up": the tri-state tree over a folder source.
//
// The selection is stored as the items the user unchecked (folders in
// `ExclDraft.unchecked`, files in `ExclDraft.uncheckedFiles`, written to the
// config's `[sources.deselected]`, see ./exclusions.ts). An item is
//   unchecked – it, or a folder above it, is in those lists;
//   mixed     – something below it is in those lists;
//   checked   – otherwise (so new files in a checked folder are backed up).
// Children are loaded lazily one folder at a time, so every function takes a
// `Children` lookup that returns `undefined` for folders not loaded yet.
import type { SelectionDto, SourceView, TreeEntry } from "../services/types";

export type Tri = "checked" | "unchecked" | "mixed";

/** The part of the exclusion draft the tree edits. */
export interface Sel {
  unchecked: string[];
  uncheckedFiles: string[];
  /** Unchecks saved before `deselected` existed (copies kept at the
   *  destination); changing an item in the tree removes it from here. */
  kept?: string[];
}

export type Children = (dir: string) => TreeEntry[] | undefined;

export const TREE_DEPTH_MIN = 1;
export const TREE_DEPTH_MAX = 8;
export const TREE_DEPTH_DEFAULT = 2;

/** The tree depth setting, clamped to 1–8 (non-numbers fall back to 2). */
export function clampDepth(v: unknown): number {
  const n = Math.round(Number(v));
  if (!Number.isFinite(n)) return TREE_DEPTH_DEFAULT;
  return Math.min(TREE_DEPTH_MAX, Math.max(TREE_DEPTH_MIN, n));
}

const within = (p: string, dir: string): boolean => p === dir || p.startsWith(dir + "/");
export const parentOf = (p: string): string => {
  const i = p.lastIndexOf("/");
  return i < 0 ? "" : p.slice(0, i);
};
export const joinRel = (dir: string, name: string): string => (dir ? `${dir}/${name}` : name);
/** Depth of a path below the root: "a" is 1, "a/b" is 2. */
export const levelOf = (p: string): number => (p ? p.split("/").length : 0);

const off = (s: Sel): string[] => [...s.unchecked, ...s.uncheckedFiles];

function drop(s: Sel, pred: (u: string) => boolean): void {
  s.unchecked = s.unchecked.filter((u) => !pred(u));
  s.uncheckedFiles = s.uncheckedFiles.filter((u) => !pred(u));
}

/** The user changed `path` in the tree: it (and anything under it) now
 *  follows the tree's rule (copies trashed), not the old keep rule. */
function forgetKept(s: Sel, path: string): void {
  if (s.kept) s.kept = path ? s.kept.filter((k) => !within(k, path)) : [];
}

function put(s: Sel, path: string, isDir: boolean): void {
  const list = isDir ? s.unchecked : s.uncheckedFiles;
  if (!list.includes(path)) list.push(path);
}

/** State of one item; `""` is the source folder itself. */
export function triState(s: Sel, path: string): Tri {
  const o = off(s);
  if (path && o.some((u) => within(path, u))) return "unchecked";
  if (o.some((u) => (path ? u.startsWith(path + "/") : true))) return "mixed";
  return "checked";
}

/** Every top-level item is unchecked: nothing would be backed up. */
export function nothingSelected(s: Sel, children: Children): boolean {
  const top = children("");
  return !!top && top.length > 0 && top.every((c) => triState(s, c.name) === "unchecked");
}

/** The closest unchecked folder strictly above `path`. */
function uncheckedAncestor(s: Sel, path: string): string | undefined {
  return s.unchecked.filter((u) => u !== path && path.startsWith(u + "/")).sort((a, b) => b.length - a.length)[0];
}

/**
 * Check or uncheck an item (and everything below it).
 *
 * Checking an item inside an unchecked folder turns that folder's exclusion
 * into exclusions of its other children, level by level, so only the
 * branch down to the item comes back. That needs those folders' children;
 * they are loaded, since the item is visible. Returns `false` (and changes
 * nothing) if they are not.
 */
export function setChecked(s: Sel, children: Children, path: string, isDir: boolean, checked: boolean): boolean {
  if (!path) {
    if (!checked && !children("")) return false;
    forgetKept(s, "");
    // The root: select all / nothing at the top level.
    if (checked) {
      s.unchecked = [];
      s.uncheckedFiles = [];
      return true;
    }
    const top = children("");
    if (!top) return false;
    s.unchecked = [];
    s.uncheckedFiles = [];
    for (const c of top) put(s, c.name, c.isDir);
    return true;
  }
  if (!checked) {
    const covered = uncheckedAncestor(s, path) !== undefined;
    drop(s, (u) => within(u, path));
    if (!covered) {
      forgetKept(s, path);
      put(s, path, isDir);
    }
    collapse(s, children, parentOf(path));
    return true;
  }
  // Check: open up every unchecked folder above, outermost first.
  for (;;) {
    const anc = s.unchecked.filter((u) => path.startsWith(u + "/")).sort((a, b) => a.length - b.length)[0];
    if (anc === undefined) break;
    const chain: string[] = [];
    for (let d = parentOf(path); ; d = parentOf(d)) {
      chain.unshift(d);
      if (d === anc || !d) break;
    }
    if (chain.some((d) => children(d) === undefined)) return false;
    drop(s, (u) => u === anc);
    for (const dir of chain) {
      const seg = path.slice(dir ? dir.length + 1 : 0).split("/")[0]!;
      const next = joinRel(dir, seg);
      for (const c of children(dir)!) {
        const cp = joinRel(dir, c.name);
        if (cp !== next) put(s, cp, c.isDir);
      }
    }
  }
  drop(s, (u) => within(u, path));
  forgetKept(s, path);
  return true;
}

/** A folder whose loaded children are all unchecked becomes one unchecked
 *  folder (so files added to it later stay out, as the user expects). */
function collapse(s: Sel, children: Children, dir: string): void {
  while (dir) {
    const kids = children(dir);
    if (!kids?.length) return;
    const o = new Set(off(s));
    if (!kids.every((c) => o.has(joinRel(dir, c.name)))) return;
    drop(s, (u) => within(u, dir));
    forgetKept(s, dir);
    put(s, dir, true);
    dir = parentOf(dir);
  }
}

/** Editor summary of the current selection. */
export function draftSummary(s: Sel, children: Children): string {
  const o = off(s);
  if (!o.length) return "Whole folder";
  const top = children("");
  if (!top) return `${o.length} item${o.length === 1 ? "" : "s"} left out`;
  const sel = top.filter((c) => triState(s, c.name) !== "unchecked").length;
  const partly = top.some((c) => triState(s, c.name) === "mixed");
  return `${sel} of ${top.length} item${top.length === 1 ? "" : "s"}${partly ? " (some partly)" : ""}`;
}

/** Dashboard summary from the snapshot: "whole folder", "3 of 7 items",
 *  "single file", "4 items". */
export function sourceSummary(s: Pick<SourceView, "kind" | "selection"> & { paths?: string[] }): string {
  const n = s.paths?.length ?? 1;
  if (n < 2 && s.kind === "file") return "single file";
  const sel: SelectionDto = s.selection;
  if (!sel.unchecked) return n > 1 ? `${n} items, everything in them` : "whole folder";
  if (sel.topTotal != null && sel.topSelected != null)
    return `${sel.topSelected} of ${sel.topTotal} item${sel.topTotal === 1 ? "" : "s"}${sel.nested ? " (some partly)" : ""}`;
  return `${sel.unchecked} item${sel.unchecked === 1 ? "" : "s"} left out`;
}
