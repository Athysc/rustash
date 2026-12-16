// Source editor: General, Destinations, Exclusions with a live preview backed
// by the engine (mockup: viewEditor, edGeneral, edDests, edExcl).
import { bytes, esc, fmt } from "../../lib/format";
import { icon } from "../../ui/icons";
import { PRESETS, autoExcluded, exclCount, ruleText } from "../exclusions";
import {
  CLOUD,
  CLOUD_PREFIX,
  DEST,
  NATIVE,
  S,
  account,
  cloudPathError,
  folderNameError,
  getSource,
  joinLocalPath,
  provOn,
  signedIn,
  sources,
  splitCloudPath,
  ui,
  type Draft,
} from "../state";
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

export function validate(d: Draft): Validation {
  const errors: string[] = [];
  const warnings: string[] = [];
  if (!d.name.trim()) errors.push("Give this source a name");
  else if (sources().some((s) => s.id !== d.id && s.name.toLowerCase() === d.name.trim().toLowerCase()))
    errors.push(`Another source is already called “${d.name.trim()}”`);
  if (!d.path.trim()) errors.push("Choose a source folder");
  else if (!isAbs(d.path)) errors.push("The source folder must be a full path");
  const locals = d.localOn ? d.locals : [];
  const clouds = NATIVE.filter((k) => provOn(k) && d.clouds[k].on);
  const active = locals.length + clouds.length;
  if (!active) errors.push(d.localOn ? "Add at least one local destination folder" : "Select at least one destination");
  for (const t of locals) {
    if (!isAbs(t.path)) errors.push(`Destination ${t.path} must be a full path`);
    else if (d.path && within(t.path, d.path)) errors.push("A destination folder cannot be inside the source folder");
    else if (d.path && within(d.path, t.path)) errors.push("The source folder cannot be inside a destination folder");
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
  if (d.pathInfo && d.path && !d.pathInfo.exists) warnings.push("The source folder does not exist right now; runs will stop safely until it does");
  for (const t of locals) {
    const i = d.localInfo[t.path];
    if (i?.exists && !i.hasMarker && i.entries > 0 && !t.id) warnings.push(`${t.path} is not empty; the first run will ask before mirroring into it`);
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
    ["excl", "Exclusions", `<span class="badge">${exclCount(d.ex)}</span>`],
  ];
  const body = { general: edGeneral, dests: edDests, excl: edExcl }[ui.etab](d);
  const orig = getSource(d.id);
  return `<div class="editor-wrap"><div class="page">
    <div class="crumbs"><button data-action="cancel-edit">Dashboard</button>${icon("chevR", 12)}<span>${ui.draftNew ? "New source" : esc(orig ? orig.name : d.name)}</span></div>
    <div class="page-head">
      <div><h1>${ui.draftNew ? "New source" : "Edit source"}</h1><p>A source folder and where it should be mirrored to.</p></div>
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

function edGeneral(d: Draft): string {
  const st = getSource(d.id)?.stats;
  const settings = S.snap!.settings;
  let hint = "The folder whose contents will be mirrored.";
  if (d.path && d.pathInfo) {
    if (!d.pathInfo.absolute) hint = "Use a full path, or Browse…";
    else if (!d.pathInfo.exists) hint = `<span style="color:var(--warn)">This folder does not exist right now.</span>`;
    else if (!d.pathInfo.isDir) hint = `<span style="color:var(--err)">This is a file, not a folder.</span>`;
    else hint = st ? `${fmt(st.files)} files · ${bytes(st.bytes)} <span class="muted">· at the last run</span>` : `Folder found · ${fmt(d.pathInfo.entries)}${d.pathInfo.entries >= 1000 ? "+" : ""} items at the top level`;
  }
  const trash = settings.deletionMode === "trash";
  return `<div class="stack">
    <div class="card card-pad stack">
      <div class="field"><label for="f-name">Name</label>
        <input class="input" id="f-name" data-input="draft" data-path="name" value="${esc(d.name)}" placeholder="e.g. Documents" autocomplete="off">
        <div class="hint">Used on the command line: <code>rustash run --source "${esc(d.name || "Name")}"</code></div></div>
      <div class="field"><label for="f-path">Source folder</label>
        <div class="input-group">
          <input class="input mono" id="f-path" data-input="draft" data-path="path" value="${esc(d.path)}" placeholder="${S.info?.platform === "windows" ? "C:\\Users\\you\\Documents" : "/home/you/Documents"}">
          <button class="btn" data-action="pick-folder" data-for="source">${icon("folder")} Browse…</button>
        </div>
        <div class="hint" id="path-hint">${hint}</div>
      </div>
      <div class="row"><label class="switch"><input type="checkbox" id="f-enabled" data-change="draft-bool" data-path="include" ${d.include ? "checked" : ""}><span></span></label>
        <label for="f-enabled"><b>Include in “Run all”</b><div class="muted small">Runs when you click Run all, or call <code>rustash run</code> without <code>--source</code>.</div></label></div>
    </div>
    <div class="banner info">${icon("sync", 18)}<div class="grow"><b>How mirroring works</b>Each destination becomes an exact copy of this folder. New and changed files are copied. ${
      trash
        ? `Files you delete here are moved to <code>.rustash/trash</code> on the destination (kept ${settings.trashRetentionDays} days).`
        : `Files you delete here are <b style="display:inline">deleted permanently</b> on the destination (Settings → Mirror behaviour).`
    } If a run would delete more than ${fmt(settings.maxDeleteCount)} files (or ${settings.maxDeletePercent}% of a destination), Rustash asks you once first.</div></div>
  </div>`;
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
        <div class="label">Destination folders <span class="muted small" style="font-weight:400">(each one receives a full mirror)</span></div>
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
                          ? '<span class="muted small">Rustash backup folder</span>'
                          : inf.entries
                            ? '<span class="small" style="color:var(--warn)" data-tip="The first run asks before mirroring into a folder Rustash did not create">not empty</span>'
                            : '<span class="muted small">empty folder</span>';
                  return `<div class="list-row">${icon("hdd", 15)}<span class="mono grow ellipsis" title="${esc(t.path)}">${esc(t.path)}</span>${note}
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

function treeHTML(prefix: string, parentOff: boolean): string {
  const d = ui.draft!;
  const kids = ui.tree.children.get(prefix);
  if (kids === undefined || kids === "loading") return `<ul><li><div class="node muted small" style="padding-left:28px">Loading…</div></li></ul>`;
  if (typeof kids === "string") return `<ul><li><div class="node small" style="padding-left:28px;color:var(--err)">${esc(kids)}</div></li></ul>`;
  if (!kids.length) return prefix ? "" : `<ul><li><div class="node muted small" style="padding-left:28px">No subfolders.</div></li></ul>`;
  return `<ul>${kids
    .map((n) => {
      const path = prefix ? `${prefix}/${n.name}` : n.name;
      const auto = autoExcluded(d.ex, n.name, n.hidden);
      const unchecked = d.ex.unchecked.includes(path);
      const off = parentOff || unchecked || !!auto;
      const open = ui.tree.open.has(path);
      const id = "tree-" + path.replace(/[^a-z0-9]/gi, "_");
      return `<li data-open="${open}">
      <div class="node ${off ? "off" : ""}">
        <button class="twisty ${n.hasChildren ? "" : "leaf"}" data-action="tree-twisty" data-path="${esc(path)}" aria-label="${open ? "Collapse" : "Expand"} ${esc(n.name)}" ${n.hasChildren ? "" : 'tabindex="-1"'}>${icon("chevR", 12)}</button>
        <input type="checkbox" id="${id}" data-change="tree" data-path="${esc(path)}" ${!off ? "checked" : ""} ${parentOff || auto ? "disabled" : ""}>
        ${icon("folder", 14)}<label class="nm" for="${id}">${esc(n.name)}</label>
        ${auto ? `<span class="pill plain auto" data-tip="Excluded by ${auto === "hidden" ? "the skip-hidden option" : "a preset or folder rule"}">${esc(auto)}</span>` : ""}
      </div>
      ${open && n.hasChildren ? treeHTML(path, off) : ""}
    </li>`;
    })
    .join("")}</ul>`;
}

export function previewPanel(): string {
  const d = ui.draft!;
  const p = ui.preview;
  const r = p.report;
  const head = `<div class="card-head"><h3>${icon("eye", 15)} Preview</h3><span class="muted small">${p.loading ? "scanning…" : r ? "live, from the real folder" : ""}</span>
      <button class="btn sm ghost icon" style="margin-left:auto" data-action="rescan" data-tip="Rescan source" aria-label="Rescan">${icon("refresh", 14)}</button></div>`;
  if (!d.path.trim()) return `<div class="card">${head}<div class="list-empty" style="padding:24px">Choose a source folder to see what will be included.</div></div>`;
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
        <div class="card-head"><h3>Choose subfolders</h3><span class="muted small">Uncheck folders to leave them out</span>
          <button class="link-btn small" style="margin-left:auto" data-action="tree-all">Select all</button></div>
        <div class="tree">${d.path.trim() ? treeHTML("", false) : '<div class="list-empty">Choose a source folder first.</div>'}</div>
        ${ex.unchecked.length ? `<div class="muted small" style="padding:0 14px 12px">${fmt(ex.unchecked.length)} folder${ex.unchecked.length === 1 ? "" : "s"} unchecked</div>` : ""}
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
