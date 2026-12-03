// History from the SQLite run history: every run, GUI or CLI (mockup: viewHistory).
import { ago, bytes, clock, dur, esc, fmt, ts } from "../../lib/format";
import { icon } from "../../ui/icons";
import { S, getSource, sources, ui } from "../state";
import { destIcon, JOB_STATUS, pill, runPill } from "./common";
import type { RunRow } from "../../services/types";

const RESULT_FILTERS: [string, string][] = [
  ["all", "All"],
  ["ok", "Success"],
  ["warn", "Warnings"],
  ["err", "Failed"],
  ["dry", "Dry runs"],
];

function bucket(r: RunRow): string {
  if (r.status === "ok") return "ok";
  if (["partial", "guarded", "cancelled", "interrupted"].includes(r.status)) return "warn";
  if (r.status === "running") return "running";
  return "err";
}

const sourceNames = (r: RunRow) => [...new Set(r.jobs.map((j) => getSource(j.source_id)?.name ?? j.source_name))];

function message(r: RunRow): string {
  const bad = r.jobs.find((j) => j.error && j.status !== "ok");
  if (bad) return `${bad.source_name}: ${bad.error}`;
  if (r.deletes_confirmed === false) return "Deletions over the limit were skipped";
  if (r.deletes_confirmed === true) return "Deletions over the limit were confirmed";
  return "";
}

export function historyRows(): RunRow[] {
  const h = ui.hist;
  const q = h.q.toLowerCase();
  return S.history.filter(
    (r) =>
      (h.status === "all" || (h.status === "dry" ? r.dry_run : bucket(r) === h.status)) &&
      (h.src === "all" || r.jobs.some((j) => j.source_id === h.src)) &&
      (!q || (sourceNames(r).join(" ") + " " + message(r) + " " + r.trigger + " " + r.status).toLowerCase().includes(q)),
  );
}

function totals(r: RunRow) {
  return r.jobs.reduce(
    (a, j) => ({ add: a.add + j.files_copied, upd: a.upd + j.files_updated, del: a.del + j.files_trashed, b: a.b + j.bytes_copied }),
    { add: 0, upd: 0, del: 0, b: 0 },
  );
}

function details(r: RunRow): string {
  const ev = S.events.get(r.id);
  const evHtml =
    ev === undefined || ev === "loading"
      ? '<div class="muted small">Loading log…</div>'
      : ev.length
        ? `<div class="term"><div class="term-bar">${icon("file", 12)} Warnings and errors · run #${r.id}<span class="grow"></span>
          <button class="btn sm" data-action="copy-log" data-id="${r.id}">${icon("copy", 12)} Copy</button></div>
          <div class="term-body" style="min-height:0;max-height:260px">${ev
            .map((e) => `<span class="dim">${esc(e.ts.slice(11, 19))}</span> <span class="${e.level === "error" ? "r" : "y"}">${e.level.toUpperCase().padEnd(5)}</span> ${esc(e.rel_path ?? "")}${e.rel_path ? " — " : ""}${esc(e.message ?? e.kind)}`)
            .join("\n")}</div></div>`
        : '<div class="muted small">No warnings or errors were recorded for this run.</div>';
  const jobs = `<table class="table"><thead><tr><th>Source → destination</th><th>Result</th><th class="r">Copied</th><th class="r">Updated</th><th class="r">Trashed</th><th class="r">Failed</th><th class="r">Size</th><th class="r">Time</th></tr></thead><tbody>
    ${r.jobs
      .map((j) => {
        const [cls, label] = JOB_STATUS[j.status] ?? ["", j.status];
        const t = getSource(j.source_id)?.targets.find((x) => x.id === j.target_id);
        return `<tr><td><div class="row">${destIcon(j.target_kind, { tip: false })}<div><b>${esc(j.source_name)}</b><div class="muted small mono">${esc(t?.path ?? j.target_id)}</div></div></div></td>
        <td>${pill(cls, label)}${j.error ? `<div class="muted small" style="max-width:280px">${esc(j.error)}</div>` : ""}</td>
        <td class="r num">${fmt(j.files_copied)}</td><td class="r num">${fmt(j.files_updated)}</td><td class="r num">${fmt(j.files_trashed)}</td><td class="r num">${fmt(j.files_failed)}</td>
        <td class="r num">${bytes(j.bytes_copied)}</td><td class="r num">${dur(j.duration_ms)}</td></tr>`;
      })
      .join("")}</tbody></table>`;
  const ids = [...new Set(r.jobs.map((j) => j.source_id))].filter((id) => getSource(id));
  const confirmed =
    r.deletes_confirmed === null ? "No deletion question was needed." : r.deletes_confirmed ? "Deletions over the limit were confirmed." : "Deletions over the limit were declined (skipped).";
  return `<div style="padding:14px 18px" class="stack-sm">
    <div class="small muted">Run #${r.id} · ${r.trigger === "cli" ? "command line" : "app"} · scope ${esc(r.scope.replace("_", " "))}${r.exit_code != null ? ` · exit code ${r.exit_code}` : ""} · ${confirmed}</div>
    <div class="card" style="overflow-x:auto">${jobs}</div>
    ${evHtml}
    ${ids.length ? `<div class="row"><button class="btn sm" data-action="run-again" data-ids="${esc(ids.join(","))}">${icon("play", 11)} Run again</button></div>` : ""}
  </div>`;
}

export function historyTable(rows: RunRow[], compact = false): string {
  if (!rows.length) return `<div class="list-empty" style="padding:30px">${S.history.length ? "No runs match these filters." : "No runs yet."}</div>`;
  return `<table class="table"><thead><tr>${compact ? "" : '<th style="width:28px"></th>'}<th>Started</th><th>Sources</th><th>Trigger</th><th>Result</th><th class="r">Changes</th><th class="r">Size</th><th class="r">Duration</th></tr></thead><tbody>
    ${rows
      .map((r) => {
        const open = !compact && ui.hist.open.has(r.id);
        const t = totals(r);
        const msg = message(r);
        const kinds = [...new Set(r.jobs.map((j) => j.target_kind))];
        const ms = r.finished_at ? ts(r.finished_at) - ts(r.started_at) : 0;
        return `<tr class="${compact ? "" : "clickable"}" ${compact ? "" : `data-action="hist-toggle" data-id="${r.id}" aria-expanded="${open}" tabindex="0"`}>
        ${compact ? "" : `<td>${icon("chevR", 14, "chev")}</td>`}
        <td><div>${clock(ts(r.started_at))}</div><div class="muted small">${ago(ts(r.started_at))}</div></td>
        <td><div class="row" style="gap:8px"><b>${esc(sourceNames(r).join(", ") || "—")}</b>${r.dry_run ? pill("accent plain", "Dry run") : ""}</div><div class="dest-icons" style="margin-top:4px">${kinds.map((k) => destIcon(k)).join("")}</div></td>
        <td class="muted">${r.trigger === "cli" ? "CLI" : "App"}</td>
        <td>${runPill(r.status)}${msg ? `<div class="muted small ellipsis" style="max-width:240px" title="${esc(msg)}">${esc(msg)}</div>` : ""}</td>
        <td class="r num small"><span style="color:var(--ok)">+${fmt(t.add)}</span> <span style="color:var(--accent-text)">~${fmt(t.upd)}</span> <span style="color:var(--err)">−${fmt(t.del)}</span></td>
        <td class="r num">${bytes(t.b)}</td><td class="r num">${r.finished_at ? dur(ms) : "—"}</td>
      </tr>${open ? `<tr class="detail"><td colspan="8">${details(r)}</td></tr>` : ""}`;
      })
      .join("")}</tbody></table>`;
}

export function viewHistory(): string {
  const rows = historyRows();
  const h = ui.hist;
  return `<div class="page">
    <div class="page-head"><div><h1>History</h1><p>Every run from this app and from the command line. The last 200 runs are kept.</p></div>
      <div class="actions"><button class="btn" data-action="refresh-history">${icon("refresh")} Refresh</button></div></div>
    <div class="row wrap" style="margin-bottom:14px">
      <div class="input-group" style="width:260px"><input class="input" id="hist-q" data-input="hist-q" value="${esc(h.q)}" placeholder="Search source or message…" aria-label="Search history"></div>
      <select class="select" style="width:170px" data-change="hist-src" aria-label="Filter by source"><option value="all">All sources</option>${sources()
        .map((s) => `<option value="${esc(s.id)}" ${h.src === s.id ? "selected" : ""}>${esc(s.name)}</option>`)
        .join("")}</select>
      <div class="seg" role="group" aria-label="Filter by result">${RESULT_FILTERS.map(([k, l]) => `<button data-action="hist-status" data-v="${k}" aria-pressed="${h.status === k}">${l}</button>`).join("")}</div>
      <span class="grow"></span><span class="muted small">${rows.length} of ${S.history.length} runs</span>
    </div>
    <div class="card" id="hist-table">${S.historyLoaded ? historyTable(rows) : '<div class="list-empty" style="padding:30px">Loading…</div>'}</div>
  </div>`;
}
