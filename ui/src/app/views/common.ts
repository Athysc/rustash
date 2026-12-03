// Small render helpers shared by the views.
import { esc } from "../../lib/format";
import { icon } from "../../ui/icons";
import type { JobRow, Kind } from "../../services/types";
import { DEST, live, lockHolder, runningHere, runnableTargets, type JobView } from "../state";
import type { SourceView } from "../../services/types";

export function destIcon(k: Kind, opts: { lg?: boolean; off?: boolean; bad?: boolean; tip?: string | false } = {}): string {
  const d = DEST[k];
  const cls = ["dest-ic", opts.lg ? "lg" : "", opts.off ? "off" : "", opts.bad ? "bad" : ""].join(" ");
  const tip = opts.tip === false ? "" : ` data-tip="${esc(opts.tip ?? d.short)}"`;
  return `<span class="${cls}" style="--c:${d.c}"${tip}>${icon(d.icon, opts.lg ? 20 : 15)}</span>`;
}

export const pill = (cls: string, label: string): string => `<span class="pill ${cls}">${esc(label)}</span>`;

/** Run (history) status → pill. */
export const RUN_STATUS: Record<string, [string, string]> = {
  ok: ["ok", "Success"],
  partial: ["warn", "Partial"],
  failed: ["err", "Failed"],
  guarded: ["warn", "Needs review"],
  cancelled: ["", "Cancelled"],
  interrupted: ["", "Interrupted"],
  running: ["accent running", "Running"],
};
export const runPill = (status: string): string => {
  const [c, l] = RUN_STATUS[status] ?? ["", status];
  return pill(c, l);
};

/** Job status → [pill class, label]. */
export const JOB_STATUS: Record<string, [string, string]> = {
  ok: ["ok", "Done"],
  partial: ["warn", "Some files failed"],
  failed: ["err", "Failed"],
  skipped_disabled: ["", "Provider disabled"],
  not_supported: ["", "Coming later"],
  unavailable: ["err", "Unavailable"],
  sign_in_needed: ["err", "Needs sign-in"],
  guarded: ["warn", "Not touched"],
  deletes_skipped: ["warn", "Deletions skipped"],
  locked: ["warn", "Running elsewhere"],
  cancelled: ["", "Cancelled"],
};

export interface Health {
  cls: string;
  label: string;
}

/** Dashboard health of a source, from its latest real result per destination. */
export function health(s: SourceView): Health {
  if (runningHere(s.id)) return { cls: "accent running", label: live.run?.dry ? "Dry run" : "Running" };
  if (lockHolder(s.id)) return { cls: "accent running", label: "Running from terminal" };
  if (!runnableTargets(s).length) return { cls: "warn", label: "No active destinations" };
  const jobs = latestJobs(s);
  if (!jobs.length) return { cls: "accent", label: "Never run" };
  const st = jobs.map((j) => j.status);
  if (st.some((x) => ["failed", "unavailable", "sign_in_needed"].includes(x))) return { cls: "err", label: "Failed" };
  if (st.some((x) => ["guarded", "deletes_skipped"].includes(x))) return { cls: "warn", label: "Needs review" };
  if (st.some((x) => x === "partial")) return { cls: "warn", label: "Warnings" };
  if (st.some((x) => x === "cancelled")) return { cls: "warn", label: "Cancelled" };
  return { cls: "ok", label: "Healthy" };
}

/** Latest results for destinations the source still has. */
export function latestJobs(s: SourceView): JobRow[] {
  return s.lastJobs.filter((j) => s.targets.some((t) => t.id === j.target_id) && j.status !== "skipped_disabled" && j.status !== "not_supported");
}

export function jobProgress(j: JobView): number {
  if (j.done && !["cancelled", "failed", "unavailable"].includes(j.done.status)) return 100;
  if (j.done && j.filesTotal > 0) return Math.min(100, ((j.done.copied + j.done.updated) / j.filesTotal) * 100);
  if (j.bytesTotal > 0) return Math.min(100, (j.bytesDone / j.bytesTotal) * 100);
  if (j.filesTotal > 0) return Math.min(100, (j.filesDone / j.filesTotal) * 100);
  return 0;
}
