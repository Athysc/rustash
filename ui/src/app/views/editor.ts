// Source editor: General, Destinations, Exclusions with a live preview backed
// by the engine (mockup: viewEditor, edGeneral, edDests, edExcl).
import { baseName, bytes, esc, fmt } from "../../lib/format";
import { icon } from "../../ui/icons";
import { PRESETS, autoExcluded, exclCount, isKept, ruleText } from "../exclusions";
import { clampDepth, draftSummary, joinRel, levelOf, nothingSelected, parentOf, triState, type Children } from "../selection";
import {
  CLOUD,
  CLOUD_PREFIX,
  DEST,
  NATIVE,
  S,
  account,
  cloudPathError,
  draftItems,
  folderNameError,
  getSource,
  isMulti,
  joinLocalPath,
  provOn,
  signedIn,
  sources,
  splitCloudPath,
  ui,
  type Draft,
} from "../state";
import type { Kind, PathInfo } from "../../services/types";
import { destIcon, pill } from "./common";

export interface Validation {
  errors: string[];
  warnings: string[];
}

const isAbs = (p: string) => /^(\/|[A-Za-z]:[\\/]|\\\\)/.test(p.trim());
const norm = (p: string) => p.trim().replace(/[\\/]+$/, "").replace(/\\/g, "/");
const caseFold = () => S.info?.platform === "windows";
function within(inner: string, outer: string): boolean {
  let a = norm(inner);
  let b = norm(outer);
  if (caseFold()) {
    a = a.toLowerCase();
    b = b.toLowerCase();
  }
  return a === b || a.startsWith(b + "/");
}

const normCloud = (p: string) => p.trim().replace(/^\/+|\/+$/g, "").replace(/\/+/g, "/");

/**
 * Why this source may not use a destination folder that another source uses
 * (from the config) or that holds another source's marker (on disk), or null.
 * File sources may share a folder with each other (same file name: the last
 * run wins); a folder source's mirror shares with nothing.
 */
export function destConflict(d: Draft, kind: Kind, path: string, info?: PathInfo | null): { error?: string; warning?: string } | null {
  const same = (p: string) => (kind === "local" ? (caseFold() ? norm(p).toLowerCase() === norm(path).toLowerCase() : norm(p) === norm(path)) : normCloud(p) === normCloud(path));
  const where = kind === "local" ? path : `${DEST[kind].label}: ${normCloud(path)}`;
  for (const s of sources()) {
    if (s.id === d.id || !s.targets.some((t) => t.kind === kind && same(t.path))) continue;
    if (d.kind === "file" && s.kind === "file") continue;
    if (d.kind === "file")
      return { error: `${where} is the mirror of folder source “${s.name}”, whose runs would move this file to the trash. Choose another folder` };
    if (s.kind === "file")
      return { error: `${where} holds the single-file backup of “${s.name}”; mirroring a folder there would move it to the trash. Choose another folder` };
    return { warning: `${where} is also the destination of “${s.name}”: two folder mirrors cannot share a folder, and the second one asks before taking it over` };
  }
  if (!info?.hasMarker) return null;
  if (info.markerShared && d.kind === "folder")
    return { error: `${where} holds single-file backups shared by file sources; mirroring a folder there would move them to the trash. Choose another folder` };
  const owner = info.markerSource && info.markerSource !== d.id ? getSource(info.markerSource) : undefined;
  if (owner && d.kind === "file" && owner.kind === "folder")
    return { error: `${where} is the mirror of folder source “${owner.name}”, whose runs would move this file to the trash. Choose another folder` };
  if (owner && d.kind === "folder" && owner.kind === "file")
    return { error: `${where} holds the single-file backup of “${owner.name}”; mirroring a folder there would move it to the trash. Choose another folder` };
  return null;
}

const sortGrip = (list: string, i: number, what: string): string =>
  `<button class="grip" id="grip-${list}-${i}" data-grip="${i}" data-grip-list="${list}" data-tip="Drag to reorder (or focus and use ↑ ↓)" aria-label="Reorder ${esc(what)}: use the up and down arrow keys" aria-keyshortcuts="ArrowUp ArrowDown Home End">${icon("grip", 16)}</button>`;

/** Two items with the same name (they would be the same folder on the
 *  destinations), or one inside another; null when fine. */
function itemClash(items: string[]): string | null {
  const fold = (n: string) => (caseFold() ? n.toLowerCase() : n);
  for (let i = 0; i < items.length; i++) {
    const a = items[i]!;
    if (!baseName(a)) return `${a} has no name to use on the destinations`;
    for (const b of items.slice(0, i)) {
      if (fold(baseName(a)) === fold(baseName(b)))
        return `Two items are named “${baseName(a)}”: on the destinations each item keeps its own name. Back them up in separate sources`;
      if (within(a, b) || within(b, a)) return `${within(a, b) ? a : b} is inside ${within(a, b) ? b : a}: keep just one of them`;
    }
  }
  return null;
}

export function validate(d: Draft): Validation {
  const errors: string[] = [];
  const warnings: string[] = [];
  if (!d.name.trim()) errors.push("Give this source a name");
  else if (sources().some((s) => s.id !== d.id && s.name.toLowerCase() === d.name.trim().toLowerCase()))
    errors.push(`Another source is already called “${d.name.trim()}”`);
  const items = draftItems(d);
  const multi = items.length > 1;
  const noun = multi ? "items" : d.kind === "file" ? "file" : "folder";
  const clash = multi ? itemClash(items) : null;
  if (!items.length) errors.push("Choose a folder or a file to back up");
  else if (items.some((p) => !isAbs(p))) errors.push(multi ? "Every item must be a full path" : `The source ${noun} must be a full path`);
  else if (!multi && d.pathInfo?.exists && d.pathInfo.isDir !== (d.kind === "folder"))
    errors.push(d.kind === "file" ? "This is a folder: choose it with Folder…" : "This is a file: choose it with File…");
  else if (clash) errors.push(clash);
  else if (d.kind === "folder" && nothingSelected(d.ex, treeChildren))
    errors.push("Nothing is selected in “What to back up”: check at least one item");
  const locals = d.localOn ? d.locals : [];
  const clouds = NATIVE.filter((k) => provOn(k) && d.clouds[k].on);
  const active = locals.length + clouds.length;
  if (!active) errors.push(d.localOn ? "Add at least one local destination folder" : "Select at least one destination");
  for (const t of locals) {
    if (!isAbs(t.path)) errors.push(`Destination ${t.path} must be a full path`);
    else if (items.some((p) => within(t.path, p))) errors.push(`A destination folder cannot be inside the source ${multi ? "items" : "folder"}`);
    else if (items.some((p) => within(p, t.path))) errors.push(`The source ${noun} cannot be inside a destination folder`);
  }
  for (const k of clouds) {
    const e = cloudPathError(d.clouds[k].path);
    if (e) errors.push(`${DEST[k].label}: ${e}`);
  }
  if (d.localOn && d.newLocal?.name.trim()) errors.push("Add or cancel the new local folder you started");
  const seen = new Set<string>();
  for (const t of locals) {
    const k = caseFold() ? norm(t.path).toLowerCase() : norm(t.path);
    if (seen.has(k)) errors.push("The same destination folder is listed twice");
    seen.add(k);
  }
  if (multi) {
    const missing = items.filter((p, i) => (i === 0 ? d.pathInfo : d.moreInfo[p]) && !(i === 0 ? d.pathInfo : d.moreInfo[p])!.exists);
    for (const p of missing) warnings.push(`${p} does not exist right now; runs will stop safely until it does`);
  } else if (d.pathInfo && d.path && !d.pathInfo.exists) warnings.push(`The source ${noun} does not exist right now; runs will stop safely until it does`);
  const saved = getSource(d.id);
  if (saved && saved.paths.length > 1 !== multi && saved.targets.length)
    warnings.push(
      multi
        ? "With several items, each one is backed up into its own folder (or file) on the destinations. The next run moves the copies already there to the trash and copies everything again in the new layout"
        : "With one folder, its contents are backed up directly into the destination folders. The next run moves the copies already there to the trash and copies everything again in the new layout",
    );
  for (const t of locals) {
    const i = d.localInfo[t.path];
    if (d.kind === "folder" && i?.exists && !i.hasMarker && i.entries > 0 && !t.id) warnings.push(`${t.path} is not empty; the first run will ask before mirroring into it`);
  }
  const conflicts = [...locals.map((t) => destConflict(d, "local", t.path, d.localInfo[t.path])), ...clouds.map((k) => destConflict(d, k, d.clouds[k].path))];
  for (const c of conflicts) {
    if (c?.error) errors.push(c.error);
    if (c?.warning) warnings.push(c.warning);
  }
  for (const k of clouds) {
    if (!signedIn(k)) warnings.push(`${DEST[k].label} is not signed in: runs stop with “Needs sign-in” until you sign in on Accounts`);
    else if (account(k)?.state === "needs_reauth")
      warnings.push(k === "icloud" ? "iCloud Drive needs you to re-verify with a two-factor code (Accounts)" : `${DEST[k].label} needs you to sign in again (Accounts)`);
  }
  return { errors, warnings };
}

export function viewEditor(): string {
  const d = ui.draft!;
  const v = validate(d);
  const nDest = (d.localOn ? d.locals.length : 0) + NATIVE.filter((k) => provOn(k) && d.clouds[k].on).length;
  const tabs: [typeof ui.etab, string, string][] = [
    ["general", "General", ""],
    ["dests", "Destinations", `<span class="badge ${nDest ? "" : "err"}" id="tb-dests">${nDest}</span>`],
    ["excl", "Exclusions", `<span class="badge">${d.kind === "file" ? 0 : exclCount(d.ex)}</span>`],
  ];
  const body = { general: edGeneral, dests: edDests, excl: edExcl }[ui.etab](d);
  const orig = getSource(d.id);
  return `<div class="editor-wrap"><div class="page">
    <div class="crumbs"><button data-action="cancel-edit">Dashboard</button>${icon("chevR", 12)}<span>${ui.draftNew ? "New source" : esc(orig ? orig.name : d.name)}</span></div>
    <div class="page-head">
      <div><h1>${ui.draftNew ? "New source" : "Edit source"}</h1><p>A folder (or a single file) and where it should be mirrored to.</p></div>
      ${ui.draftNew ? "" : `<div class="actions"><button class="btn" data-action="dry" data-id="${esc(d.id)}">${icon("flask")} Dry run saved settings</button></div>`}
    </div>
    <div class="tabs" role="tablist" aria-label="Source settings">
      ${tabs.map(([k, l, b]) => `<button class="tab" role="tab" id="tab-${k}" aria-selected="${ui.etab === k}" aria-controls="tabpanel-${k}" tabindex="${ui.etab === k ? 0 : -1}" data-action="etab" data-tab="${k}">${l}${b}</button>`).join("")}
    </div>
    <div role="tabpanel" id="tabpanel-${ui.etab}" aria-labelledby="tab-${ui.etab}">${body}</div>
  </div>
  <div class="editor-foot" id="editor-foot" role="region" aria-label="Save source">${editorFoot(v)}</div></div>`;
}

export function editorFoot(v: Validation): string {
  const d = ui.draft!;
  let msg: string;
  if (v.errors.length) msg = `<div class="val err">${icon("alert", 15)} ${esc(v.errors[0])}${v.errors.length > 1 ? ` <span class="muted">(+${v.errors.length - 1} more)</span>` : ""}</div>`;
  else if (v.warnings.length) msg = `<div class="val warn">${icon("info", 15)} ${esc(v.warnings[0])}</div>`;
  else msg = `<div class="val ok">${icon("check", 15)} Ready to save</div>`;
  return `${msg}<div class="grow"></div>
    <button class="btn" data-action="cancel-edit">Cancel</button>
    <button class="btn primary" data-action="save-source" ${v.errors.length || d.saving ? 'disabled aria-disabled="true"' : ""}>${d.saving ? "Saving…" : ui.draftNew ? "Create source" : "Save changes"}</button>`;
}

/** Lookup of loaded tree levels for ../selection.ts. */
export const treeChildren: Children = (dir) => {
  const v = ui.tree.children.get(dir);
  return Array.isArray(v) ? v : undefined;
};

export const treeDepth = (): number => clampDepth(S.snap?.settings.sourceTreeDepth);

function edGeneral(d: Draft): string {
  const st = getSource(d.id)?.stats;
  const settings = S.snap!.settings;
  const multi = isMulti(d);
  const file = !multi && d.kind === "file";
  let hint = file ? "Just this file is copied to each destination; nothing else there is touched." : "The folder whose contents will be mirrored.";
  if (!multi && d.path && d.pathInfo) {
    if (!d.pathInfo.absolute) hint = "Use a full path, or Folder… / File…";
    else if (!d.pathInfo.exists) hint = `<span style="color:var(--warn)">This ${file ? "file" : "folder"} does not exist right now.</span>`;
    else if (file) hint = `Single file${st ? ` · ${bytes(st.bytes)} <span class="muted">· at the last run</span>` : ""}`;
    else hint = st ? `${fmt(st.files)} files · ${bytes(st.bytes)} <span class="muted">· at the last run</span>` : `Folder found · ${fmt(d.pathInfo.entries)}${d.pathInfo.entries >= 1000 ? "+" : ""} items at the top level`;
  }
  const trash = settings.deletionMode === "trash";
  const showTree = multi || (!file && !!d.path.trim() && !!d.pathInfo?.exists && d.pathInfo.isDir);
  const addRow = `<div class="row add-item" style="gap:6px;margin-top:6px">
          <span class="muted small">${multi ? "Add another:" : "Back up more in this source:"}</span>
          <button class="btn sm ghost" id="add-item-folder" data-action="add-item" data-kind="folder" data-tip="Add another folder to this source">${icon("plus", 13)} Folder…</button>
          <button class="btn sm ghost" id="add-item-file" data-action="add-item" data-kind="file" data-tip="Add a file to this source">${icon("plus", 13)} File…</button>
        </div>`;
  const picker = multi
    ? `<div class="list" id="item-list">${draftItems(d)
        .map((p, i, all) => {
          const info = i === 0 ? d.pathInfo : d.moreInfo[p];
          const isFile = info?.exists && !info.isDir;
          const note = info && !info.exists ? ` <span class="small" style="color:var(--warn)">missing</span>` : "";
          return `<div class="list-row sort-row" data-id="${i}">${all.length > 1 ? sortGrip("items", i, p) : ""}${icon(isFile ? "file" : "folder", 15)}<span class="grow ellipsis"><b>${esc(baseName(p))}</b> <span class="mono muted small" title="${esc(p)}">${esc(p)}</span>${note}</span>
            <button class="btn sm ghost icon" data-action="rm-item" data-i="${i}" aria-label="Remove ${esc(p)} from this source">${icon("x", 14)}</button></div>`;
        })
        .join("")}</div>
        ${addRow}
        <div class="hint" id="path-hint">Each item is backed up under its own name on the destinations: a folder as a subfolder, a file as a file. New files inside these folders are backed up too.</div>`
    : `<div class="input-group src-pick">
          <span class="input-addon small" id="f-kind" aria-live="polite">${file ? `${icon("file", 13)} File` : `${icon("folder", 13)} Folder`}</span>
          <input class="input mono" id="f-path" data-input="draft" data-path="path" value="${esc(d.path)}" placeholder="${S.info?.platform === "windows" ? "C:\\Users\\you\\Documents" : "/home/you/Documents"}" aria-describedby="f-kind path-hint">
          <button class="btn" id="pick-source-folder" data-action="pick-folder" data-for="source" data-tip="Back up a whole folder, or the parts of it you choose">${icon("folder")} Folder…</button>
          <button class="btn" id="pick-source-file" data-action="pick-file" data-tip="Back up one file">${icon("file")} File…</button>
        </div>
        <div class="hint" id="path-hint">${hint}</div>
        ${d.path.trim() ? addRow : ""}`;
  return `<div class="stack">
    <div class="card card-pad stack">
      <div class="field"><label for="f-name">Name</label>
        <input class="input" id="f-name" data-input="draft" data-path="name" value="${esc(d.name)}" placeholder="e.g. Documents" autocomplete="off">
        <div class="hint">Used on the command line: <code>rustash run --source "${esc(d.name || "Name")}"</code></div></div>
      <div class="field"><label for="${multi ? "add-item-folder" : "f-path"}">Back up</label>
        ${picker}
      </div>
      <div class="row"><label class="switch"><input type="checkbox" id="f-enabled" data-change="draft-bool" data-path="include" ${d.include ? "checked" : ""}><span></span></label>
        <label for="f-enabled"><b>Include in “Run all”</b><div class="muted small">Runs when you click Run all, or call <code>rustash run</code> without <code>--source</code>.</div></label></div>
    </div>
    ${showTree ? selectionCard(d) : ""}
    ${
      file
        ? `<div class="banner info">${icon("sync", 18)}<div class="grow"><b>How a single file is backed up</b>Each destination folder keeps an up-to-date copy of this file. Rustash only adds or updates that one file: other files and folders in the destination folder are never moved or deleted. Several single-file sources can share a destination folder (same file name: the last run wins), but not with a folder source. If the file goes missing here, the run stops and the copy on the destination is left as it is.</div></div>`
        : `<div class="banner info">${icon("sync", 18)}<div class="grow"><b>How mirroring works</b>Each destination becomes an exact copy of what you back up here. New and changed files are copied. ${
            trash
              ? `Files you delete here are moved to <code>.rustash/trash</code> on the destination (kept ${settings.trashRetentionDays} days).`
              : `Files you delete here are <b style="display:inline">deleted permanently</b> on the destination (Settings → Mirror behaviour).`
          }${settings.deletionLimit ? ` If a run would delete more than ${fmt(settings.maxDeleteCount)} files (or ${settings.maxDeletePercent}% of a destination), Rustash asks you once first.` : ""}</div></div>`
    }
  </div>`;
}

/** The "What to back up" card: tri-state tree over the source folder. */
function selectionCard(d: Draft): string {
  const depth = treeDepth();
  const all = [...d.ex.unchecked, ...d.ex.uncheckedFiles];
  const removed = all.filter((u) => !isKept(d.ex, u)).length;
  const kept = all.length - removed;
  const settings = S.snap!.settings;
  const gone =
    settings.deletionMode === "trash"
      ? `<b>moved to the trash on the destination</b> (<code>.rustash/trash</code>, kept ${settings.trashRetentionDays} days)`
      : `<b>deleted permanently on the destination</b> (Settings → Mirror behaviour)`;
  const root = triState(d.ex, "");
  return `<div class="card sel-card">
    <div class="card-head"><h3>What to back up</h3><span class="muted small" id="sel-summary">${esc(draftSummary(d.ex, treeChildren))}</span>
      <span class="grow"></span>
      <button class="link-btn small" data-action="tree-all" ${root === "checked" ? "disabled" : ""}>Select all</button>
      <button class="link-btn small" data-action="tree-none">Clear</button></div>
    <div class="tree sel-tree">${treeHTML(d, "")}</div>
    <div class="sel-foot muted small">
      <div>${icon("info", 12)} Checked folders are backed up with everything in them, including files added later. Showing ${depth} level${depth === 1 ? "" : "s"}; <button class="link-btn small" data-action="go" data-view="settings">change in Settings</button>.</div>
      ${removed ? `<div id="sel-remove-note">${icon("alert", 12)} Unchecked items are no longer backed up. Copies already backed up are ${gone} on the next run.${settings.deletionLimit ? ` If that is more than ${fmt(settings.maxDeleteCount)} files (or ${settings.maxDeletePercent}% of a destination), Rustash asks you once first.` : ""}</div>` : ""}
      ${kept ? `<div id="sel-kept-note">${icon("info", 12)} Items marked <i>copies kept</i> were unchecked in an earlier version of Rustash: their copies stay on the destination. Check and uncheck one again to have its copies removed too.</div>` : ""}
    </div>
  </div>`;
}

/** Stable DOM id for a tree item. */
export function treeItemId(path: string): string {
  let h = 0x811c9dc5;
  for (let i = 0; i < path.length; i++) h = Math.imul(h ^ path.charCodeAt(i), 0x01000193);
  return `ti-${(h >>> 0).toString(36)}-${path.length}`;
}

/** One folder level. `inherited`: the folder is left out by an exclusion rule, so all of it is. */
function treeHTML(d: Draft, dir: string, inherited = ""): string {
  const kids = ui.tree.children.get(dir);
  const level = levelOf(dir) + 1;
  const pad = `style="padding-left:${8 + (level - 1) * 18 + 22}px"`;
  const wrap = (inner: string) => (dir ? `<ul role="group">${inner}</ul>` : `<ul role="tree" aria-label="What to back up" aria-describedby="sel-summary">${inner}</ul>`);
  if (kids === undefined || kids === "loading") return wrap(`<li role="none"><div class="node muted small" ${pad}>Loading…</div></li>`);
  if (typeof kids === "string") return wrap(`<li role="none"><div class="node small" ${pad}><span style="color:var(--err)">${esc(kids)}</span></div></li>`);
  if (!kids.length) return dir ? "" : wrap(`<li role="none"><div class="node muted small" ${pad}>This folder is empty.</div></li>`);
  const focus = treeFocus();
  const items = kids
    .map((n, i) => {
      const path = joinRel(dir, n.name);
      const auto = inherited || autoExcluded(d.ex, n.name, n.hidden, n.isDir);
      const st = auto ? "unchecked" : triState(d.ex, path);
      const open = n.expandable && ui.tree.open.has(path);
      const aria = st === "mixed" ? "mixed" : String(st === "checked");
      const label = n.isDir ? (n.depthLimited ? `${n.name}, folder, contents not shown` : `${n.name}, folder`) : n.name;
      return `<li role="treeitem" id="${treeItemId(path)}" data-tpath="${esc(path)}" data-dir="${n.isDir}" ${n.expandable ? `aria-expanded="${open}"` : ""}
        aria-checked="${aria}" aria-level="${level}" aria-setsize="${kids.length}" aria-posinset="${i + 1}" aria-label="${esc(label)}"
        ${auto ? 'aria-disabled="true"' : ""} tabindex="${path === focus ? 0 : -1}" data-open="${open}">
      <div class="node ${st === "unchecked" ? "off" : ""}" style="padding-left:${8 + (level - 1) * 18}px">
        <span class="twisty ${n.expandable ? "" : "leaf"}" ${n.expandable ? `data-action="tree-twisty" data-path="${esc(path)}"` : ""} aria-hidden="true">${icon("chevR", 12)}</span>
        <span class="tcheck ${st}" ${auto ? "" : `data-action="tree-check" data-path="${esc(path)}"`} aria-hidden="true">${st === "checked" ? icon("check", 11) : st === "mixed" ? "<i></i>" : ""}</span>
        <span class="tname" ${auto ? "" : `data-action="tree-check" data-path="${esc(path)}"`}>${icon(n.isDir ? "folder" : "file", 14)}<span class="nm">${esc(n.name)}</span></span>
        ${n.isDir ? "" : `<span class="muted small tsize">${bytes(n.size)}</span>`}
        ${!auto && st === "unchecked" && isKept(d.ex, path) && (d.ex.unchecked.includes(path) || d.ex.uncheckedFiles.includes(path)) ? `<span class="pill plain kept" data-tip="Unchecked in an earlier version of Rustash: copies already on a destination are kept there">copies kept</span>` : ""}
        ${n.depthLimited ? `<span class="muted small tdeep" data-tip="Raise “Source tree depth” in Settings to choose inside it">contents not shown — raise depth in Settings</span>` : ""}
        ${auto && !inherited ? `<span class="pill plain auto" data-tip="Left out by ${auto === "hidden" ? "the skip-hidden option" : "an exclusion (Exclusions tab)"}">${esc(auto)}</span>` : ""}
      </div>
      ${open ? treeHTML(d, path, auto) : ""}
    </li>`;
    })
    .join("");
  return wrap(items);
}

/** The item that takes Tab focus (roving tabindex): the last focused one
 *  while it is shown, else the first top-level item. */
export function treeFocus(): string {
  const f = ui.tree.focus;
  if (f) {
    const dir = parentOf(f);
    let shown = !!treeChildren(dir)?.some((k) => joinRel(dir, k.name) === f);
    for (let p = dir; shown && p; p = parentOf(p)) if (!ui.tree.open.has(p)) shown = false;
    if (shown) return f;
  }
  return treeChildren("")?.[0]?.name ?? "";
}

/** Under the cloud folder fields: the full path, or what is wrong with it. */
export function cloudHint(k: (typeof CLOUD)[number], path: string): string {
  const err = cloudPathError(path);
  if (err) return `<span style="color:var(--err)">${esc(err)}</span>`;
  const full = `${CLOUD_PREFIX[k]} ${path.trim().replace(/\\/g, "/").split("/").join(" / ")}`;
  return `Backs up to <span class="mono">${esc(full)}</span>. Missing folders are created on the first run.`;
}

/** "New folder in…": the picked parent and the new folder's name. */
export function newLocalHint(n: { parent: string; name: string }): string {
  const err = n.name.trim() ? folderNameError(n.name) : null;
  if (err) return `<span style="color:var(--err)">${esc(err)}</span>`;
  if (!n.name.trim()) return "Type the new folder's name, then press Enter or Add.";
  return `Adds <span class="mono">${esc(joinLocalPath(n.parent, n.name))}</span>. It is created on the first run if it does not exist yet.`;
}

function newLocalRow(n: { parent: string; name: string }): string {
  return `<div class="new-local" role="group" aria-labelledby="new-local-lbl">
    <div class="label small" id="new-local-lbl">New folder in</div>
    <div class="row">
      ${icon("folder", 15)}<span class="mono ellipsis new-local-parent" title="${esc(n.parent)}">${esc(n.parent)}</span>
      <input class="input sm mono grow" id="new-local-name" data-input="new-local" data-key="new-local" value="${esc(n.name)}" placeholder="New folder name" aria-label="New folder name" aria-describedby="new-local-hint" spellcheck="false">
      <button class="btn sm primary" id="new-local-add" data-action="new-local-add" ${n.name.trim() && !folderNameError(n.name) ? "" : "disabled"}>Add</button>
      <button class="btn sm ghost" data-action="new-local-cancel">Cancel</button>
    </div>
    <div class="hint" id="new-local-hint" aria-live="polite">${newLocalHint(n)}</div>
  </div>`;
}

function edDests(d: Draft): string {
  const localCard = () => {
    const on = d.localOn;
    const body = on
      ? `<div class="stack-sm">
        <div class="label">Destination folders <span class="muted small" style="font-weight:400">(each one receives ${d.kind === "file" ? "a copy of the file; file backups may share a folder" : "a full mirror"})</span></div>
        <div class="list">${
          d.locals.length
            ? d.locals
                .map((t, i) => {
                  const inf = d.localInfo[t.path];
                  const note = !inf
                    ? ""
                    : !inf.absolute
                      ? '<span class="small" style="color:var(--err)">not a full path</span>'
                      : !inf.exists
                        ? '<span class="muted small">will be created</span>'
                        : inf.hasMarker
                          ? inf.markerShared
                            ? '<span class="muted small" data-tip="Single-file backups share this folder; each adds or updates only its own file">shared by file backups</span>'
                            : '<span class="muted small">Rustash backup folder</span>'
                          : inf.entries && d.kind === "file"
                            ? '<span class="muted small" data-tip="A single-file backup adds or updates only its own file here; nothing else is touched">has other items (left alone)</span>'
                          : inf.entries
                            ? '<span class="small" style="color:var(--warn)" data-tip="The first run asks before mirroring into a folder Rustash did not create">not empty</span>'
                            : '<span class="muted small">empty folder</span>';
                  return `<div class="list-row sort-row" data-id="${i}">${d.locals.length > 1 ? sortGrip("locals", i, t.path) : ""}${icon("hdd", 15)}<span class="mono grow ellipsis" title="${esc(t.path)}">${esc(t.path)}</span>${note}
            <button class="btn sm ghost" id="chg-local-${i}" data-action="pick-folder" data-for="local-change" data-i="${i}" data-tip="Pick a different folder for this destination" aria-label="Change ${esc(t.path)}">Change…</button>
            <button class="btn sm ghost icon" data-action="rm-local" data-i="${i}" aria-label="Remove ${esc(t.path)}">${icon("x", 14)}</button></div>`;
                })
                .join("")
            : '<div class="list-empty">No folders yet. Add at least one.</div>'
        }</div>
        ${d.newLocal ? newLocalRow(d.newLocal) : ""}
        <div class="row">
          <button class="btn sm" data-action="pick-folder" data-for="local">${icon("plus", 14)} Add folder…</button>
          <button class="btn sm" id="new-local-pick" data-action="pick-folder" data-for="local-parent" data-tip="Pick the folder to put it in, then name the new folder; it is created on the first run">${icon("folder", 14)} New folder in…</button>
          <input class="input sm mono grow" id="local-input" data-key="local" placeholder="or type a full path and press Enter" aria-label="Destination folder path">
        </div>
      </div>`
      : "";
    return `<div class="card dest-card ${on ? "on" : ""}">
      <div class="dc-head" role="switch" tabindex="0" aria-checked="${on}" id="dc-local" data-action="toggle-local">
        <span class="switch" aria-hidden="true"><input type="checkbox" tabindex="-1" ${on ? "checked" : ""}><span></span></span>
        ${destIcon("local", { lg: true, tip: false })}
        <div class="grow"><div class="t">${DEST.local.label}</div><div class="d">${DEST.local.desc}</div></div>
      </div>
      ${body ? `<div class="dc-body">${body}</div>` : ""}
    </div>`;
  };
  const cloudCard = (k: (typeof CLOUD)[number]) => {
    const c = d.clouds[k];
    const a = account(k);
    const ok = signedIn(k);
    const usable = ok || c.on;
    const status = !a
      ? ""
      : a.state === "signed_in"
        ? `<span class="muted small ellipsis" style="max-width:220px">${esc(a.account ?? "")}</span>`
        : a.state === "needs_reauth"
          ? pill("err", k === "icloud" ? "Re-verify needed" : "Sign in again")
          : a.configured
            ? pill("", "Not signed in")
            : pill("warn", "Not in this build");
    const parts = splitCloudPath(c.path);
    const body = c.on
      ? `<div class="cloud-dest"><div class="cloud-folder">
        <div class="field">
          <label for="cloud-${k}-parent">Parent folder <span class="muted small" style="font-weight:400">(optional)</span></label>
          <div class="input-group"><span class="input-addon mono small">${esc(CLOUD_PREFIX[k])}</span>
            <input class="input mono" id="cloud-${k}-parent" data-input="cloud-part" data-k="${k}" value="${esc(parts.parent)}" placeholder="${k === "onedrive" ? "top level" : "Rustash"}" aria-describedby="cloud-${k}-hint"></div>
        </div>
        <div class="field">
          <label for="cloud-${k}">New folder</label>
          <input class="input mono" id="cloud-${k}" data-input="cloud-part" data-k="${k}" value="${esc(parts.name)}" placeholder="Documents" aria-describedby="cloud-${k}-hint">
        </div>
      </div>
      <div class="hint" id="cloud-${k}-hint">${cloudHint(k, c.path)}</div>
        <div class="hint">${
          k === "onedrive"
            ? "Inside the Rustash app folder. Rustash cannot see the rest of your OneDrive."
            : k === "icloud"
              ? "iCloud keeps no checksums, so changes are found by size and modification time. Large first uploads are slow."
              : "Rustash only sees the files it created in My Drive."
        }</div></div>
        ${ok ? "" : `<div class="banner warn small" style="margin-top:8px">${icon("alert", 14)}<div class="grow">Not signed in to ${DEST[k].label}. <button class="link-btn" data-action="go" data-view="accounts">Sign in on Accounts</button></div></div>`}
      </div>`
      : "";
    const tip = usable ? "" : a && !a.configured ? (a.notConfiguredReason ?? "") : `Sign in to ${DEST[k].label} on the Accounts screen first`;
    return `<div class="card dest-card ${c.on ? "on" : ""}" style="${usable ? "" : "opacity:.72"}">
      <div class="dc-head" role="switch" tabindex="${usable ? 0 : -1}" aria-checked="${c.on}" ${usable ? "" : 'aria-disabled="true"'} id="dc-${k}" ${usable ? `data-action="toggle-cloud" data-k="${k}"` : ""} ${tip ? `data-tip="${esc(tip)}"` : ""}>
        <span class="switch" aria-hidden="true"><input type="checkbox" tabindex="-1" ${c.on ? "checked" : ""} ${usable ? "" : "disabled"}><span></span></span>
        ${destIcon(k, { lg: true, tip: false })}
        <div class="grow"><div class="t">${DEST[k].label}</div><div class="d">${DEST[k].desc}</div></div>
        ${status}
        ${!ok && a?.configured ? `<button class="btn sm" data-action="go" data-view="accounts">Sign in…</button>` : ""}
      </div>
      ${body ? `<div class="dc-body">${body}</div>` : ""}
    </div>`;
  };
  const nDest = (d.localOn ? d.locals.length : 0) + NATIVE.filter((k) => provOn(k) && d.clouds[k].on).length;
  const hidden = CLOUD.filter((k) => d.clouds[k].on && !provOn(k));
  const anyCloud = CLOUD.some(provOn);
  return `<div class="stack">
    <p class="muted" style="margin:0">Every source needs <b>at least one</b> destination: local folders, external drives, mounted network shares, iCloud Drive, Google Drive or OneDrive. Each destination receives a full mirror.</p>
    ${nDest ? "" : `<div class="banner err">${icon("alert", 16)}<div class="grow"><b>No destinations selected</b>Pick at least one place to mirror this folder to. Saving is disabled until you do.</div></div>`}
    ${localCard()}
    ${CLOUD.filter(provOn).map(cloudCard).join("")}
    ${hidden.length ? `<p class="muted small" style="margin:0">${icon("info", 13)} This source also has ${hidden.map((k) => DEST[k].label).join(" and ")} turned on. ${hidden.length > 1 ? "Those providers are" : "That provider is"} disabled in Settings, so ${hidden.length > 1 ? "they are" : "it is"} kept but skipped.</p>` : ""}
    ${anyCloud ? "" : `<p class="muted small" style="margin:0">${icon("info", 13)} Cloud providers are turned off. <button class="link-btn" data-action="go" data-view="settings">Enable them in Settings</button></p>`}
  </div>`;
}

export function previewPanel(): string {
  const d = ui.draft!;
  const p = ui.preview;
  const r = p.report;
  const head = `<div class="card-head"><h3>${icon("eye", 15)} Preview</h3><span class="muted small">${p.loading ? "scanning…" : r ? "live, from the real folder" : ""}</span>
      <button class="btn sm ghost icon" style="margin-left:auto" data-action="rescan" data-tip="Rescan source" aria-label="Rescan">${icon("refresh", 14)}</button></div>`;
  if (!d.path.trim()) return `<div class="card">${head}<div class="list-empty" style="padding:24px">Choose a source folder to see what will be included.</div></div>`;
  const unchecked = d.ex.unchecked.length + d.ex.uncheckedFiles.length;
  if (p.error && !r) return `<div class="card">${head}<div class="list-empty" style="padding:24px;color:var(--err)">${esc(p.error)}</div></div>`;
  if (!r) return `<div class="card">${head}<div style="padding:24px"><div class="progress indet"><div></div></div></div></div>`;
  if (r.root_state !== "ok")
    return `<div class="card">${head}<div class="list-empty" style="padding:24px;color:var(--warn)">${esc({ missing: "The source folder does not exist.", not_a_directory: "The source is not a folder.", unreadable: "The source folder cannot be read." }[r.root_state] ?? "")}</div></div>`;
  const total = r.included_files + r.excluded;
  const ratio = total ? (r.included_files / total) * 100 : 100;
  const list = r.entries.filter((e) => ui.pvFilter === "all" || (ui.pvFilter === "inc" ? e.status === "included" : e.status !== "included"));
  const shownNote = r.entries.length < r.included_files + r.excluded + r.skipped ? `<div class="muted small" style="padding:8px 14px">Showing the first ${fmt(list.length)} entries.</div>` : "";
  return `<div class="card" style="${p.loading ? "opacity:.75" : ""}">
    ${head}
    ${p.error ? `<div class="banner err" style="margin:10px 14px 0">${icon("alert", 14)}<div class="grow">${esc(p.error)}</div></div>` : ""}
    <div class="counts">
      <div><div class="v" style="color:var(--ok)">${fmt(r.included_files)}</div><div class="k">files included · ${bytes(r.included_bytes)}</div></div>
      <div><div class="v" style="color:var(--err)">${fmt(r.excluded)}</div><div class="k">files and folders excluded${r.skipped ? ` · ${fmt(r.skipped)} skipped` : ""}</div></div>
    </div>
    <div class="ratio"><div style="width:${ratio}%"></div></div>
    ${unchecked ? `<div class="muted small" style="padding:8px 14px 0">${icon("info", 12)} Includes the ${fmt(unchecked)} item${unchecked === 1 ? "" : "s"} unchecked in “What to back up” (General).</div>` : ""}
    <div style="padding:10px 14px 6px"><div class="seg">
      ${(
        [
          ["all", "All"],
          ["inc", "Included"],
          ["exc", "Excluded"],
        ] as const
      )
        .map(([k, l]) => `<button data-action="pv-filter" data-v="${k}" aria-pressed="${ui.pvFilter === k}">${l}</button>`)
        .join("")}
    </div></div>
    <div class="pv-list">${
      list
        .map(
          (e) => `<div class="pv-row ${e.status === "included" ? "inc" : "exc"}">
      <span class="mk">${icon(e.status === "included" ? "check" : "x", 11)}</span>
      <div style="min-width:0"><div class="p">${esc(e.path)}${e.is_dir ? "/" : ""}</div>
      <div class="r">${e.status === "included" ? bytes(e.size) : esc(e.reason ?? "")}</div></div>
    </div>`,
        )
        .join("") || '<div class="list-empty">Nothing here</div>'
    }</div>
    ${shownNote}
  </div>`;
}

function edExcl(d: Draft): string {
  if (d.kind === "file")
    return `<div class="card card-pad"><h3>No exclusions for a single file</h3><p class="muted small" style="margin:0">This source backs up just <span class="mono">${esc(d.path.trim() || "the chosen file")}</span>, so there is nothing to leave out. To back up part of a folder, choose the folder with <b>Folder…</b> on the General tab and uncheck what you do not need.</p></div>`;
  const ex = d.ex;
  const hits = new Map((ui.preview.report?.rules ?? []).filter((r) => !r.from_defaults).map((r) => [`${r.field}:${r.text}`, r]));
  const ruleHit = (kind: string, text: string) => {
    const field = kind === "folder" ? "folders" : kind === "file" ? "files" : "patterns";
    const h = hits.get(`${field}:${text}`);
    if (!h) return "";
    return h.hits
      ? `<span class="muted small">${fmt(h.hits)} hit${h.hits === 1 ? "" : "s"}</span>`
      : `<span class="small" style="color:var(--warn)" data-tip="${esc(h.warning ?? "")}">0 hits</span>`;
  };
  const defaults = S.snap!.defaultsExclude;
  const defaultsNote = defaults.patterns.length + defaults.folders.length + defaults.files.length + defaults.extensions.length;
  return `<div class="excl-layout">
    <div class="stack">
      <div class="card card-pad">
        <h3>Quick presets</h3><p class="muted small" style="margin:0 0 10px">Common junk most people never want backed up.</p>
        <div class="chips">${PRESETS.map((p) => `<button class="chip" id="preset-${p.id}" data-action="toggle-preset" data-v="${p.id}" aria-pressed="${ex.presets.includes(p.id)}">${ex.presets.includes(p.id) ? icon("check", 13) : icon("plus", 13)} ${esc(p.label)}</button>`).join("")}</div>
      </div>

      <div class="card card-pad">
        <h3>File types</h3><p class="muted small" style="margin:0 0 10px">Type an extension and press <kbd>Enter</kbd>. Leading <code>*.</code> or <code>.</code> is optional.</p>
        <div class="tag-input" data-action="focus-tag">
          ${ex.exts.map((e, i) => `<span class="chip">.${esc(e)}<button class="x" data-action="rm-ext" data-i="${i}" aria-label="Remove .${esc(e)}">${icon("x", 12)}</button></span>`).join("")}
          <input id="ext-input" data-key="ext" placeholder="${ex.exts.length ? "add more…" : "e.g. iso, log, mkv"}" aria-label="Add file extension">
        </div>
        <div class="row wrap" style="margin-top:8px"><span class="muted small">Suggestions:</span>
          ${["iso", "log", "mkv", "vmdk", "part", "crdownload"]
            .filter((x) => !ex.exts.includes(x))
            .map((x) => `<button class="link-btn small" data-action="add-ext" data-v="${x}">.${x}</button>`)
            .join(" ")}</div>
      </div>

      <div class="card card-pad">
        <h3>Specific files, folders &amp; patterns</h3>
        <p class="muted small" style="margin:0 0 10px">Paths are relative to the source folder. Globs use gitignore syntax: <code>*</code>, <code>**</code>, <code>?</code>, and <code>!</code> to re-include — e.g. <code>**/*.bak</code>, <code>Videos/raw/**</code>.</p>
        <div class="row" style="margin-bottom:10px">
          <div class="seg">${(
            [
              ["path", "Path"],
              ["glob", "Glob"],
            ] as const
          )
            .map(([k, l]) => `<button data-action="rule-kind" data-v="${k}" aria-pressed="${ui.ruleKind === k}">${l}</button>`)
            .join("")}</div>
          <input class="input mono grow" id="rule-input" data-key="rule" placeholder="${ui.ruleKind === "path" ? "Archive/Old Scans" : "**/*.bak"}" aria-label="New exclusion ${ui.ruleKind}">
          ${ui.ruleKind === "path" ? `<button class="btn" data-action="pick-folder" data-for="rule" data-tip="Pick a folder inside the source">${icon("folder")}</button>` : ""}
          <button class="btn" data-action="add-rule">Add</button>
        </div>
        <div class="list">${
          ex.rules.length
            ? ex.rules
                .map(
                  (r, i) => `<div class="list-row"><span class="kind ${r.kind === "glob" ? "glob" : "path"}">${r.kind}</span><span class="mono grow ellipsis">${esc(r.v)}</span>
          ${ruleHit(r.kind, ruleText(r))}
          <button class="btn sm ghost icon" data-action="rm-rule" data-i="${i}" aria-label="Remove ${esc(r.v)}">${icon("x", 14)}</button></div>`,
                )
                .join("")
            : '<div class="list-empty">No custom rules.</div>'
        }</div>
        ${defaultsNote ? `<p class="muted small" style="margin:8px 0 0">${icon("info", 12)} Global defaults from <code>[defaults.exclude]</code> also apply (${esc([...defaults.patterns, ...defaults.folders, ...defaults.files, ...defaults.extensions.map((e) => "*." + e)].join(", "))}).</p>` : ""}
      </div>

      <div class="card">
        <div class="set-row"><div class="txt"><div class="t">Skip hidden files and folders</div><div class="d">Names starting with a dot, plus files flagged hidden on Windows.</div></div>
          <label class="switch"><input type="checkbox" id="x-hidden" data-change="draft-bool" data-path="ex.skipHidden" ${ex.skipHidden ? "checked" : ""} aria-label="Skip hidden files"><span></span></label></div>
      </div>

      <details class="disclosure" ${ex.maxSize.on || ex.respectGitignore || ex.caseInsensitive ? "open" : ""}>
        <summary>${icon("chevR", 14, "chev")} Advanced <span class="muted">— file size limit, .gitignore files, case matching</span></summary>
        <div class="disc-body" style="padding:0">
          <div class="set-row"><div class="txt"><div class="t">Skip files larger than</div><div class="d">Handy for VM images and raw video.</div></div>
            <input class="input w-num" type="number" min="0.1" step="any" id="x-maxval" data-change="draft-num" data-path="ex.maxSize.val" value="${ex.maxSize.val}" ${ex.maxSize.on ? "" : "disabled"} aria-label="Max size">
            <select class="select" style="width:74px" data-change="draft-val" data-path="ex.maxSize.unit" ${ex.maxSize.on ? "" : "disabled"} aria-label="Unit">${(["MB", "GB"] as const).map((u) => `<option ${ex.maxSize.unit === u ? "selected" : ""}>${u}</option>`).join("")}</select>
            <label class="switch"><input type="checkbox" id="x-max" data-change="draft-bool" data-path="ex.maxSize.on" ${ex.maxSize.on ? "checked" : ""} aria-label="Enable size limit"><span></span></label></div>
          <div class="set-row"><div class="txt"><div class="t">Respect <code>.gitignore</code> files</div><div class="d">Leave out what the <code>.gitignore</code> files inside the source ignore.</div></div>
            <label class="switch"><input type="checkbox" data-change="draft-bool" data-path="ex.respectGitignore" ${ex.respectGitignore ? "checked" : ""} aria-label="Respect .gitignore files"><span></span></label></div>
          <div class="set-row"><div class="txt"><div class="t">Case-insensitive matching</div><div class="d">Automatic: on for Windows, off for Linux.</div></div>
            <select class="select" style="width:150px" data-change="draft-val" data-path="ex.caseInsensitive" aria-label="Case matching">${(
              [
                ["", "Automatic"],
                ["insensitive", "Ignore case"],
                ["sensitive", "Match case"],
              ] as const
            )
              .map(([k, l]) => `<option value="${k}" ${(ex.caseInsensitive ?? "") === k || (k === "" && ex.caseInsensitive === "auto") ? "selected" : ""}>${l}</option>`)
              .join("")}</select></div>
        </div>
      </details>
    </div>
    <div class="preview-panel" id="preview-panel">${previewPanel()}</div>
  </div>`;
}
