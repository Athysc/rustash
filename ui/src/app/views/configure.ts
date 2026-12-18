// Accounts (sign-ins, quota, vault), Automation (script builder) and
// Settings (mockup: viewAccounts, viewAutomation, viewSettings).
import { bytes, esc, fmt } from "../../lib/format";
import type { AccountView, CloudKind } from "../../services/types";
import { brandMark, icon } from "../../ui/icons";
import { EXIT_CODES, SCRIPT_NAME, SHELLS, oneLiner, snippet } from "../snippets";
import { CLOUD, DEST, S, account, included, provOn, sources, ui } from "../state";
import { destIcon, pill } from "./common";
import { providerRows } from "./dashboard";
import { clampDepth } from "../selection";

const keyringName = (): string => (S.info?.platform === "windows" ? "Windows Credential Manager" : S.accounts?.vault.keyringName || "the system keyring");

function acctCard(k: CloudKind): string {
  const users = sources()
    .filter((s) => s.targets.some((t) => t.kind === k))
    .map((s) => s.name);
  const a = account(k);
  const ic = destIcon(k, { lg: true, tip: false });
  if (!a) return `<div class="acct" id="acct-${k}">${ic}<div style="min-width:0"><div class="t">${DEST[k].label}</div><div class="d muted">Loading…</div></div></div>`;
  if (k === "icloud") return icloudCard(a, users, ic);
  const label = k === "gdrive" ? "Sign in with Google" : "Sign in with Microsoft";
  const st =
    a.state === "signed_in" ? pill("ok", "Connected") : a.state === "needs_reauth" ? pill("err", "Sign in again") : a.configured ? pill("", "Not signed in") : pill("warn", "Not available in this build");
  let actions: string;
  if (!a.configured) actions = `<span data-tip="${esc(a.notConfiguredReason ?? "")}"><button class="btn sm" disabled>${label}</button></span>`;
  else if (a.state === "signed_in")
    actions = `<button class="btn sm" data-action="test-account" data-k="${k}">${icon("refresh", 13)} Test</button><button class="btn sm ghost danger" data-action="sign-out" data-k="${k}">Sign out</button>`;
  else if (a.state === "needs_reauth")
    actions = `<button class="btn sm primary" data-action="sign-in" data-k="${k}">Sign in again</button><button class="btn sm ghost danger" data-action="sign-out" data-k="${k}">Sign out</button>`;
  else actions = `<button class="btn sm primary" data-action="sign-in" data-k="${k}">${label}</button>`;
  const how = "OAuth token in the encrypted vault, refreshed automatically";
  const used = a.quotaUsed ?? 0;
  const total = a.quotaTotal ?? 0;
  const pct = total ? Math.min(100, (used / total) * 100) : 0;
  const quota =
    a.state === "signed_out"
      ? users.length
        ? `<div class="d" style="color:var(--warn)">${esc(users.join(", "))} use this destination: sign in to back them up</div>`
        : ""
      : `<div class="quota"><div class="progress ${pct > 85 ? "err" : ""}"><div style="width:${pct}%"></div></div><div class="lbl">${
          a.quotaUsed == null ? "Storage unknown" : total ? `${bytes(used)} of ${bytes(total)} used` : `${bytes(used)} used`
        } · used by ${users.length ? esc(users.join(", ")) : "no sources yet"}</div></div>`;
  const where = k === "onedrive" ? "Rustash only sees its own folder, <code>Apps/Rustash</code>." : "Rustash only sees the files it created.";
  return `<div class="acct" id="acct-${k}">${ic}
    <div style="min-width:0">
      <div class="t">${DEST[k].label} ${st}</div>
      <div class="d">${a.state === "signed_out" ? `${DEST[k].desc}. ${where}` : `${esc(a.account ?? "")} · ${how}`}</div>
      ${a.state === "needs_reauth" ? `<div class="d" style="color:var(--err)">${esc(a.lastError ?? "The provider no longer accepts this sign-in")}. Runs to ${DEST[k].label} stop with “Needs sign-in” until you sign in again.</div>` : ""}
      ${!a.configured && a.notConfiguredReason ? `<div class="d" style="color:var(--warn)">${esc(a.notConfiguredReason)}</div>` : ""}
      ${quota}
    </div>
    <div class="row">${actions}</div>
  </div>`;
}

/** iCloud: Apple ID + two-factor code; no quota; a ~30-day re-verify countdown. */
function icloudCard(a: AccountView, users: string[], ic: string): string {
  const k = "icloud";
  const t = a.trust;
  const st =
    a.state === "signed_in"
      ? t && t.state !== "ok"
        ? pill("warn", t.state === "due" ? "Re-verify due" : "Re-verify soon")
        : pill("ok", "Connected")
      : a.state === "needs_reauth"
        ? pill("err", "Re-verify needed")
        : a.configured
          ? pill("", "Not signed in")
          : pill("warn", "Not available in this build");
  let actions: string;
  if (!a.configured) actions = `<span data-tip="${esc(a.notConfiguredReason ?? "")}"><button class="btn sm" disabled>Sign in with Apple ID</button></span>`;
  else if (a.state === "signed_in")
    actions = `<button class="btn sm" data-action="test-account" data-k="${k}">${icon("refresh", 13)} Test</button><button class="btn sm" data-action="icloud-reverify">Re-verify</button><button class="btn sm ghost danger" data-action="sign-out" data-k="${k}">Disconnect</button>`;
  else if (a.state === "needs_reauth")
    actions = `<button class="btn sm primary" data-action="icloud-reverify">Re-verify</button><button class="btn sm ghost danger" data-action="sign-out" data-k="${k}">Disconnect</button>`;
  else actions = `<button class="btn sm primary" data-action="icloud-sign-in">Sign in with Apple ID</button>`;
  const left = t ? Math.max(0, Math.min(30, t.daysLeft)) : 0;
  const trust =
    a.state === "signed_in" && t
      ? `<div class="quota"><div class="progress ${t.state === "ok" ? "" : t.state === "due" ? "err" : "warn"}"><div style="width:${(left / 30) * 100}%"></div></div><div class="lbl">${esc(
          t.state === "due" ? "Re-verification due: Apple will ask for a new code" : t.daysLeft <= 1 ? "Re-verify within a day" : `Re-verify in ${t.daysLeft} days`,
        )} · used by ${users.length ? esc(users.join(", ")) : "no sources yet"}</div></div>`
      : a.state === "signed_out" && users.length
        ? `<div class="d" style="color:var(--warn)">${esc(users.join(", "))} use this destination: sign in to back them up</div>`
        : "";
  return `<div class="acct" id="acct-${k}">${ic}
    <div style="min-width:0">
      <div class="t">${DEST[k].label} ${st}</div>
      <div class="d">${a.state === "signed_out" ? `${DEST[k].desc}. Transfers run through a bundled helper (rclone) on this computer.` : `${esc(a.account ?? "")} · Apple ID, verified with a two-factor code`}</div>
      ${a.state === "needs_reauth" ? `<div class="d" style="color:var(--err)">${esc(a.lastError ?? "Apple asks for a new two-factor code")}. Runs to iCloud Drive stop with “Re-verify needed” until you re-verify.</div>` : ""}
      ${!a.configured && a.notConfiguredReason ? `<div class="d" style="color:var(--warn)">${esc(a.notConfiguredReason)}</div>` : ""}
      ${trust}
      <div class="d" style="margin-top:6px">${icon("info", 12)} Requires iCloud <b>Advanced Data Protection</b> to be off, and “Access iCloud Data on the Web” to be on.</div>
    </div>
    <div class="row">${actions}</div>
  </div>`;
}

function vaultCard(): string {
  const v = S.accounts?.vault;
  if (!v) return `<div class="card"><div class="card-pad muted">Loading…</div></div>`;
  const kr = keyringName();
  if (!v.exists)
    return `<div class="card">
      <div class="card-head">${icon("lock", 18)}<h3>Vault</h3>${pill("", "Not created yet")}
        <div style="margin-left:auto" class="row"><button class="btn sm" data-action="recovery-pass">Add recovery passphrase…</button></div></div>
      <div class="set-row"><div class="txt"><div class="t">${icon("shield", 14)} Encrypted at rest</div><div class="d">Created at your first sign-in: tokens live in <code>vault.bin</code> next to the history, encrypted with XChaCha20-Poly1305. ${v.keyringAvailable ? `The key is kept in ${esc(kr)}.` : "No system keyring was found, so you will choose a recovery passphrase."}</div></div></div>
    </div>`;
  const locked = !v.unlocked && !(v.keyringSlot && v.keyringHasKey);
  const keyMissing = v.keyringSlot && v.keyringHasKey === false;
  return `<div class="card">
      <div class="card-head">${icon(locked ? "lock" : "unlock", 18)}<h3>Vault</h3>${v.error ? pill("err", "Damaged") : locked ? pill("warn", "Locked") : pill("ok", "Unlocked")}
        <div style="margin-left:auto" class="row">
          ${locked && v.passphraseSlot ? `<button class="btn sm primary" data-action="unlock-vault">${icon("unlock", 14)} Unlock…</button>` : ""}
          <button class="btn sm" data-action="recovery-pass">${v.passphraseSlot ? "Change recovery passphrase…" : "Add recovery passphrase…"}</button>
          <button class="btn sm" data-action="export-vault" ${locked ? "disabled" : ""}>${icon("download", 13)} Back up…</button>
        </div></div>
      ${v.error ? `<div style="padding:14px 18px 0"><div class="banner err">${icon("alert", 16)}<div class="grow"><b>The vault cannot be read</b>${esc(v.error)}</div></div></div>` : ""}
      ${keyMissing ? `<div style="padding:14px 18px 0"><div class="banner err">${icon("alert", 16)}<div class="grow"><b>The vault key is missing from ${esc(kr)}</b>${v.passphraseSlot ? "Unlock with your recovery passphrase; then turn the keyring switch off and on to store the key again." : "Without a recovery passphrase the sign-ins cannot be recovered: sign in again to start a new vault."}</div></div></div>` : ""}
      ${v.passphraseSlot ? "" : `<div style="padding:14px 18px 0"><div class="banner warn">${icon("alert", 16)}<div class="grow"><b>No recovery passphrase</b>The vault key lives only in ${esc(kr)}. Add a passphrase in case the keyring is reset or you move to another computer.</div></div></div>`}
      <div class="set-row"><div class="txt"><div class="t">${icon("shield", 14)} Encrypted at rest</div><div class="d">Tokens live in <code>vault.bin</code> next to the history, encrypted with XChaCha20-Poly1305${v.keyringSlot ? `; the key is kept in ${esc(kr)}` : ""}${v.passphraseSlot ? `${v.keyringSlot ? " and" : ";"} can also be unlocked with your recovery passphrase (Argon2id)` : ""}. The config file never holds secrets.</div></div></div>
      <div class="set-row"><div class="txt"><div class="t">Unlock automatically with ${esc(kr)}</div><div class="d">Recommended. The app and your scripts run without prompts. Turn off to type the recovery passphrase each session${v.passphraseSlot ? "" : " (add one first)"}.</div></div>
        <label class="switch"><input type="checkbox" id="keyring-sw" data-change="keyring" ${v.keyringSlot ? "checked" : ""} ${(!v.keyringSlot && !v.keyringAvailable) || (v.keyringSlot && !v.passphraseSlot) || locked ? "disabled" : ""} aria-label="Unlock automatically with ${esc(kr)}"><span></span></label></div>
      <div class="set-row"><div class="txt"><div class="t">Scripts and scheduled runs</div><div class="d">With the keyring they need nothing extra. Without it, pass the passphrase through a command: <code>rustash --passphrase-command "…" run</code> or <code>RUSTASH_PASSPHRASE_COMMAND</code>.</div></div></div>
    </div>`;
}

export function viewAccounts(): string {
  const shown = CLOUD.filter(provOn);
  return `<div class="page">
    <div class="page-head"><div><h1>Accounts &amp; credentials</h1><p>Cloud sign-ins used as destinations. Secrets are always stored encrypted, never in the config file.</p></div></div>
    <div class="section-title" style="margin-top:0"><h2>Cloud accounts</h2><span class="muted">One account per provider · <button class="link-btn" data-action="go" data-view="settings">Choose providers</button></span></div>
    <div class="card" style="margin-bottom:8px">${
      shown.length
        ? shown.map(acctCard).join("")
        : `<div class="list-empty" style="padding:26px">No cloud providers are enabled. Local folders and drives always work. <button class="link-btn" data-action="go" data-view="settings">Enable providers in Settings</button></div>`
    }</div>
    <div class="section-title"><h2>Credential vault</h2><span class="muted">Where sign-ins are kept</span></div>
    ${vaultCard()}
    <p class="muted small" style="margin-top:12px">${icon("info", 13)} Local folders need no credentials. Network shares use your system's own sign-in. Command line: <code>rustash account status</code>, <code>rustash vault status</code>.</p>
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
        <p class="muted small" style="margin:0">${icon("info", 12)} ${
          S.snap!.settings.deletionLimit
            ? `Over the deletion limit (${fmt(S.snap!.settings.maxDeleteCount)} files or ${S.snap!.settings.maxDeletePercent}%), a terminal asks once: <code>[y/N]</code>. With no terminal to ask (scheduled or piped), deletions are skipped for those sources (copies still run) and the exit code is 5, unless you pass <code>--yes</code>.`
            : "The deletion limit is off (Settings → Mirror behaviour): runs never stop to ask before deleting, in a terminal or not."
        }</p>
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
      <div class="set-row"><div class="txt"><div class="t" id="lbl-limit">${icon("shield", 14)} Deletion limit</div><div class="d" id="desc-limit">${
        st.deletionLimit
          ? "If a run would delete more files than this from a destination, or more than this share of it, Rustash asks once. After you confirm, the rest of that run's deletions go ahead."
          : `<span style="color:var(--warn)">Off: runs never stop to ask, however many files they would delete${st.deletionMode === "trash" ? " (removed files still go to the trash folder)" : ""}.</span> A missing or empty source still stops a run.`
      }</div></div>
        <input class="input w-num" type="number" min="0" step="50" id="set-count" data-change="setting-num" data-k="maxDeleteCount" value="${st.maxDeleteCount}" aria-label="Deletion limit (files)" ${st.deletionLimit ? "" : "disabled"}><span class="muted small">files or</span>
        <input class="input w-num" type="number" min="0" max="100" id="set-pct" data-change="setting-num" data-k="maxDeletePercent" value="${st.maxDeletePercent}" aria-label="Deletion limit (percent)" style="width:70px" ${st.deletionLimit ? "" : "disabled"}><span class="muted small">%</span>
        <label class="switch"><input type="checkbox" id="set-limit" data-change="setting-bool" data-k="deletionLimit" ${st.deletionLimit ? "checked" : ""} aria-labelledby="lbl-limit" aria-describedby="desc-limit"><span></span></label></div>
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
      <div class="set-row"><div class="txt"><div class="t" id="lbl-depth">Source tree depth</div><div class="d" id="desc-depth">How many folder levels the “What to back up” tree shows when you edit a source (1–8). Deeper folders appear as one item for everything inside them.</div></div>
        <input class="input w-num" type="number" min="1" max="8" step="1" id="set-depth" data-change="setting-num" data-k="sourceTreeDepth" value="${clampDepth(st.sourceTreeDepth)}" aria-labelledby="lbl-depth" aria-describedby="desc-depth" style="width:70px"><span class="muted small">levels</span></div>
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

    <div class="section-title"><h2>Desktop</h2></div>
    <div class="card">
      <div class="set-row"><div class="txt"><div class="t" id="lbl-notif">${icon("bell", 14)} Notifications</div><div class="d" id="desc-notif">When the window is in the background: run finished or failed, deletions waiting for your answer, a sign-in that expired, iCloud re-verify reminders.</div></div>
        <label class="switch"><input type="checkbox" id="set-notif" data-change="setting-bool" data-k="notifications" ${st.notifications ? "checked" : ""} aria-labelledby="lbl-notif" aria-describedby="desc-notif"><span></span></label></div>
      <div class="set-row"><div class="txt"><div class="t" id="lbl-tray">Tray icon</div><div class="d" id="desc-tray">Open Rustash, see the last run and start Run all from the ${isWin ? "notification area" : "tray (needs a tray in your panel, e.g. Waybar's)"}.</div></div>
        <label class="switch"><input type="checkbox" id="set-tray" data-change="setting-bool" data-k="tray" ${st.tray ? "checked" : ""} aria-labelledby="lbl-tray" aria-describedby="desc-tray"><span></span></label></div>
      <div class="set-row"><div class="txt"><div class="t" id="lbl-ctt">Keep running when the window is closed</div><div class="d" id="desc-ctt">Closing the window hides it to the tray; quit from the tray menu. Runs never start on their own: schedule them with the command line (see Automation).</div></div>
        <label class="switch"><input type="checkbox" id="set-ctt" data-change="setting-bool" data-k="closeToTray" ${st.closeToTray ? "checked" : ""} ${st.tray ? "" : "disabled"} aria-labelledby="lbl-ctt" aria-describedby="desc-ctt"><span></span></label></div>
      <div class="set-row"><div class="txt"><div class="t">Log files</div><div class="d mono">${esc(info.logDir ?? "not available")}</div><div class="d">${info.logError ? `<span style="color:var(--err)">${esc(info.logError)}</span>` : "One file per day for the app and for command-line runs, kept 14 days. Tokens and passwords are never written. Command line: <code>--log-file</code>; folder: <code>RUSTASH_LOG_DIR</code>; detail: <code>RUSTASH_LOG=debug</code>."}</div></div>
        ${info.logDir ? `<button class="btn sm" data-action="open-log-folder">${icon("ext", 13)} Open folder</button>` : ""}</div>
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
          <div class="muted small" style="margin-top:2px">Google Drive and OneDrive through their official APIs; iCloud Drive transfers run through a bundled rclone helper.</div></div>
        ${info.updater ? `<button class="btn sm" data-action="check-update">${icon("download", 13)} Check for updates</button>` : ""}
        <button class="btn sm ghost" data-action="licenses">Licenses</button>
      </div>
      ${info.updater ? "" : `<div class="card-body small muted" style="border-top:1px solid var(--border)">${isWin ? "Updates: download the new installer from the Rustash website; it keeps your settings." : "Updates come from your package manager (AUR) or a new AppImage."}</div>`}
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
      <li><b>RustCrypto</b> chacha20poly1305, argon2, sha2, md-5 (MIT / Apache-2.0): the credential vault and checksums</li>
      <li><b>keyring</b> (MIT / Apache-2.0): system keyring access</li>
      <li><b>ureq</b>, <b>rustls</b> (MIT / Apache-2.0 / ISC): HTTPS to Google Drive and OneDrive</li>
      <li><b>rclone</b> (MIT): iCloud Drive transfers, bundled as a separate helper program (its licence and notices ship with it)</li>
    </ul>
    <p class="muted small" style="margin-bottom:0">Each release ships the full third-party notices alongside the program.</p>
  </div>`;
}
