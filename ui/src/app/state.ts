// App state. Views are plain functions that render HTML from this state;
// actions (app.ts) change it through IPC and call render(). Same structure as
// the approved mockup, with the fake data replaced by the config + state DB.
import { baseName } from "../lib/format";
import type { AutoOpts } from "./snippets";
import type { ExclDraft, Rule } from "./exclusions";
import type {
  AccountView,
  AccountsView,
  AppInfo,
  CloudKind,
  JobReport,
  JobStatus,
  JobPhase,
  Kind,
  PathInfo,
  PlanStats,
  PollDto,
  PreviewReport,
  RunReport,
  RunRow,
  RunSelection,
  Snapshot,
  SourceMode,
  SourceView,
  TargetDto,
  TreeEntry,
  TripReason,
  TrippedJob,
  EventRow,
  Reminder,
} from "../services/types";
import type { IconName } from "../ui/icons";

export const DEST_KEYS: Kind[] = ["local", "icloud", "gdrive", "onedrive"];
export const CLOUD: CloudKind[] = ["icloud", "gdrive", "onedrive"];
/** Cloud providers this build mirrors to. */
export type NativeCloud = CloudKind;
export const NATIVE: NativeCloud[] = ["icloud", "gdrive", "onedrive"];
export const isNative = (k: Kind): k is NativeCloud => k !== "local";
/** Shown before the destination path in the editor. */
export const CLOUD_PREFIX: Record<CloudKind, string> = { icloud: "iCloud Drive /", gdrive: "My Drive /", onedrive: "OneDrive / Apps / Rustash /" };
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
  /** The first (or only) item. */
  path: string;
  /** Further items: with any, the source backs up several folders and/or
   *  files, each under its own name at the destinations. */
  more: string[];
  /** Folder (with the "What to back up" tree) or a single file; a
   *  multi-item source is "folder" (each item is what is on disk). */
  kind: SourceMode;
  include: boolean;
  /** Local destination folders (existing ids kept). */
  locals: TargetDto[];
  localOn: boolean;
  /** "New folder in…": a picked parent folder waiting for the new folder's name. */
  newLocal: { parent: string; name: string } | null;
  /** Cloud destinations (one per provider). */
  clouds: Record<NativeCloud, { on: boolean; id: string; path: string }>;
  ex: ExclDraft;
  pathInfo: PathInfo | null;
  /** Path info of the further items. */
  moreInfo: Record<string, PathInfo>;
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
  /** Latest slow step (connecting, listing, preparing, folders) and its size. */
  phase: JobPhase | null;
  phaseCount: number | null;
  foldersDone: number;
  /** Trash moves running (`trash_started`). */
  trashing: boolean;
  /** Work on this destination has begun (destination types run side by side). */
  started?: boolean;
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
  /** Only these destinations (a kind such as "icloud"); empty = all. */
  targets: string[];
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
  /** When the latest run event arrived (`Date.now()`); the status bar counts silence from it. */
  lastEvent: number;
  /** Job worked on most recently. */
  activeJob: number | null;
  /** The backend's latest stall report (cleared by any other event). */
  stall: { job: number | null; detail: string[] } | null;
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
  accounts: null as AccountsView | null,
  /** iCloud re-verify reminders (dashboard banner). */
  reminders: [] as Reminder[],
};

const SIDEBAR_KEY = "rustash.sidebarCollapsed";

/** The sidebar's collapsed state, remembered on this computer. */
function storedCollapsed(): boolean {
  try {
    return globalThis.localStorage?.getItem(SIDEBAR_KEY) === "1";
  } catch {
    return false;
  }
}

export function saveCollapsed(v: boolean): void {
  try {
    globalThis.localStorage?.setItem(SIDEBAR_KEY, v ? "1" : "0");
  } catch {
    /* storage unavailable: the choice lasts for this session only */
  }
}

export const ui = {
  view: "dashboard" as View,
  /** Sidebar shows icons only. */
  sidebarCollapsed: storedCollapsed(),
  /** The run buttons do a dry run (the "Dry run" checkbox; this session only). */
  dryRun: false,
  menu: null as string | null,
  onbStep: 0,
  onbProviders: { icloud: false, gdrive: false, onedrive: false },
  draft: null as Draft | null,
  draftNew: false,
  etab: "general" as "general" | "dests" | "excl",
  pvFilter: "all" as "all" | "inc" | "exc",
  ruleKind: "path" as "path" | "glob",
  /** "What to back up": open folders, loaded levels (or "loading" / an error), focused item. */
  tree: { open: new Set<string>(), children: new Map<string, TreeEntry[] | "loading" | string>(), focus: "" },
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
/** Destinations that would run: local folders, plus cloud providers that are enabled. */
export const runnableTargets = (s: { targets: TargetDto[] }): TargetDto[] => s.targets.filter((t) => t.kind === "local" || (isNative(t.kind) && provOn(t.kind)));
export const account = (k: CloudKind): AccountView | undefined => S.accounts?.accounts.find((a) => a.kind === k);
/** Signed in (a sign-in that must be renewed still counts: the destination stays configured). */
export const signedIn = (k: CloudKind): boolean => {
  const st = account(k)?.state;
  return st === "signed_in" || st === "needs_reauth";
};
/** A cloud destination path: relative, no `..`, not empty. */
export function cloudPathError(p: string): string | null {
  const t = p.trim();
  if (!t) return "Choose a folder name";
  if (/^([\\/]|[A-Za-z]:)/.test(t)) return "Use a folder path inside the provider, without a leading slash";
  if (t.split(/[\\/]/).some((seg) => seg === "..")) return "The folder path cannot contain ..";
  if (/[\\/]$/.test(t)) return "Type a name for the new folder";
  if (/[\\/]\s*[\\/]/.test(t)) return "The parent folder has an empty part (//)";
  return null;
}

/** A cloud path split for the editor's "Parent folder" and "New folder"
 *  fields; the config keeps the joined path. */
export function splitCloudPath(p: string): { parent: string; name: string } {
  const t = p.trim().replace(/\\/g, "/");
  const i = t.lastIndexOf("/");
  return i < 0 ? { parent: "", name: t } : { parent: t.slice(0, i), name: t.slice(i + 1) };
}
export function joinCloudPath(parent: string, name: string): string {
  const p = parent.trim().replace(/\\/g, "/").replace(/\/+$/, "");
  return p ? `${p}/${name.trim()}` : name.trim();
}

/** The name of one new folder: valid on Windows, macOS and Linux. */
export function folderNameError(name: string): string | null {
  const n = name.trim();
  if (!n) return "Type a name for the new folder";
  if (n === "." || n === "..") return "That is not a folder name";
  if (/[\\/]/.test(n)) return "A folder name cannot contain / or \\";
  // eslint-disable-next-line no-control-regex
  if (/[<>:"|?*\u0000-\u001f]/.test(n)) return 'A folder name cannot contain < > : " | ? *';
  if (/[. ]$/.test(n)) return "A folder name cannot end with a dot or a space";
  return null;
}
/** Default name for a new destination folder: the source folder's own name
 *  (the source's name for a bare drive such as `D:\` or `/`), made safe for any OS. */
/** Every chosen item of a draft, trimmed, without empties. */
export function draftItems(d: Pick<Draft, "path" | "more">): string[] {
  return [d.path, ...d.more].map((p) => p.trim()).filter(Boolean);
}

/** The draft backs up several items (each under its own name). */
export const isMulti = (d: Pick<Draft, "path" | "more">): boolean => draftItems(d).length > 1;

export function defaultFolderName(d: { name: string; path: string }): string {
  const clean = (v: string) => v.trim().replace(/[\\/:*?"<>|]+/g, "-").replace(/^-+|[-. ]+$/g, "");
  const base = d.path.trim() ? baseName(d.path.trim()) : "";
  return (/^[A-Za-z]:$/.test(base) ? "" : clean(base)) || clean(d.name) || "Backup";
}
/** `parent` + one folder, using the separator the parent already uses. */
export function joinLocalPath(parent: string, name: string): string {
  const sep = parent.includes("\\") && !parent.includes("/") ? "\\" : "/";
  return /[\\/]$/.test(parent) ? parent + name.trim() : parent + sep + name.trim();
}
/** Destinations shown (enabled providers). */
export const activeTargets = (s: { targets: TargetDto[] }): TargetDto[] => s.targets.filter((t) => provOn(t.kind));
export const disabledUsed = (s: { targets: TargetDto[] }): CloudKind[] =>
  CLOUD.filter((k) => s.targets.some((t) => t.kind === k) && !provOn(k));
export const included = (): SourceView[] => sources().filter((s) => s.includeInRunAll && runnableTargets(s).length);
export const lockHolder = (id: string): string | undefined => S.poll?.locks[id];

/** "Run all" sources that have a destination of `kind` ("" = any). */
export const includedTo = (kind: "" | Kind): SourceView[] => included().filter((s) => !kind || runnableTargets(s).some((t) => t.kind === kind));

/** Name of a kind of destination in "Run all to …". */
export const runToLabel = (k: Kind): string => (k === "local" ? "Local folders" : DEST[k].label);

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
