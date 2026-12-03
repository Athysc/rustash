// App state. Views are plain functions that render HTML from this state;
// actions (app.ts) change it through IPC and call render(). Same structure as
// the approved mockup, with the fake data replaced by the config + state DB.
import type { AutoOpts } from "./snippets";
import type { ExclDraft, Rule } from "./exclusions";
import type {
  AppInfo,
  CloudKind,
  DirEntry,
  JobReport,
  JobStatus,
  Kind,
  PathInfo,
  PlanStats,
  PollDto,
  PreviewReport,
  RunReport,
  RunRow,
  RunSelection,
  Snapshot,
  SourceView,
  TargetDto,
  TripReason,
  TrippedJob,
  EventRow,
} from "../services/types";
import type { IconName } from "../ui/icons";

export const DEST_KEYS: Kind[] = ["local", "icloud", "gdrive", "onedrive"];
export const CLOUD: CloudKind[] = ["icloud", "gdrive", "onedrive"];
export const DEST: Record<Kind, { label: string; short: string; icon: IconName; c: string; desc: string; phase: number }> = {
  local: { label: "Local / external folder", short: "Local", icon: "hdd", c: "var(--c-local)", desc: "Another disk, external drive or network share", phase: 1 },
  icloud: { label: "iCloud Drive", short: "iCloud", icon: "cloud", c: "var(--c-icloud)", desc: "Apple ID with two-factor sign-in", phase: 3 },
  gdrive: { label: "Google Drive", short: "Google Drive", icon: "drive", c: "var(--c-gdrive)", desc: "Google account via OAuth", phase: 2 },
  onedrive: { label: "OneDrive", short: "OneDrive", icon: "cloud", c: "var(--c-onedrive)", desc: "Microsoft account", phase: 2 },
};

export type View = "dashboard" | "editor" | "activity" | "history" | "accounts" | "automation" | "settings";

export interface Draft {
  id: string;
  name: string;
  path: string;
  include: boolean;
  /** Local destination folders (existing ids kept). */
  locals: TargetDto[];
  localOn: boolean;
  /** Cloud destinations already in the config: kept as written. */
  kept: TargetDto[];
  ex: ExclDraft;
  pathInfo: PathInfo | null;
  localInfo: Record<string, PathInfo>;
  saving: boolean;
}

export interface JobView {
  job: number;
  source: string;
  target: string;
  kind: Kind;
  location: string;
  stats: PlanStats | null;
  tripped: TripReason | null;
  skipped: { status: JobStatus; reason: string } | null;
  filesTotal: number;
  bytesTotal: number;
  filesDone: number;
  bytesDone: number;
  current: string | null;
  samples: { copy: string[]; update: string[]; trash: string[] } | null;
  speed: number;
  lastSample: { t: number; b: number } | null;
  done: JobReport | null;
}

export interface SourceRun {
  name: string;
  path: string;
  scanning: boolean;
  scanFiles: number;
  scanned: { files: number; bytes: number; excluded: number } | null;
  guard: string | null;
  locked: string | null;
}

export interface RunView {
  dry: boolean;
  selection: RunSelection;
  label: string;
  started: number;
  finished: number | null;
  runId: number | null;
  sources: SourceRun[];
  jobs: Map<number, JobView>;
  confirm: TrippedJob[] | null;
  answered: boolean | null;
  cancelling: boolean;
  report: RunReport | null;
  error: string | null;
  warnings: { source: string; path: string | null; message: string }[];
  /** Start a dry run of these sources once this run ends ("Review in dry run"). */
  thenDry: RunSelection | null;
}

export const S = {
  info: null as AppInfo | null,
  snap: null as Snapshot | null,
  poll: null as PollDto | null,
  history: [] as RunRow[],
  historyLoaded: false,
  events: new Map<number, EventRow[] | "loading">(),
};

export const ui = {
  view: "dashboard" as View,
  menu: null as string | null,
  onbStep: 0,
  onbProviders: { icloud: false, gdrive: false, onedrive: false },
  draft: null as Draft | null,
  draftNew: false,
  etab: "general" as "general" | "dests" | "excl",
  pvFilter: "all" as "all" | "inc" | "exc",
  ruleKind: "path" as "path" | "glob",
  tree: { open: new Set<string>(), children: new Map<string, DirEntry[] | "loading" | string>() },
  preview: { loading: false, report: null as PreviewReport | null, error: null as string | null, seq: 0 },
  hist: { q: "", status: "all", src: "all", open: new Set<number>() },
  auto: { shell: "bash", target: "all", dry: false, quiet: false, output: "human", noProgress: false, verbose: false, yes: false } as AutoOpts,
  autoTarget: "all" as string,
};

export const live = { run: null as RunView | null, dryModal: null as RunView | null };

export const sources = (): SourceView[] => S.snap?.sources ?? [];
export const getSource = (id: string): SourceView | undefined => sources().find((s) => s.id === id);
/** Provider switches. A disabled provider is hidden everywhere; local is always on. */
export const provOn = (k: Kind): boolean => k === "local" || !!S.snap?.providers[k];
export const visibleKeys = (): Kind[] => DEST_KEYS.filter(provOn);
/** Destinations that would run in this build (local only until Phase 2). */
export const runnableTargets = (s: { targets: TargetDto[] }): TargetDto[] => s.targets.filter((t) => t.kind === "local");
/** Destinations shown (enabled providers). */
export const activeTargets = (s: { targets: TargetDto[] }): TargetDto[] => s.targets.filter((t) => provOn(t.kind));
export const disabledUsed = (s: { targets: TargetDto[] }): CloudKind[] =>
  CLOUD.filter((k) => s.targets.some((t) => t.kind === k) && !provOn(k));
export const included = (): SourceView[] => sources().filter((s) => s.includeInRunAll && runnableTargets(s).length);
export const lockHolder = (id: string): string | undefined => S.poll?.locks[id];

export function runningHere(id: string): boolean {
  const r = live.run;
  if (!r || r.finished) return false;
  if (r.selection.kind === "sources") return r.selection.ids.includes(id);
  const s = getSource(id);
  return r.selection.kind === "allSources" || !!s?.includeInRunAll;
}

export function runActive(): boolean {
  return !!(live.run && !live.run.finished) || !!(live.dryModal && !live.dryModal.finished);
}

export function describeTrip(t: TripReason): string {
  if (t.kind === "deletion_limit") {
    const pct = t.target_files > 0 ? ` (${Math.floor((t.files * 100) / t.target_files)}% of the destination)` : "";
    return `${t.files.toLocaleString("en-US")} files to trash${pct}`;
  }
  if (t.kind === "unmarked_target") return `the folder already holds ${t.entries.toLocaleString("en-US")} items Rustash did not create; mirroring would replace them`;
  return `the folder belongs to another Rustash backup (${t.marker})`;
}

export type { Rule };
