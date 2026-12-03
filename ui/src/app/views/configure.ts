// Accounts (placeholder until Phase 2/3), Automation (script builder) and
// Settings (mockup: viewAccounts, viewAutomation, viewSettings).
import { esc, fmt } from "../../lib/format";
import { brandMark, icon } from "../../ui/icons";
import { EXIT_CODES, SCRIPT_NAME, SHELLS, oneLiner, snippet } from "../snippets";
import { CLOUD, DEST, S, included, provOn, sources, ui } from "../state";
import { destIcon, pill } from "./common";
import { providerRows } from "./dashboard";

export function viewAccounts(): string {
  const shown = CLOUD.filter(provOn);
  const card = (k: (typeof CLOUD)[number]) => {
    const users = sources().filter((s) => s.targets.some((t) => t.kind === k)).map((s) => s.name);
    return `<div class="acct">
      ${destIcon(k, { lg: true, tip: false })}
      <div style="min-width:0">
        <div class="t">${DEST[k].label} ${pill("accent plain", `Coming in Phase ${DEST[k].phase}`)}</div>
        <div class="d">${DEST[k].desc}. One account per provider; you will sign in here with one click${k === "icloud" ? " (Apple ID and a two-factor code)" : " in your browser"}.</div>
        ${users.length ? `<div class="d" style="color:var(--warn)">${esc(users.join(", "))} already list this destination; it is kept and skipped until then.</div>` : ""}
        ${k === "icloud" ? `<div class="d" style="margin-top:6px">${icon("info", 12)} Will require iCloud <b>Advanced Data Protection</b> to be off, and “Access iCloud Data on the Web” to be on.</div>` : ""}
      </div>
      <div class="row"><span data-tip="Arrives in Phase ${DEST[k].phase}"><button class="btn sm" disabled>Sign in</button></span></div>
    </div>`;
  };
  return `<div class="page">
    <div class="page-head"><div><h1>Accounts &amp; credentials</h1><p>Cloud sign-ins used as destinations. Secrets will always be stored encrypted, never in the config file.</p></div></div>
    <div class="banner info" style="margin-bottom:16px">${icon("info", 18)}<div class="grow"><b>Cloud sign-in is not available in this version yet</b>
      This version backs up to local folders, external drives and mounted network shares. Google Drive and OneDrive sign-in arrive in Phase 2, iCloud Drive in Phase 3, together with the encrypted credential vault.</div></div>
    <div class="section-title" style="margin-top:0"><h2>Cloud accounts</h2><span class="muted">Only enabled providers are listed · <button class="link-btn" data-action="go" data-view="settings">Choose providers</button></span></div>
    <div class="card" style="margin-bottom:8px">${
      shown.length
        ? shown.map(card).join("")
        : `<div class="list-empty" style="padding:26px">No cloud providers are enabled. Local folders and drives always work. <button class="link-btn" data-action="go" data-view="settings">Enable providers in Settings</button></div>`
    }</div>
    <p class="muted small" style="margin-top:12px">${icon("info", 13)} Local folders need no credentials. Network shares use your system's own sign-in.</p>
  </div>`;
}

export function viewAutomation(): string {
  const a = ui.auto;
  const info = S.info!;
  const prog = info.cliCommand;
  const opt = (k: "dry" | "quiet" | "noProgress" | "verbose" | "yes", flag: string, desc: string) =>
    `<label class="check" data-tip="${esc(desc)}"><input type="checkbox" data-change="auto-opt" data-k="${k}" ${a[k] ? "checked" : ""}> <code>${flag}</code></label>`;
  const nInc = included().length;
  const isWin = info.platform === "windows";
  return `<div class="page">
    <div class="page-head"><div><h1>Automation</h1><p>Run your backups from ${isWin ? "PowerShell" : "bash or fish"} without opening the app, or schedule them with ${isWin ? "Task Scheduler" : "a systemd timer or cron"}. Scripts use the same sources, settings and history as this window.</p></div></div>
    ${
      info.cliPath
        ? info.cliOnPath
          ? ""
          : `<div class="banner info" style="margin-bottom:16px">${icon("terminal", 16)}<div class="grow"><b>The command line is not on your PATH</b>Scripts below call it by its full path: <code>${esc(info.cliPath)}</code></div></div>`
        : `<div class="banner warn" style="margin-bottom:16px">${icon("alert", 16)}<div class="grow"><b>The <code>rustash</code> command was not found</b>It is installed next to the app; scripts below assume it is on your PATH.</div></div>`
    }
    <div class="card" style="margin-bottom:16px">
      <div class="card-head"><h2>Script builder</h2></div>
      <div class="card-body stack">
        <div class="row wrap">
          <div class="seg" role="group" aria-label="Shell">${SHELLS.map(([k, l]) => `<button data-action="auto-shell" data-v="${k}" aria-pressed="${a.shell === k}">${l}</button>`).join("")}</div>
          <span class="grow"></span>
          <label class="label" for="auto-target">Run</label>
          <select class="select" id="auto-target" style="width:260px" data-change="auto-target">
            <option value="all">Sources in “Run all” (${nInc})</option>
            <option value="every" ${ui.autoTarget === "every" ? "selected" : ""}>All sources, ignore switch (${sources().length}) · --all-sources</option>
            ${sources()
              .map((s) => `<option value="${esc(s.id)}" ${ui.autoTarget === s.id ? "selected" : ""}>Only “${esc(s.name)}”</option>`)
              .join("")}</select>
        </div>
        <div class="row wrap" style="gap:18px">
          <div class="row"><span class="label">--output</span><div class="seg" role="group" aria-label="Output format">${(["human", "json", "ndjson"] as const)
            .map((k) => `<button data-action="auto-output" data-v="${k}" aria-pressed="${a.output === k}">${k}</button>`)
            .join("")}</div></div>
          ${opt("dry", "--dry-run", "Show what would change, change nothing")}
          ${opt("quiet", "--quiet", "Only print problems and the summary")}
          ${opt("noProgress", "--no-progress", "No progress bars (automatic when output is not a terminal)")}
          ${opt("verbose", "--verbose", "List every file operation; diagnostics go to stderr")}
          ${opt("yes", "--yes", "Alias: --force-deletes. Answers yes to the deletion-limit question. Without it, unattended scripts skip deletions for over-limit sources (copies still run, exit code 5)")}<span class="muted small">alias <code>--force-deletes</code></span>
        </div>
        <div class="term code-block"><div class="term-bar">${icon("file", 12)} ${SCRIPT_NAME[a.shell]}<span class="grow"></span>
          <button class="btn sm" data-action="copy-snippet">${icon("copy", 12)} Copy</button></div>
          <div class="term-body" id="snippet">${esc(snippet(a, prog))}</div></div>
        <div class="row small muted">One-liner: <code class="grow ellipsis" style="display:block">${esc(oneLiner(a, prog))}</code>
          <button class="btn sm ghost" data-action="copy-oneliner">${icon("copy", 12)} Copy</button>
          <button class="btn sm" data-action="auto-try" ${a.target === "all" && !nInc ? "disabled" : ""}>${icon("flask", 12)} Preview with a dry run</button></div>
        <p class="muted small" style="margin:0">${icon("info", 12)} Over the deletion limit (${fmt(S.snap!.settings.maxDeleteCount)} files or ${S.snap!.settings.maxDeletePercent}%), a terminal asks once: <code>[y/N]</code>. With no terminal to ask (scheduled or piped), deletions are skipped for those sources (copies still run) and the exit code is 5, unless you pass <code>--yes</code>.</p>
      </div>
    </div>

    <div class="card">
      <div class="card-head"><h2>Exit codes</h2><span class="muted small">Stable, so scripts can branch on them</span></div>
      <table class="table"><tbody>
        ${EXIT_CODES.map(([c, d]) => `<tr><td class="mono" style="width:60px"><b>${c}</b></td><td>${esc(d)}</td></tr>`).join("")}
      </tbody></table>
      <div class="card-body small muted" style="border-top:1px solid var(--border)">When several apply, the highest priority wins: 2 &gt; 3 &gt; 5 &gt; 1 &gt; 4 &gt; 6 &gt; 0.<br>Other commands: <code>rustash preview --source …</code>, <code>rustash list</code>, <code>rustash status</code>, <code>rustash history</code>, <code>rustash doctor</code>, <code>rustash config path</code>, <code>rustash completions ${isWin ? "powershell" : "fish"}</code>.</div>
    </div>
  </div>`;
}

export function viewSettings(): string {
  const st = S.snap!.settings;
  const info = S.info!;
  const isWin = info.platform === "windows";
  return `<div class="page">
    <div class="page-head"><div><h1>Settings</h1><p>Defaults for every source. Saved in <code>config.toml</code>, shared with the command line.</p></div></div>

    <div class="section-title" style="margin-top:0"><h2>Appearance</h2></div>
    <div class="card">
      <div class="set-row"><div class="txt"><div class="t">Theme</div><div class="d">System follows your ${isWin ? "Windows" : "desktop"} light/dark setting.</div></div>
        <div class="seg" role="group" aria-label="Theme">${(
          [
            ["light", "Light", "sun"],
            ["dark", "Dark", "moon"],
            ["system", "System", "monitor"],
          ] as const
        )
          .map(([k, l, ic]) => `<button data-action="theme" data-v="${k}" aria-pressed="${st.theme === k}">${icon(ic, 14)} ${l}</button>`)
          .join("")}</div></div>
    </div>

    <div class="section-title"><h2>Cloud providers</h2><span class="muted">Turned-off providers are hidden everywhere in the app</span></div>
    <div class="card">${providerRows(false)}</div>

    <div class="section-title"><h2>Mirror behaviour</h2><button class="help" data-tip="A one-way mirror makes each destination identical to the source. These settings decide how careful Rustash is when that means removing files." aria-label="About mirror behaviour">?</button></div>
    <div class="card">
      <div class="set-row"><div class="txt"><div class="t">${icon("shield", 14)} Deletion limit</div><div class="d">If a run would delete more files than this from a destination, or more than this share of it, Rustash asks once. After you confirm, the rest of that run's deletions go ahead.</div></div>
        <input class="input w-num" type="number" min="0" step="50" id="set-count" data-change="setting-num" data-k="maxDeleteCount" value="${st.maxDeleteCount}" aria-label="Deletion limit (files)"><span class="muted small">files or</span>
        <input class="input w-num" type="number" min="0" max="100" id="set-pct" data-change="setting-num" data-k="maxDeletePercent" value="${st.maxDeletePercent}" aria-label="Deletion limit (percent)" style="width:70px"><span class="muted small">%</span></div>
      <div class="set-row" style="align-items:flex-start"><div class="txt"><div class="t">When a file is removed from the source</div><div class="d">What happens to its copy on each destination.</div>
        <div class="radio-cards" role="radiogroup" style="margin-top:10px;grid-template-columns:1fr 1fr">
          ${(
            [
              ["trash", "Move to trash folder", `<code>.rustash/trash</code> on the destination, kept ${st.trashRetentionDays} days`],
              ["permanent", "Delete permanently", "Exact mirror, no safety net"],
            ] as const
          )
            .map(
              ([k, t, d]) =>
                `<button class="radio-card" role="radio" aria-checked="${st.deletionMode === k}" data-action="setting-set" data-k="deletionMode" data-v="${k}"><span class="t">${t}${k === "trash" ? ' <span class="pill accent plain" style="height:18px">Recommended</span>' : ""}</span><span class="d">${d}</span></button>`,
            )
            .join("")}
        </div>
        ${st.deletionMode === "trash" ? `<div class="row small" style="margin-top:10px">Keep trashed files for <input class="input sm w-num" type="number" min="0" id="set-days" data-change="setting-num" data-k="trashRetentionDays" value="${st.trashRetentionDays}" style="width:64px" aria-label="Days"> days</div>` : ""}
        ${st.deletionMode === "permanent" ? `<div class="banner warn small" style="margin-top:10px">${icon("alert", 14)}<div class="grow">Accidental deletions in a source will be mirrored permanently on the next run.</div></div>` : ""}
      </div></div>
      <div class="set-row"><div class="txt"><div class="t">Compare file contents (BLAKE3)</div><div class="d">Slower, but catches changes that keep the same size and time. Off: compare size + modified time (${st.mtimeToleranceS} s tolerance).</div></div>
        <label class="switch"><input type="checkbox" data-change="setting-compare" ${st.compare === "checksum" ? "checked" : ""} aria-label="Compare file contents"><span></span></label></div>
      <div class="set-row"><div class="txt"><div class="t">Parallel transfers</div><div class="d">Files copied at once per destination.</div></div>
        <input type="range" min="1" max="16" value="${st.concurrency}" data-input="setting-range" data-change="setting-num" data-k="concurrency" id="conc" aria-label="Parallel transfers" style="width:160px;accent-color:var(--accent)"><b class="num" id="conc-val" style="width:24px;text-align:right">${st.concurrency}</b></div>
      <div class="set-row"><div class="txt"><div class="t">Symbolic links</div><div class="d">Skip them, recreate them (Linux destinations), or copy what they point to.</div></div>
        <select class="select sm" style="width:170px" data-change="setting-val" data-k="symlinks" aria-label="Symbolic links">${(
          [
            ["skip", "Skip"],
            ["copy-link", "Copy as links"],
            ["follow", "Follow (copy targets)"],
          ] as const
        )
          .map(([k, l]) => `<option value="${k}" ${st.symlinks === k ? "selected" : ""}>${l}</option>`)
          .join("")}</select></div>
    </div>

    <div class="section-title"><h2>Configuration</h2></div>
    <div class="card">
      <div class="set-row"><div class="txt"><div class="t">Config file</div><div class="d mono">${esc(S.snap!.configPath)}</div></div>
        <button class="btn sm" data-action="view-config">${icon("eye", 13)} View</button>
        <button class="btn sm" data-action="open-config-folder">${icon("ext", 13)} Open folder</button></div>
      <div class="set-row"><div class="txt"><div class="t">Import / export</div><div class="d">Share sources and settings with another computer. The config file never contains sign-ins.</div></div>
        <button class="btn sm" data-action="import-config">${icon("upload", 13)} Import…</button>
        <button class="btn sm" data-action="export-config">${icon("download", 13)} Export…</button></div>
      ${info.dataDir ? `<div class="set-row"><div class="txt"><div class="t">History and state</div><div class="d mono">${esc(info.dataDir)}</div></div><button class="btn sm" data-action="open-data-folder">${icon("ext", 13)} Open folder</button></div>` : ""}
    </div>

    <div class="section-title"><h2>About</h2></div>
    <div class="card">
      <div class="card-pad row">
        <div style="width:44px;height:44px">${brandMark(44)}</div>
        <div class="grow"><b>Rustash</b> ${esc(info.version)}<div class="muted small">One-way mirror backups for Windows and Linux. Built with Rust + Tauri.</div>
          <div class="muted small" style="margin-top:2px">Cloud transfers to iCloud Drive will be powered by rclone.</div></div>
        <button class="btn sm ghost" data-action="licenses">Licenses</button>
      </div>
    </div>
  </div>`;
}

export function licensesBody(): string {
  return `<div class="stack-sm">
    <p style="margin-top:0"><b>Rustash</b> is free software under the <b>MIT</b> or <b>Apache-2.0</b> licence, at your option.</p>
    <p class="muted">It is built on open-source components, including:</p>
    <ul class="small" style="margin:0;padding-left:18px;line-height:1.7">
      <li><b>Tauri</b> (MIT / Apache-2.0): desktop app shell</li>
      <li><b>rusqlite</b> + <b>SQLite</b> (MIT; SQLite is public domain): run history</li>
      <li><b>ignore</b>, <b>globset</b> (MIT / Unlicense): exclusion rules</li>
      <li><b>toml</b>, <b>toml_edit</b>, <b>serde</b> (MIT / Apache-2.0): configuration</li>
      <li><b>blake3</b> (CC0 / Apache-2.0): checksums</li>
      <li><b>rclone</b> (MIT): iCloud Drive transfers, bundled as a separate program from Phase 3</li>
    </ul>
    <p class="muted small" style="margin-bottom:0">Each release ships the full third-party notices alongside the program.</p>
  </div>`;
}
