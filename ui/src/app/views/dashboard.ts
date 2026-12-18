// Sidebar, first-run onboarding and the dashboard (mockup: renderSidebar,
// viewOnboarding, viewDashboard, sourceRow).
import { ago, bytes, dur, esc, fmt, ts } from "../../lib/format";
import { brandMark, icon } from "../../ui/icons";
import {
  CLOUD,
  DEST,
  NATIVE,
  S,
  account,
  disabledUsed,
  isNative,
  included,
  live,
  lockHolder,
  provOn,
  runActive,
  runnableTargets,
  signedIn,
  sources,
  ui,
  visibleKeys,
  type View,
  includedTo,
  runToLabel,
} from "../state";
import { destIcon, health, latestJobs, pill } from "./common";
import type { SourceView, Kind } from "../../services/types";
import { sourceSummary } from "../selection";

export function renderSidebar(): string {
  const collapsed = ui.sidebarCollapsed;
  const item = (v: View, label: string, ic: Parameters<typeof icon>[0], badge = "") => `
    <button class="nav-item" data-action="go" data-view="${v}" ${collapsed ? `aria-label="${label}" data-tip="${label}"` : ""} ${ui.view === v || (v === "dashboard" && ui.view === "editor") ? 'aria-current="page"' : ""}>
      ${icon(ic, 17)}<span>${label}</span>${badge}
    </button>`;
  const ext = S.poll?.externalRuns.length ?? 0;
  const running = runActive()
    ? `<span class="badge" data-tip="Run in progress">●</span>`
    : ext
      ? `<span class="badge" data-tip="A run from the terminal is in progress">${ext}</span>`
      : "";
  const platform = S.info?.platform === "windows" ? "Windows" : S.info?.platform === "linux" ? "Linux" : (S.info?.platform ?? "");
  return `
    <div class="brand">
      <div class="brand-mark">${brandMark()}</div>
      <div class="brand-text"><div class="brand-name">Rustash</div><div class="brand-sub">One-way mirror backups</div></div>
      <button class="side-toggle" id="side-toggle" data-action="toggle-sidebar" aria-expanded="${!collapsed}" aria-controls="sidebar"
        aria-label="${collapsed ? "Expand" : "Collapse"} sidebar" data-tip="${collapsed ? "Expand" : "Collapse"} sidebar (Ctrl+B)">${icon("sidebar", 16)}</button>
    </div>
    ${item("dashboard", "Dashboard", "home")}
    ${item("activity", "Activity", "activity", running)}
    ${item("history", "History", "history")}
    <div class="nav-label">Configure</div>
    ${item("accounts", "Accounts", "key")}
    ${item("automation", "Automation", "terminal")}
    ${item("settings", "Settings", "gear")}
    <div class="nav-spacer"></div>
    <div class="sidebar-foot"><span>v${esc(S.info?.version ?? "")}</span><span>${esc(platform)}</span></div>`;
}

/**
 * Run controls: a "Dry run" checkbox (the buttons then only show what would
 * happen), "Run all", and with more than one kind of destination switched on
 * in Settings, a coloured button per kind that runs all to that kind only.
 */
export function runAllButtons(): string {
  const busy = runActive();
  const dry = ui.dryRun;
  const n = included().length;
  const verb = dry ? "Dry run all" : "Run all";
  const go = dry ? icon("flask", 14) : icon("play", 14);
  const why = (count: number, k?: Kind) =>
    busy
      ? ' data-tip="A run is in progress"'
      : count
        ? ""
        : k
          ? ` data-tip="No source in “Run all” backs up to ${esc(runToLabel(k))}"`
          : ' data-tip="Switch on “Run all” for at least one source"';
  const kinds = visibleKeys();
  const perKind =
    kinds.length > 1
      ? `<span class="run-to" role="group" aria-label="${verb} to one kind of destination">${kinds
          .map((k) => {
            const c = includedTo(k).length;
            return `<span${why(c, k)}><button class="btn dest-run" style="--c:${DEST[k].c}" data-action="run-all" data-to="${k}" ${c && !busy ? "" : "disabled"}
              aria-label="${verb} to ${esc(runToLabel(k))} only (${c} source${c === 1 ? "" : "s"})">${icon(DEST[k].icon, 14)} ${esc(DEST[k].short)} (${c})</button></span>`;
          })
          .join("")}</span>`
      : "";
  return `<label class="dry-toggle" data-tip="Checked: the run buttons only show what would be copied and deleted; nothing changes" data-tip-pos="bottom">
      <input type="checkbox" id="dry-toggle" data-change="dry-toggle" ${dry ? "checked" : ""} ${busy ? "disabled" : ""}> ${icon("flask", 14)} Dry run</label>
    ${perKind}
    <span${why(n)}><button class="btn primary" data-action="run-all" ${n && !busy ? "" : "disabled"}>${go} ${verb} (${n})</button></span>`;
}

function lastRunOf(s: SourceView): { at: number; ms: number } | null {
  const jobs = latestJobs(s);
  if (!jobs.length) return null;
  const at = Math.max(...jobs.map((j) => ts(j.started_at)));
  const ms = Math.max(...jobs.filter((j) => ts(j.started_at) === at).map((j) => j.duration_ms));
  return { at, ms };
}

export function viewDashboard(): string {
  const snap = S.snap!;
  const src = sources();
  if (!snap.exists || !src.length) return viewOnboarding();
  const inc = included();
  const totalBytes = src.reduce((a, s) => a + (s.stats?.bytes ?? 0), 0);
  const totalFiles = src.reduce((a, s) => a + (s.stats?.files ?? 0), 0);
  const scanned = src.filter((s) => s.stats).length;
  const withRuns = src.map((s) => ({ s, last: lastRunOf(s) })).filter((x) => x.last).sort((a, b) => b.last!.at - a.last!.at);
  const lastRun = withRuns[0];
  const attention = src.filter((s) => ["err", "warn"].includes(health(s).cls));

  const banners: string[] = [];
  for (const m of S.reminders) {
    if (!provOn(m.kind)) continue;
    const users = src.filter((s) => s.targets.some((t) => t.kind === m.kind)).map((s) => s.name);
    if (!users.length && m.level !== "reverify_needed") continue;
    banners.push(`<div class="banner ${m.level === "expires_soon" ? "warn" : "err"}">${icon("alert", 18)}<div class="grow"><b>${esc(m.title)}</b>${esc(m.message)}${
      users.length ? ` Used by ${esc(users.join(", "))}.` : ""
    }</div><button class="btn sm" data-action="icloud-reverify">Re-verify</button></div>`);
  }
  for (const r of S.poll?.externalRuns ?? []) {
    const names = [...new Set(r.jobs.map((j) => j.source_name))];
    banners.push(`<div class="banner info">${icon("terminal", 18)}<div class="grow"><b>A ${r.dry_run ? "dry run" : "backup"} started from the terminal is running</b>
      Started ${esc(ago(ts(r.started_at)))}${names.length ? ` · ${esc(names.join(", "))}` : ""}. Sources it is backing up can't be run here until it finishes.</div>
      <button class="btn sm" data-action="go" data-view="activity">View</button></div>`);
  }
  return `<div class="page">
    <div class="page-head">
      <div><h1>Dashboard</h1><p>${fmt(src.length)} sources · ${inc.length} in “Run all” · one-way mirror
        <button class="help" data-tip="One-way mirror: each destination becomes an exact copy of the source folder. Changes flow source → destination only. Files deleted from the source are moved to a trash folder on the destination." aria-label="What is a one-way mirror?">?</button></p></div>
      <div class="actions">
        <button class="btn" data-action="add-source">${icon("plus")} Add source</button>
        ${runAllButtons()}
      </div>
    </div>
    ${banners.length ? `<div class="stack-sm" style="margin-bottom:18px">${banners.join("")}</div>` : ""}
    <div class="grid-4">
      <div class="card stat"><div class="k">${icon("shield", 14)} Protected</div><div class="v">${scanned ? bytes(totalBytes) : "—"}</div><div class="d">${scanned ? `${fmt(totalFiles)} files${scanned < src.length ? ` · ${src.length - scanned} not scanned yet` : ""}` : "Run or dry-run a source to measure it"}</div></div>
      <div class="card stat"><div class="k">${icon("history", 14)} Last run</div><div class="v">${lastRun ? ago(lastRun.last!.at) : "—"}</div><div class="d">${lastRun ? esc(lastRun.s.name) + " · " + esc(health(lastRun.s).label.toLowerCase()) : "No runs yet"}</div></div>
      <div class="card stat"><div class="k">${icon("play", 12)} Run all</div><div class="v">${inc.length} of ${src.length}</div><div class="d ellipsis">${inc.length ? esc(inc.map((s) => s.name).join(", ")) : "No sources included"}</div></div>
      <div class="card stat"><div class="k">${icon("activity", 14)} Health</div><div class="v" style="color:${attention.length ? "var(--warn)" : "var(--ok)"}">${attention.length ? attention.length + " need attention" : "All good"}</div><div class="d">${attention.length ? esc(attention.map((s) => s.name).join(", ")) : "Every source is healthy"}</div></div>
    </div>

    <div class="section-title"><h2>Sources</h2><span class="muted">Switch on the sources that “Run all” should include${
      src.length > 1 ? " · drag ⠿ to reorder" : ""
    }</span></div>
    <div class="source-list" id="source-list">${src.map((s) => sourceRow(s, src.length > 1)).join("")}</div>
    <p class="muted small" style="margin-top:14px">Tip: <b>Dry run</b> shows exactly what would be copied, updated and deleted without touching anything.</p>
  </div>`;
}

function sourceRow(s: SourceView, sortable: boolean): string {
  const h = health(s);
  const holder = lockHolder(s.id);
  const busy = runActive() || !!holder;
  const dIcons = visibleKeys()
    .map((k) => {
      const ts = s.targets.filter((t) => t.kind === k);
      const on = ts.length > 0;
      const extra = k === "local" && on ? ` (${ts.length} folder${ts.length === 1 ? "" : "s"})` : "";
      const later =
        isNative(k) && on && S.accounts
          ? !signedIn(k)
            ? ": not signed in"
            : account(k)?.state === "needs_reauth"
              ? k === "icloud"
                ? ": re-verify needed"
                : ": sign in again"
              : ""
          : "";
      const tip = `${DEST[k].short}${extra}${!on ? ": off" : later}`;
      if (!on || !provOn(k)) return destIcon(k, { off: !on, tip });
      // A button: back up this source to this kind of destination only
      // (a dry run while the "Dry run" box is checked).
      const where = k === "local" ? (ts.length === 1 ? "its local folder" : "its local folders") : DEST[k].label;
      const what = `${ui.dryRun ? "Dry run" : "Back up"} ${s.name} to ${where} only`;
      const hint = holder ? "running from the terminal" : runActive() ? "a run is in progress" : `click to ${ui.dryRun ? "dry run" : "back up"} to ${where} only`;
      return `<button class="dest-ic dest-btn" style="--c:${DEST[k].c}" data-action="run-dest" data-id="${esc(s.id)}" data-to="${k}"
        data-tip="${esc(`${tip} · ${hint}`)}" aria-label="${esc(what)}" ${busy ? "disabled" : ""}>${icon(DEST[k].icon, 15)}</button>`;
    })
    .join("");
  const notes: string[] = [];
  if (holder) notes.push(`<div class="warnline note">${icon("terminal", 14)} Being backed up from the terminal (${esc(holder)}). Running it here is paused until it finishes.</div>`);
  const problems = latestJobs(s).filter((j) => j.error && j.status !== "ok");
  if (problems.length) {
    const j = problems[0]!;
    const cls = ["failed", "unavailable"].includes(j.status) ? "" : "warn";
    notes.push(`<div class="warnline ${cls}">${icon(cls ? "info" : "alert", 14)} ${esc(j.error!)}${problems.length > 1 ? ` <span class="muted">(+${problems.length - 1} more)</span>` : ""}</div>`);
  }
  for (const k of disabledUsed(s)) notes.push(`<div class="warnline note">${icon("info", 14)} ${DEST[k].label} disabled in settings: skipped</div>`);
  const n = runnableTargets(s).length;
  if (!n) notes.push(`<div class="warnline warn">${icon("alert", 14)} No active destinations. Edit the source to add a folder or a cloud destination.</div>`);
  const needSignIn = NATIVE.filter((k) => provOn(k) && s.targets.some((t) => t.kind === k) && S.accounts && (!signedIn(k) || account(k)?.state === "needs_reauth"));
  if (needSignIn.length)
    notes.push(
      `<div class="warnline">${icon("key", 14)} ${needSignIn.map((k) => DEST[k].label).join(" and ")}: ${needSignIn.some((k) => account(k)?.state === "needs_reauth") ? (needSignIn.length === 1 && needSignIn[0] === "icloud" ? "re-verify needed" : "sign in again") : "not signed in"}. <button class="link-btn" data-action="go" data-view="accounts">Open Accounts</button></div>`,
    );
  const last = lastRunOf(s);
  const runTip = holder ? ' data-tip="Running from the terminal"' : runActive() ? ' data-tip="A run is in progress"' : "";
  const shown = s.targets.filter((t) => provOn(t.kind)).length;
  const grip = sortable
    ? `<button class="grip" id="grip-${esc(s.id)}" data-grip="${esc(s.id)}" data-tip="Drag to reorder (or focus and use ↑ ↓)" aria-label="Reorder ${esc(s.name)}: use the up and down arrow keys" aria-keyshortcuts="ArrowUp ArrowDown Home End">${icon("grip", 16)}</button>`
    : "";
  return `<div class="card source ${sortable ? "sortable" : ""} ${s.includeInRunAll ? "" : "excluded"}" data-id="${esc(s.id)}">
    ${grip}<div class="ficon">${icon(s.kind === "file" && s.paths.length < 2 ? "file" : "folder", 20)}</div>
    <div style="min-width:0">
      <div class="name">${esc(s.name)} ${pill(h.cls, h.label)}</div>
      <div class="path ellipsis" title="${esc(s.paths.join("\n"))}">${esc(s.paths.join(", "))}${s.stats ? ` · ${bytes(s.stats.bytes)}` : ""}</div>
      <div class="muted small ellipsis src-sel" data-tip="${s.paths.length > 1 ? "What is backed up from these items (Edit to change)" : s.kind === "file" ? "Backs up just this file" : "What is backed up from this folder (Edit to change)"}">Backs up: ${esc(sourceSummary(s))}</div>
    </div>
    <div class="meta">
      <div>Last run: ${last ? `${ago(last.at)} <span class="muted">· ${dur(last.ms)}</span>` : '<span class="muted">never</span>'}</div>
      <div class="muted">${shown} destination${shown === 1 ? "" : "s"}${s.stats ? ` · ${fmt(s.stats.files)} files` : ""}</div>
    </div>
    <div class="dest-icons">${dIcons}</div>
    <label class="incl" data-tip="${s.includeInRunAll ? "Included in Run all" : "Not included in Run all (can still run on its own)"}">
      <span class="switch"><input type="checkbox" id="inc-${esc(s.id)}" data-change="include" data-id="${esc(s.id)}" ${s.includeInRunAll ? "checked" : ""} aria-label="Include ${esc(s.name)} in Run all"><span></span></span>
      <span>Run all</span>
    </label>
    <div class="acts">
      <span${runTip}><button class="btn sm" data-action="run" data-id="${esc(s.id)}" ${n && !busy ? "" : "disabled"}>${icon("play", 12)} Run</button></span>
      <span${runTip}><button class="btn sm ghost icon" data-action="dry" data-id="${esc(s.id)}" ${n && !busy ? "" : "disabled"} data-tip="Dry run: preview changes" aria-label="Dry run ${esc(s.name)}">${icon("flask", 15)}</button></span>
      <button class="btn sm ghost icon" data-action="edit" data-id="${esc(s.id)}" data-tip="Edit source" aria-label="Edit ${esc(s.name)}">${icon("edit", 15)}</button>
      <div class="menu-wrap">
        <button class="btn sm ghost icon" data-action="menu" data-id="${esc(s.id)}" aria-haspopup="menu" aria-expanded="${ui.menu === s.id}" aria-label="More actions">${icon("dots", 15)}</button>
        ${
          ui.menu === s.id
            ? `<div class="menu" role="menu">
          <button role="menuitem" data-action="duplicate" data-id="${esc(s.id)}">${icon("dup", 15)} Duplicate…</button>
          <button role="menuitem" data-action="src-history" data-id="${esc(s.id)}">${icon("history", 15)} View history</button>
          <button role="menuitem" data-action="copy-cli" data-id="${esc(s.id)}">${icon("terminal", 15)} Copy CLI command</button>
          <button role="menuitem" data-action="reveal" data-id="${esc(s.id)}">${icon("ext", 15)} Open source folder</button>
          <hr>
          <button role="menuitem" class="danger" data-action="delete-source" data-id="${esc(s.id)}">${icon("trash", 15)} Delete source…</button>
        </div>`
            : ""
        }
      </div>
    </div>
    ${notes.join("")}
  </div>`;
}

/* First run: welcome → choose cloud providers (same switches as Settings) → add first source. */
export function providerRows(_compact: boolean): string {
  const local = `<div class="acct"><span class="dest-ic lg" style="--c:var(--c-local)">${icon("hdd", 20)}</span>
    <div><div class="t">Local folders &amp; drives</div><div class="d">Another disk, USB drive or network share. Always available.</div></div>
    <label class="switch" data-tip="Always on"><input type="checkbox" checked disabled aria-label="Local folders always available"><span></span></label></div>`;
  const onb = !S.snap?.exists;
  return (
    local +
    CLOUD.map((k) => {
      const on = onb ? ui.onbProviders[k] : provOn(k);
      const uses = sources().filter((s) => s.targets.some((t) => t.kind === k)).length;
      const a = account(k);
      const signin =
        a?.state === "signed_in"
          ? `signed in as ${a.account ?? ""}`
          : a?.state === "needs_reauth"
            ? k === "icloud"
              ? "re-verify on Accounts"
              : "sign in again on Accounts"
            : "sign in on Accounts";
      const desc = on
        ? `${DEST[k].desc} · ${esc(signin)}`
        : uses
          ? `Hidden everywhere in the app · ${uses} source${uses === 1 ? " has a" : "s have"} ${DEST[k].label} destination${uses === 1 ? "" : "s"} that will be skipped`
          : "Hidden everywhere in the app";
      return `<div class="acct">${destIcon(k, { lg: true, tip: false, off: !on })}
      <div><div class="t">${DEST[k].label}</div><div class="d">${desc}</div></div>
      <div class="row"><label class="switch"><input type="checkbox" id="prov-${k}" data-change="provider" data-k="${k}" ${on ? "checked" : ""} aria-label="Use ${DEST[k].label}"><span></span></label></div></div>`;
    }).join("")
  );
}

export function viewOnboarding(): string {
  const exists = !!S.snap?.exists;
  const st = ui.onbStep;
  const dots = `<div class="steps" style="max-width:220px;margin:0 auto 26px">${[0, 1, 2].map((i) => `<span class="${i <= st ? "on" : ""}"></span>`).join("")}</div>`;
  let body: string;
  if (st === 0)
    body = `<div class="empty" style="padding-top:8px">
      <div class="ill">${brandMark(40)}</div>
      <h2>Welcome to Rustash</h2>
      <p>Rustash keeps exact copies of your folders on another drive or in the cloud. Changes flow one way only: from your folder to the backup.</p>
      <div class="mirror-diagram" style="justify-content:center;margin-top:18px">
        <span class="box">${icon("folder", 15)} Documents</span>
        <span class="arrow">${icon("arrowR", 16)} mirror</span>
        <span class="box">${icon("hdd", 15)} Backup drive</span>
        <span class="box">${icon("cloud", 15)} Cloud</span>
      </div>
      <div class="row" style="justify-content:center;margin-top:28px">
        <button class="btn primary" data-action="onb-next" id="onb-next">Get started ${icon("arrowR", 14)}</button>
        <button class="btn ghost" data-action="import-config">${icon("upload")} Import a config…</button>
      </div></div>`;
  else if (st === 1)
    body = `<div class="onb">
      <h2 style="font-size:19px;text-align:center">Where should backups go?</h2>
      <p class="muted" style="text-align:center;margin:6px 0 20px">Local folders work today. Turn on the cloud services you plan to use; the rest stay hidden. Cloud sign-in arrives in a later version, and you can change this any time in Settings.</p>
      <div class="card">${providerRows(true)}</div>
      <div class="row" style="justify-content:space-between;margin-top:20px">
        <button class="btn ghost" data-action="onb-back">Back</button>
        <button class="btn primary" data-action="onb-next" id="onb-next">Continue ${icon("arrowR", 14)}</button>
      </div></div>`;
  else
    body = `<div class="empty" style="padding-top:8px">
      <div class="ill">${icon("folder", 38)}</div>
      <h2>Add your first folder</h2>
      <p>Pick a folder, choose where it should be mirrored, done. Common junk like caches and temp files is skipped automatically.</p>
      ${exists ? `<p class="muted small">Settings are saved in <code>${esc(S.snap!.configPath)}</code>. The <code>rustash</code> command line uses the same file.</p>` : ""}
      <div class="row" style="justify-content:center;margin-top:24px">
        <button class="btn ghost" data-action="onb-back">Back</button>
        <button class="btn primary" data-action="onb-add" id="onb-add">${icon("folder")} Choose a folder…</button>
      </div></div>`;
  return `<div class="page" style="padding-top:44px">${dots}${body}</div>`;
}

/** Shown instead of everything when config.toml exists but cannot be loaded. */
export function viewConfigError(): string {
  const snap = S.snap!;
  return `<div class="page">
    <div class="page-head"><div><h1>Configuration problem</h1><p>Rustash cannot read its settings file, so nothing is changed until it is fixed.</p></div></div>
    <div class="banner err">${icon("alert", 18)}<div class="grow"><b>${esc(snap.configPath)}</b><pre class="mono small" style="white-space:pre-wrap;margin:6px 0 0">${esc(snap.error ?? "")}</pre></div></div>
    <div class="row" style="margin-top:16px">
      <button class="btn" data-action="open-config-folder">${icon("ext", 14)} Open folder</button>
      <button class="btn" data-action="import-config">${icon("upload", 14)} Import another config…</button>
      <button class="btn primary" data-action="reload">${icon("refresh", 14)} Reload</button>
    </div>
    <p class="muted small" style="margin-top:12px">Fix the file in a text editor (or run <code>rustash config validate</code> for details), then click Reload. Rustash reloads it automatically when it changes.</p>
  </div>`;
}

export { live };
