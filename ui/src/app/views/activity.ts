// Run view, dry-run preview and the single deletion-limit dialog, all fed by
// real engine events (mockup: viewActivity, openDryRun, openLimitConfirm).
import { ago, bytes, dur, esc, fmt, hm, plural, ts } from "../../lib/format";
import { icon } from "../../ui/icons";
import { DEST, S, describeTrip, live, type JobView, type RunView } from "../state";
import { destIcon, jobProgress, JOB_STATUS, pill, runPill } from "./common";
import { runAllButtons } from "./dashboard";
import { historyTable } from "./history";

/** Seconds without any run event before the status bar says so (src-tauri `STALL_AFTER`). */
export const STALL_SECS = 30;

/** Destination name for plain text: "iCloud Drive", or the local folder path. */
function destName(j: JobView): string {
  return j.kind === "local" ? j.location || "the local folder" : DEST[j.kind].label;
}

/** What a job is doing right now, in one plain sentence (no HTML). */
export function jobActivity(j: JobView): string {
  const where = j.kind === "local" ? j.location : j.location || DEST[j.kind].label;
  if (j.trashing) return `Moving deleted files to the trash folder on ${destName(j)}…`;
  switch (j.phase) {
    case "connecting":
      return j.kind === "local" ? `Checking ${where}…` : `Connecting to ${destName(j)} (checking the sign-in)…`;
    case "listing":
      return j.kind === "icloud" ? `Reading what is already in ${where} (large iCloud folders can take minutes)…` : `Reading what is already in ${where}…`;
    case "preparing":
      return `Preparing ${where}…`;
    case "folders": {
      const total = j.phaseCount ?? 0;
      // iCloud and Google Drive: uploads made the folders that hold files; these are the empty ones.
      if (j.kind === "icloud") return `Creating empty folders on ${destName(j)}: ${fmt(j.foldersDone)} of ${fmt(total)} · iCloud makes them one at a time`;
      if (j.kind === "gdrive") return `Creating empty folders on ${destName(j)}: ${fmt(j.foldersDone)} of ${fmt(total)}`;
      return `Creating folders on ${destName(j)}: ${fmt(j.foldersDone)} of ${fmt(total)}`;
    }
    default:
      break;
  }
  if (j.stats || j.filesTotal) {
    const verb = j.kind === "local" ? "Copying to" : "Uploading to";
    const speed = j.speed > 0 ? `, ${bytes(j.speed)}/s` : "";
    return `${verb} ${destName(j)}: ${fmt(j.filesDone)}/${fmt(j.filesTotal)} files${speed}`;
  }
  return `Working on ${destName(j)}…`;
}

/** The run view's status bar: what is happening right now, in plain text.
 *  `tone` colours it ("" normal, "warn" waiting/stalled, "err", "ok"). */
export function statusLine(r: RunView, now = Date.now()): { text: string; tone: "" | "warn" | "err" | "ok"; title: string } {
  if (r.error) return { text: `Could not start: ${r.error}`, tone: "err", title: "" };
  const jobs = [...r.jobs.values()];
  if (r.finished) {
    const rep = r.report;
    if (!rep) return { text: "Finished.", tone: "", title: "" };
    const bad = rep.targets.filter((t) => ["failed", "unavailable", "sign_in_needed", "partial"].includes(t.status));
    const took = `in ${dur(r.finished - r.started)}`;
    if (rep.cancelled) return { text: `Cancelled after ${dur(r.finished - r.started)}. Files already copied are kept.`, tone: "warn", title: "" };
    if (bad.length) {
      const first = bad[0]!;
      const name = first.kind === "local" ? first.location : DEST[first.kind].label;
      return { text: `Finished ${took} with problems · ${name}: ${first.message ?? JOB_STATUS[first.status]?.[1] ?? first.status}`, tone: "err", title: first.message ?? "" };
    }
    return { text: `Finished ${took} · ${plural(rep.targets.length, "destination")} done.`, tone: "ok", title: "" };
  }
  const confirming = !!r.confirm && r.answered === null;
  if (confirming && !r.dry) return { text: "Waiting for you to confirm deletions…", tone: "warn", title: "" };

  // Destination types run side by side: lead with the first one still at
  // work (steady, unlike the latest event's), and name the others.
  const working = (j: JobView) => !!j.started && !j.done && !j.skipped;
  const running = jobs.filter(working).sort((a, b) => a.job - b.job);
  const latest = r.activeJob !== null ? r.jobs.get(r.activeJob) : undefined;
  const active = running[0] ?? latest;
  const scanning = r.sources.find((s) => s.scanning);
  let text: string;
  if (r.cancelling) text = "Stopping… nothing new is started; files already copied are kept.";
  else if (active && !active.done && !active.skipped) text = jobActivity(active);
  else if (active?.done && !jobs.some((j) => !j.done && !j.skipped && j.stats)) text = "Finishing…";
  else if (scanning) text = `Scanning ${scanning.name}… ${plural(scanning.scanFiles, "file")}`;
  else if (r.sources.some((s) => s.scanned)) text = "Planning…";
  else text = "Starting…";

  if (active && !active.done && !r.cancelling) {
    const others = running.filter((j) => j !== active && destName(j) !== destName(active));
    if (others.length) text += ` · also: ${[...new Set(others.map(destName))].join(", ")}`;
    // Same type as a running one: waits for it.
    const queued = jobs.filter((j) => j !== active && !j.started && !j.done && !j.skipped && j.stats);
    if (queued.length) text += ` · next: ${[...new Set(queued.map(destName))].join(", ")}`;
  }

  const idle = Math.floor((now - r.lastEvent) / 1000);
  if (r.stall || idle >= STALL_SECS) {
    const stalled = r.stall?.job != null ? r.jobs.get(r.stall.job) : undefined;
    const who = stalled && !stalled.done ? destName(stalled) : active && !active.done ? destName(active) : "the run";
    const detail = r.stall?.detail ?? [];
    const head = `Waiting for ${who} — no progress for ${dur(idle * 1000)}`;
    return {
      text: `${head} · ${text}${detail.length ? ` · ${detail[detail.length - 1]}` : ""}`,
      tone: "warn",
      title: [head, text, ...detail].join("\n"),
    };
  }
  return { text, tone: "", title: "" };
}

function statusBar(r: RunView): string {
  const st = statusLine(r);
  const ic = st.tone === "err" ? "alert" : st.tone === "warn" ? "alert" : st.tone === "ok" ? "check" : "activity";
  return `<div class="run-status ${st.tone}" role="status" aria-live="polite"${st.title ? ` title="${esc(st.title)}"` : ""}>${icon(ic, 13)}<span class="ellipsis">${esc(st.text)}</span></div>`;
}

export function jobsOf(r: RunView, source: string): JobView[] {
  return [...r.jobs.values()].filter((j) => j.source === source).sort((a, b) => a.job - b.job);
}

function overall(r: RunView): number {
  const jobs = [...r.jobs.values()].filter((j) => !j.skipped);
  if (!jobs.length) return r.finished ? 100 : 0;
  return jobs.reduce((a, j) => a + jobProgress(j), 0) / jobs.length;
}

function stats(r: RunView) {
  let files = 0,
    b = 0,
    speed = 0;
  for (const j of r.jobs.values()) {
    files += j.done ? j.done.copied + j.done.updated + j.done.trashed : j.filesDone;
    b += j.done ? j.done.bytes : j.bytesDone;
    if (!j.done && !j.skipped) speed += j.speed;
  }
  return { files, b, speed };
}

function runStats(r: RunView): string {
  const s = stats(r);
  const el = (r.finished ?? Date.now()) - r.started;
  const cell = (k: string, v: string) => `<div class="stat" style="padding:0"><div class="k">${k}</div><div class="v num" style="font-size:17px">${v}</div></div>`;
  return (
    cell("Files changed", fmt(s.files)) +
    cell("Transferred", bytes(s.b)) +
    cell("Speed", r.finished || r.confirm ? "—" : `${bytes(s.speed)}/s`) +
    cell("Elapsed", dur(el))
  );
}

function phaseText(r: RunView, source: string): string {
  const src = r.sources.find((s) => s.name === source);
  if (!src) return "";
  if (src.locked) return `${icon("terminal", 12)} Being backed up from the terminal (${esc(src.locked)}); skipped.`;
  if (src.guard) return `${icon("alert", 12)} ${esc(src.guard)}`;
  if (src.scanning) return `${icon("search", 12)} Scanning ${esc(src.path)}… ${fmt(src.scanFiles)} files`;
  const jobs = jobsOf(r, source);
  if (r.confirm && r.answered === null && !r.finished && jobs.some((j) => j.tripped)) return `${icon("alert", 12)} Waiting for you to confirm deletions…`;
  const busy = jobs.find((j) => !j.done && !j.skipped && (j.phase || j.trashing));
  if (busy) return `${icon(busy.phase === "connecting" || busy.phase === "listing" ? "search" : "folder", 12)} ${esc(jobActivity(busy))}`;
  const cur = jobs.find((j) => !j.done && j.current);
  if (cur) return `${icon("file", 12)} ${esc(cur.current)}`;
  if (jobs.length && jobs.every((j) => j.done || j.skipped)) {
    const st = jobs.map((j) => j.done?.status ?? j.skipped?.status);
    if (st.every((s) => s === "ok")) return r.dry ? "Planned. Nothing was changed." : "All destinations are an exact mirror.";
    if (st.includes("deletes_skipped")) return "Deletions skipped (over the limit). New and changed files were copied.";
    if (st.includes("cancelled")) return "Cancelled. Files already copied are kept.";
    return "Finished with problems; see each destination.";
  }
  if (src.scanned) return `Scanned ${fmt(src.scanned.files)} files (${bytes(src.scanned.bytes)}) · ${fmt(src.scanned.excluded)} excluded. Planning…`;
  return "Waiting…";
}

function sourcePill(r: RunView, source: string): string {
  const src = r.sources.find((s) => s.name === source);
  const jobs = jobsOf(r, source);
  if (src?.locked) return pill("warn", "Running elsewhere");
  if (src?.guard) return pill("warn", "Stopped safely");
  if (r.confirm && r.answered === null && !r.finished && jobs.some((j) => j.tripped)) return pill("warn running", "Needs confirmation");
  if (!jobs.length || jobs.some((j) => !j.done && !j.skipped)) return r.finished ? pill("", "Stopped") : pill("accent running", r.dry ? "Planning" : "Running");
  const st = jobs.map((j) => j.done?.status ?? j.skipped!.status);
  if (st.some((s) => ["failed", "unavailable", "sign_in_needed"].includes(s))) return pill("err", "Failed");
  if (st.some((s) => ["partial", "deletes_skipped", "guarded", "locked"].includes(s))) return pill("warn", "Warnings");
  if (st.some((s) => s === "cancelled")) return pill("", "Cancelled");
  return pill("ok", r.dry ? "Planned" : "Success");
}

function destSub(r: RunView, j: JobView): string {
  if (j.skipped) return esc(j.skipped.reason);
  const d = j.done;
  if (d && !["ok", "deletes_skipped", "partial"].includes(d.status)) return esc(d.message ?? JOB_STATUS[d.status]?.[1] ?? d.status);
  const st = j.stats;
  const trashWord = S.snap?.settings.deletionMode === "permanent" ? "deleted" : "to trash";
  if (d) {
    const parts = `+${fmt(d.copied)} copied · ~${fmt(d.updated)} updated · −${fmt(d.trashed)} ${trashWord}`;
    const extra = d.status === "partial" ? ` · <span style="color:var(--warn)">${fmt(d.failed)} failed</span>` : d.status === "deletes_skipped" ? " · deletions skipped" : "";
    return parts + extra + (d.issues.length ? ` · ${fmt(d.issues.length)} warning${d.issues.length === 1 ? "" : "s"}` : "");
  }
  if (!st) return "Planning…";
  const plan = `${fmt(j.filesDone)} of ${fmt(st.copy + st.update)} files · ${bytes(j.bytesDone)} of ${bytes(st.bytes)} · ${fmt(st.trash_files)} ${trashWord}`;
  return plan + (j.speed > 0 && !r.confirm ? ` · ${bytes(j.speed)}/s` : "");
}

function destPct(j: JobView): string {
  if (j.skipped) return `<span class="muted">Skipped</span>`;
  if (j.done) {
    const [cls, label] = JOB_STATUS[j.done.status] ?? ["", j.done.status];
    if (j.done.status === "ok") return `<span style="color:var(--ok)">${icon("check", 14)} Done</span>`;
    if (cls === "err") return `<span style="color:var(--err)">${icon("x", 14)} ${esc(label)}</span>`;
    return `<span style="color:var(--warn)">${esc(label)}</span>`;
  }
  return Math.floor(jobProgress(j)) + "%";
}

function runCards(r: RunView): string {
  return r.sources
    .map((s, i) => {
      const jobs = jobsOf(r, s.name);
      return `<div class="card run-source" id="rs-${i}">
      <div class="card-head">${icon("folder", 16)}<h3>${esc(s.name)}</h3><span class="muted small mono">${esc(s.path)}</span><span style="margin-left:auto">${sourcePill(r, s.name)}</span></div>
      ${jobs
        .map((j) => {
          const st = j.done?.status ?? j.skipped?.status;
          const cls = st === "ok" ? "ok" : st && ["failed", "unavailable"].includes(st) ? "err" : "";
          return `<div class="run-dest">
        ${destIcon(j.kind, { tip: false })}
        <div style="min-width:0"><div style="font-weight:600">${esc(j.kind === "local" ? "Local" : DEST[j.kind].label)}</div><div class="muted small mono ellipsis" title="${esc(j.location)}">${esc(j.location)}</div></div>
        <div><div class="progress thin ${cls}"><div style="width:${jobProgress(j)}%"></div></div><div class="sub ${cls === "err" ? "err" : ""}">${destSub(r, j)}</div></div>
        <div class="pct">${destPct(j)}</div>
      </div>`;
        })
        .join("")}
      <div class="current-file">${phaseText(r, s.name)}</div>
    </div>`;
    })
    .join("");
}

export function viewActivity(): string {
  const r = live.run;
  const ext = S.poll?.externalRuns ?? [];
  const extHtml = ext.length
    ? `<div class="section-title"><h2>Running from the terminal</h2><span class="muted">Updates every few seconds</span></div>
      <div class="card">${ext
        .map(
          (x) => `<div class="set-row"><div class="txt"><div class="t">${icon("terminal", 14)} ${x.dry_run ? "Dry run" : "Backup"} · ${esc(x.scope.replace("_", " "))}</div>
          <div class="d">Started ${esc(ago(ts(x.started_at)))} (${esc(hm(ts(x.started_at)))}) by <code>rustash</code>${Object.values(S.poll?.locks ?? {}).length ? ` · ${esc(Object.values(S.poll!.locks).join(", "))}` : ""}. Results appear in History when it finishes.</div></div>${runPill("running")}</div>`,
        )
        .join("")}</div>`
    : "";
  if (!r) {
    const recent = S.history.slice(0, 5);
    return `<div class="page">
      <div class="page-head"><div><h1>Activity</h1><p>Live progress appears here while a run is going.</p></div>
        <div class="actions">${runAllButtons()}</div></div>
      ${
        ext.length
          ? extHtml
          : `<div class="card empty" style="padding:36px"><div class="ill" style="width:60px;height:60px;border-radius:16px">${icon("activity", 28)}</div>
        <h2>Nothing running</h2><p>Start a run from the dashboard, or from a terminal with <code>rustash run</code>.</p></div>`
      }
      <div class="section-title"><h2>Recent runs</h2><button class="link-btn small" data-action="go" data-view="history">View all history</button></div>
      <div class="card">${historyTable(recent, true)}</div>
    </div>`;
  }
  const pct = overall(r);
  const failed = r.report ? r.report.targets.some((t) => ["failed", "unavailable", "partial"].includes(t.status)) : false;
  const head = r.error
    ? "Run could not start"
    : r.finished
      ? r.report?.cancelled
        ? "Run cancelled"
        : failed
          ? "Run finished with errors"
          : r.report && r.report.exit_code !== 0
            ? "Run finished with warnings"
            : "Run complete"
      : `${r.cancelling ? "Stopping" : "Mirroring"} ${r.sources.length || ""} source${r.sources.length === 1 ? "" : "s"}…`;
  const deletionsNote =
    r.report?.deletes_confirmed === false
      ? `<div class="banner warn" style="margin-bottom:16px">${icon("alert", 18)}<div class="grow"><b>Deletions were skipped</b>New and changed files were copied; nothing over the limit was deleted. Review with a dry run, then run again and confirm.</div></div>`
      : "";
  return `<div class="page">
    <div class="page-head">
      <div><h1>${head}</h1><p>${esc(r.label)} · started ${hm(r.started)} · ${dur((r.finished ?? Date.now()) - r.started)} elapsed${r.runId ? ` · run #${r.runId}` : ""}</p></div>
      <div class="actions">${
        r.finished
          ? `<button class="btn" data-action="go" data-view="history">${icon("history")} View in history</button><button class="btn primary" data-action="go" data-view="dashboard">Back to dashboard</button>`
          : cancelButton(r)
      }</div>
    </div>
    ${r.error ? `<div class="banner err" style="margin-bottom:16px">${icon("alert", 18)}<div class="grow"><b>Nothing was changed</b>${esc(r.error)}</div></div>` : ""}
    ${r.finished && failed ? `<div class="banner err" style="margin-bottom:16px">${icon("alert", 18)}<div class="grow"><b>Some destinations had problems</b>Other destinations completed normally. Fix the issue and run again; only remaining changes are copied.</div></div>` : ""}
    ${deletionsNote}
    <div class="card card-pad" style="margin-bottom:16px">
      <div class="row" style="margin-bottom:10px"><b>Overall</b><span class="grow"></span><span class="num">${Math.floor(pct)}%</span></div>
      <div class="progress ${r.finished ? (failed || r.error ? "err" : r.report?.cancelled ? "" : "ok") : ""}"><div style="width:${pct}%"></div></div>
      <div class="grid-4" style="margin-top:14px">${runStats(r)}</div>
    </div>
    ${runCards(r)}
    ${
      r.warnings.length
        ? `<div class="card" style="margin-top:16px"><div class="card-head"><h3>${icon("alert", 15)} Warnings</h3><span class="muted small">${fmt(r.warnings.length)}${r.warnings.length >= 200 ? "+" : ""} · all are kept in History</span></div>
      <div class="change-list" style="padding:12px 16px;max-height:220px;overflow:auto">${r.warnings
        .slice(0, 60)
        .map((w) => `<div><span class="x">${esc(w.source)}</span> ${esc(w.path ?? "")} — ${esc(w.message)}</div>`)
        .join("")}</div></div>`
        : ""
    }
    ${extHtml}
    ${statusBar(r)}
  </div>`;
}

/* ---------- dry run (modal) ---------- */
export function dryRunBody(r: RunView): string {
  const limit = S.snap!.settings;
  const tripped = [...r.jobs.values()].filter((j) => j.tripped);
  const scanning = r.sources.filter((s) => s.scanning);
  const intro = r.error
    ? `<div class="banner err">${icon("alert", 18)}<div class="grow"><b>Dry run could not start</b>${esc(r.error)}</div></div>`
    : r.finished
      ? `<p class="muted" style="margin-top:0">Nothing has been changed. This is exactly what a real run would do right now.</p>`
      : `<div style="margin-bottom:14px"><p class="muted" style="margin-top:0">${scanning.length ? `Scanning ${esc(scanning.map((s) => s.name).join(", "))}… ${fmt(scanning.reduce((a, s) => a + s.scanFiles, 0))} files so far` : "Planning…"}</p><div class="progress indet"><div></div></div></div>`;
  const trippedBanner = tripped.length
    ? `<div class="banner warn" style="margin-bottom:14px">${icon("alert", 18)}<div class="grow"><b>A real run will ask you once first</b>
      ${tripped.map((j) => `<b style="display:inline">${esc(j.source)}</b> → ${esc(j.location)}: ${esc(describeTrip(j.tripped!))}`).join("; ")}.
      Your limit is ${fmt(limit.maxDeleteCount)} files or ${limit.maxDeletePercent}% of a destination. After you confirm, the rest of that run's deletions go ahead${limit.deletionMode === "trash" ? `; removed files go to <code>.rustash/trash</code> (kept ${limit.trashRetentionDays} days)` : ""}.</div></div>`
    : "";
  const cards = r.sources
    .map((s) => {
      const jobs = jobsOf(r, s.name);
      const sum = jobs.reduce(
        (a, j) => ({ add: a.add + (j.stats?.copy ?? 0), upd: a.upd + (j.stats?.update ?? 0), del: a.del + (j.stats?.trash_files ?? 0), b: a.b + (j.stats?.bytes ?? 0) }),
        { add: 0, upd: 0, del: 0, b: 0 },
      );
      const sample = jobs.find((j) => j.samples && j.stats);
      const sm = sample?.samples;
      const st = sample?.stats;
      return `<div class="card" style="margin-bottom:12px">
      <div class="card-head">${icon("folder", 16)}<h3>${esc(s.name)}</h3><span class="muted small mono">${esc(s.path)}</span>
        <span style="margin-left:auto" class="small"><span style="color:var(--ok)">+${fmt(sum.add)}</span> · <span style="color:var(--accent-text)">~${fmt(sum.upd)}</span> · <span style="color:var(--err)">−${fmt(sum.del)}</span> · ${bytes(sum.b)}</span></div>
      ${s.guard ? `<div class="banner warn" style="margin:12px 16px 0">${icon("alert", 16)}<div class="grow">${esc(s.guard)}</div></div>` : ""}
      ${s.locked ? `<div class="banner info" style="margin:12px 16px 0">${icon("terminal", 16)}<div class="grow">Running from the terminal (${esc(s.locked)}).</div></div>` : ""}
      ${s.scanned ? `<div class="muted small" style="padding:10px 16px 0">${fmt(s.scanned.files)} files (${bytes(s.scanned.bytes)}) in the source · ${fmt(s.scanned.excluded)} excluded</div>` : ""}
      <table class="table"><thead><tr><th>Destination</th><th class="r">Add</th><th class="r">Update</th><th class="r">Delete</th><th class="r">Transfer</th><th>Note</th></tr></thead><tbody>
        ${
          jobs
            .map(
              (j) => `<tr><td><div class="row">${destIcon(j.kind, { tip: false })}<div><div>${esc(j.kind === "local" ? "Local" : DEST[j.kind].label)}</div><div class="muted small mono">${esc(j.location)}</div></div></div></td>
          ${
            j.stats
              ? `<td class="r num" style="color:var(--ok)">${fmt(j.stats.copy)}</td><td class="r num">${fmt(j.stats.update)}</td>
          <td class="r num" style="color:${j.tripped?.kind === "deletion_limit" ? "var(--err);font-weight:700" : "inherit"}">${fmt(j.stats.trash_files)}</td><td class="r num">${bytes(j.stats.bytes)}</td>
          <td>${j.tripped ? pill("warn", j.tripped.kind === "deletion_limit" ? "Over the limit" : "Will ask first") : j.stats.copy + j.stats.update + j.stats.trash_files ? pill("ok", "Ready") : pill("ok", "Up to date")}</td>`
              : `<td colspan="4"></td><td>${j.skipped ? `<span class="small muted">${esc(j.skipped.reason)}</span>` : pill("", "Planning…")}</td>`
          }</tr>`,
            )
            .join("") || `<tr><td colspan="6" class="muted">${r.finished ? "No destinations ran." : "Waiting…"}</td></tr>`
        }
      </tbody></table>
      ${
        sm && st
          ? `<div style="padding:12px 16px"><div class="label" style="margin-bottom:6px">Sample of planned changes${jobs.filter((j) => j.stats).length > 1 ? ` (${esc(sample!.location)})` : ""}</div>
        <div class="change-list">
          ${sm.copy.map((f) => `<div><span class="a">+ add   </span>${esc(f)}</div>`).join("")}
          ${st.copy > sm.copy.length ? `<div class="muted">… and ${fmt(st.copy - sm.copy.length)} more new files</div>` : ""}
          ${sm.update.map((f) => `<div><span class="u">~ update</span>${esc(f)}</div>`).join("")}
          ${st.update > sm.update.length ? `<div class="muted">… and ${fmt(st.update - sm.update.length)} more updates</div>` : ""}
          ${sm.trash.map((f) => `<div><span class="x">− trash </span>${esc(f)}</div>`).join("")}
          ${st.trash_files > sm.trash.length ? `<div class="muted">… ${fmt(st.trash_files)} files to remove in total</div>` : ""}
          ${!sm.copy.length && !sm.update.length && !sm.trash.length ? '<div class="muted">No changes: the destination is already an exact mirror.</div>' : ""}
        </div></div>`
          : ""
      }
    </div>`;
    })
    .join("");
  return intro + trippedBanner + cards;
}

/** The run's Cancel button. A stable id keeps keyboard focus on it across
 *  the re-renders of a busy run; once pressed it says "Stopping…". */
export function cancelButton(r: RunView): string {
  return `<button class="btn danger" id="run-cancel" data-action="cancel-run" ${r.cancelling ? "disabled" : ""}>${icon("stop", 14)} ${r.cancelling ? "Stopping…" : "Cancel run"}</button>`;
}

export function dryRunFoot(r: RunView): string {
  const took = r.finished ? `Dry run took ${dur(r.finished - r.started)}${r.runId ? ` · saved in History as run #${r.runId}` : ""}` : "Nothing is changed by a dry run.";
  const canRun = r.finished && !r.error && [...r.jobs.values()].some((j) => j.stats);
  return `<span class="left">${took}</span>
    ${r.finished ? "" : `<button class="btn" id="dry-stop" data-action="cancel-run" ${r.cancelling ? "disabled" : ""}>${r.cancelling ? "Stopping…" : "Stop"}</button>`}
    <button class="btn" data-action="close-modal">Close</button>
    <button class="btn primary" data-action="dry-to-run" ${canRun ? "" : "disabled"}>${icon("play", 13)} Run for real</button>`;
}

/* ---------- the single deletion-limit question (D5) ---------- */
export function confirmBody(r: RunView): string {
  const jobs = r.confirm ?? [];
  const settings = S.snap!.settings;
  const limitJobs = jobs.filter((j) => j.reason.kind === "deletion_limit");
  const total = limitJobs.reduce((a, j) => a + (j.reason.kind === "deletion_limit" ? j.reason.files : 0), 0);
  const where = settings.deletionMode === "trash" ? `Deleted files are moved to <code>.rustash/trash</code> on each destination and kept for ${settings.trashRetentionDays} days.` : `<b style="display:inline">Deletion mode is permanent:</b> files are deleted, not moved to a trash folder.`;
  return `${
    limitJobs.length
      ? `<p style="margin-top:0">This run wants to delete <b>${fmt(total)} files</b>. Your limit is ${fmt(settings.maxDeleteCount)} files or ${settings.maxDeletePercent}% of a destination.</p>`
      : `<p style="margin-top:0">Some destination folders already hold files that Rustash did not put there.</p>`
  }
    <div class="stack-sm" style="margin-bottom:12px">${jobs
      .map((j) => {
        const sample = r.jobs.get(j.job)?.samples?.trash ?? [];
        return `<details class="disclosure trip"><summary>${icon("chevR", 14, "chev")}<span class="trip-text"><span class="trip-where"><b>${esc(j.source)}</b> → <span class="mono small trip-loc" title="${esc(j.location)}">${esc(j.location)}</span></span><span class="trip-why">${esc(describeTrip(j.reason))}</span></span></summary>
        <div class="disc-body"><div class="change-list">${sample.length ? sample.map((f) => `<div><span class="x">− trash </span>${esc(f)}</div>`).join("") : '<div class="muted">No files listed.</div>'}${sample.length && j.reason.kind === "deletion_limit" && j.reason.files > sample.length ? `<div class="muted">… ${fmt(j.reason.files)} files in total</div>` : ""}</div></div></details>`;
      })
      .join("")}</div>
    <p class="muted">${where} If you continue, all remaining deletions in this run go ahead without asking again.</p>
    <p class="muted small" style="margin-bottom:0"><b>Skip deletions:</b> new and changed files are still copied; nothing over the limit is deleted this run${jobs.some((j) => j.reason.kind !== "deletion_limit") ? ", and folders Rustash did not create are left untouched" : ""}.</p>`;
}

export function confirmFoot(): string {
  return `<span class="left"><button class="link-btn" data-action="limit-review">Review in dry run</button></span>
    <button class="btn" data-action="limit-skip">Skip deletions</button>
    <button class="btn danger solid" data-action="limit-ok">Delete and continue</button>`;
}
