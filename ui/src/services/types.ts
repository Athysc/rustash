// IPC types. GUI-owned types (src-tauri/src/dto.rs) are camelCase. Engine
// events, run reports, history rows and the exclusion preview keep the exact
// JSON shape of `rustash run --output json|ndjson` (snake_case), so the app
// and the CLI read the same documents. Written by hand to match the Rust
// serde output; the Rust command-layer tests pin the shapes.

export type Kind = "local" | "icloud" | "gdrive" | "onedrive";
export type CloudKind = Exclude<Kind, "local">;
export type Theme = "system" | "light" | "dark";

export interface AppInfo {
  version: string;
  platform: string;
  configPath: string | null;
  dataDir: string | null;
  cliCommand: string;
  cliPath: string | null;
  cliOnPath: boolean;
  /** Folder of the log files (rustash-gui.*.log, rustash-cli.*.log). */
  logDir: string | null;
  logError: string | null;
  /** This build can update itself (release builds with the updater feature). */
  updater: boolean;
}

export interface Providers {
  icloud: boolean;
  gdrive: boolean;
  onedrive: boolean;
}

export interface Settings {
  theme: Theme;
  compare: "size-mtime" | "checksum";
  mtimeToleranceS: number;
  concurrency: number;
  symlinks: "skip" | "copy-link" | "follow";
  /** false: the deletion limit is off (runs never ask). */
  deletionLimit: boolean;
  maxDeletePercent: number;
  maxDeleteCount: number;
  trashRetentionDays: number;
  deletionMode: "trash" | "permanent";
  notifications: boolean;
  tray: boolean;
  closeToTray: boolean;
  /** Levels shown in the editor's "What to back up" tree (1–8). */
  sourceTreeDepth: number;
}

/** What a source's path points at (`kind` in the config; folder when absent). */
export type SourceMode = "folder" | "file";

/** How much of a folder source is selected (dashboard summary). */
export interface SelectionDto {
  /** Items unchecked in the tree, at any level. */
  unchecked: number;
  /** Items directly in the folder (null: nothing unchecked, or unreadable). */
  topTotal: number | null;
  /** Of those, the ones (fully or partly) backed up. */
  topSelected: number | null;
  /** Some unchecked items lie below the top level. */
  nested: boolean;
}

export interface ExcludeDto {
  folders: string[];
  files: string[];
  extensions: string[];
  patterns: string[];
  maxFileSize: number | null;
  excludeHidden: boolean | null;
  excludeJunk: boolean | null;
  respectGitignore: boolean | null;
  caseInsensitive: "auto" | "insensitive" | "sensitive" | null;
}

export interface TargetDto {
  id: string;
  kind: Kind;
  path: string;
}

/** `state.db` row: latest result of one (source, target) job. */
export interface JobRow {
  run_id: number;
  source_id: string;
  target_id: string;
  source_name: string;
  target_kind: Kind;
  status: string;
  files_copied: number;
  bytes_copied: number;
  files_updated: number;
  files_trashed: number;
  files_skipped: number;
  files_failed: number;
  excluded: number;
  duration_ms: number;
  error: string | null;
  started_at: string;
  dry_run: boolean;
}

export interface RunRow {
  id: number;
  trigger: "gui" | "cli";
  scope: string;
  dry_run: boolean;
  deletes_confirmed: boolean | null;
  started_at: string;
  finished_at: string | null;
  status: string;
  exit_code: number | null;
  jobs: JobRow[];
}

export interface EventRow {
  ts: string;
  level: string;
  source_id: string | null;
  target_id: string | null;
  kind: string;
  rel_path: string | null;
  message: string | null;
}

export interface SourceStats {
  source_id: string;
  files: number;
  bytes: number;
  excluded: number;
  scanned_at: string;
}

export interface SourceView {
  id: string;
  name: string;
  /** The first (or only) item. */
  path: string;
  /** Every item: one folder or file, or several of either. */
  paths: string[];
  kind: SourceMode;
  includeInRunAll: boolean;
  exclude: ExcludeDto;
  /** Items unchecked in the "What to back up" tree (copies trashed at destinations). */
  deselected: DeselectedDto;
  selection: SelectionDto;
  targets: TargetDto[];
  stats: SourceStats | null;
  lastJobs: JobRow[];
}

export interface Snapshot {
  configPath: string;
  exists: boolean;
  error: string | null;
  settings: Settings;
  providers: Providers;
  defaultsExclude: ExcludeDto;
  sources: SourceView[];
  configStamp: string | null;
}

export interface PollDto {
  configStamp: string | null;
  locks: Record<string, string>;
  externalRuns: RunRow[];
  guiRunActive: boolean;
}

export interface SourceInput {
  id: string;
  name: string;
  path: string;
  /** Several folders and/or files (more than one: `path` and `kind` are ignored). */
  paths: string[];
  kind: SourceMode;
  includeInRunAll: boolean;
  exclude: ExcludeDto;
  deselected: DeselectedDto;
  targets: TargetDto[];
}

/** `[sources.deselected]`: source-relative paths unchecked in the tree. */
export interface DeselectedDto {
  folders: string[];
  files: string[];
}

/** One item of the "What to back up" tree (one folder level, loaded lazily). */
export interface TreeEntry {
  name: string;
  isDir: boolean;
  hidden: boolean;
  /** Bytes (files only). */
  size: number;
  /** A non-empty folder above the depth limit. */
  expandable: boolean;
  /** A non-empty folder at the depth limit: one item for all it holds. */
  depthLimited: boolean;
}

export interface PathInfo {
  exists: boolean;
  isDir: boolean;
  absolute: boolean;
  hasMarker: boolean;
  /** The marker is the shared one of folders used by file sources. */
  markerShared: boolean;
  /** Source id named by a job marker (folder source, or a file source of an older version). */
  markerSource: string | null;
  entries: number;
}

export interface ImportSummary {
  file: string;
  replacesExisting: boolean;
  sources: { name: string; path: string; pathExists: boolean; targets: { kind: Kind; path: string; reachable: boolean }[] }[];
}

export type RunSelection = { kind: "runAll" } | { kind: "allSources" } | { kind: "sources"; ids: string[] };

// ---- exclusion preview (rustash preview --output json) ----
export interface PreviewEntry {
  path: string;
  is_dir: boolean;
  size: number;
  status: "included" | "excluded" | "skipped";
  reason?: string;
}
export interface RuleHits {
  field: string;
  from_defaults: boolean;
  index: number;
  text: string;
  negation: boolean;
  hits: number;
  warning?: string;
}
export interface PreviewReport {
  source: string;
  path: string;
  root_state: "ok" | "missing" | "not_a_directory" | "unreadable";
  included_files: number;
  included_dirs: number;
  included_bytes: number;
  excluded: number;
  skipped: number;
  entries: PreviewEntry[];
  rules: RuleHits[];
}

// ---- engine events (rustash run --output ndjson) ----
export interface PlanStats {
  mkdir: number;
  copy: number;
  update: number;
  set_meta: number;
  symlink: number;
  case_rename: number;
  bytes: number;
  trash_files: number;
  trash_bytes: number;
  target_files: number;
  excluded_at_target: number;
  skipped: number;
}

export type TripReason =
  | { kind: "deletion_limit"; files: number; target_files: number; max_count: number; max_percent: number }
  | { kind: "unmarked_target"; entries: number }
  | { kind: "foreign_marker"; marker: string };

export interface TrippedJob {
  job: number;
  source: string;
  target: string;
  kind: Kind;
  location: string;
  reason: TripReason;
}

export interface Issue {
  kind: string;
  path: string | null;
  message: string;
  level: "warn" | "error";
}

export type JobStatus =
  | "ok"
  | "partial"
  | "failed"
  | "skipped_disabled"
  | "not_supported"
  | "unavailable"
  | "sign_in_needed"
  | "guarded"
  | "deletes_skipped"
  | "locked"
  | "cancelled";

export interface JobReport {
  job: number;
  source: string;
  source_id: string;
  target_id: string;
  kind: Kind;
  location: string;
  status: JobStatus;
  copied: number;
  updated: number;
  trashed: number;
  bytes: number;
  skipped: number;
  failed: number;
  excluded: number;
  duration_ms: number;
  planned: PlanStats | null;
  deletions?: string;
  message?: string;
  issues: Issue[];
}

export interface RunReport {
  version: string;
  run_id: number | null;
  dry_run: boolean;
  scope: string;
  exit_code: number;
  deletes_confirmed: boolean | null;
  summary: { ok: number; skipped: number; deletions_skipped: number; failed: number; files: number; bytes: number; trashed: number; duration_ms: number };
  sources: { source: string; source_id: string; path: string; files: number; bytes: number; excluded: number; skipped: number; guard?: string; locked_by?: string }[];
  targets: JobReport[];
  cancelled: boolean;
}

/** `rustash_core::report::JobPhase`: slow steps before files are copied. */
export type JobPhase = "connecting" | "listing" | "preparing" | "folders";

export type EngineEvent =
  | { event: "run_started"; run_id: number | null; dry_run: boolean; scope: string; sources: number; configured: number }
  | { event: "scan_started"; source: string; path: string }
  | { event: "scan_progress"; source: string; files: number; bytes: number }
  | { event: "source_scanned"; source: string; path: string; files: number; bytes: number; excluded: number; skipped: number }
  | { event: "source_locked"; source: string; holder: string }
  | { event: "source_guarded"; source: string; reason: string }
  | { event: "job_planned"; job: number; source: string; target: string; kind: Kind; location: string; stats: PlanStats; tripped?: TripReason }
  | { event: "job_skipped"; job: number; source: string; target: string; kind: Kind; location: string; status: JobStatus; reason: string }
  | { event: "confirmation_required"; jobs: TrippedJob[] }
  | { event: "confirmation_answered"; confirmed: boolean; how: string }
  | { event: "job_phase"; job: number; source: string; kind: Kind; location: string; phase: JobPhase; count?: number }
  | { event: "job_started"; job: number; files: number; bytes: number }
  | { event: "trash_started"; job: number; items: number; files: number }
  | ({ event: "warning"; job?: number; source: string } & Issue)
  | ({ event: "target_done" } & JobReport)
  | { event: "run_finished"; exit_code: number; summary: RunReport["summary"] };

/** What a run channel delivers (src-tauri/src/runner.rs `GuiEvent`). */
export type GuiEvent =
  | { type: "engine"; event: EngineEvent }
  | { type: "progress"; job: number; filesDone: number; bytesDone: number; foldersDone: number; current: string | null }
  /** No engine event for `idleSecs` (src-tauri `STALL_AFTER`); the run goes on. */
  | { type: "stalled"; job: number | null; idleSecs: number; detail: string[] }
  | { type: "planSample"; job: number; copy: string[]; update: string[]; trash: string[] }
  | { type: "finished"; report: RunReport }
  | { type: "failed"; message: string };

/** `src-tauri/src/accounts.rs`: how the vault is unlocked. */
export interface VaultView {
  exists: boolean;
  unlocked: boolean;
  keyringSlot: boolean;
  passphraseSlot: boolean;
  keyringAvailable: boolean;
  keyringHasKey: boolean | null;
  keyringName: string;
  error: string | null;
}

export type AccountState = "signed_in" | "needs_reauth" | "signed_out";

/** One provider on the Accounts screen. Never carries a token. */
export interface AccountView {
  kind: CloudKind;
  name: string;
  enabled: boolean;
  state: AccountState;
  /** This build can sign in (Google needs its client secret at build time). */
  configured: boolean;
  notConfiguredReason: string | null;
  account: string | null;
  displayName: string | null;
  signedInAt: string | null;
  quotaUsed: number | null;
  quotaTotal: number | null;
  quotaAt: string | null;
  lastError: string | null;
  /** iCloud: the ~30-day trust-token countdown. */
  trust: TrustStatus | null;
}

/** iCloud trust token: Apple asks for a new code about every 30 days. */
export interface TrustStatus {
  state: "ok" | "expires_soon" | "due";
  daysLeft: number;
  verifiedAt: string;
  expiresAt: string;
}

/** The next step of the iCloud sign-in dialog. */
export type ICloudStep =
  | { step: "code"; sms: boolean; prompt: string; error: string | null }
  | { step: "choosePhone"; options: { value: string; label: string }[]; prompt: string }
  | { step: "question"; prompt: string }
  | { step: "connected"; account: string; trust: TrustStatus | null };

export type ICloudProblem =
  | "web_access_off"
  | "stale_session"
  | "trust_expired"
  | "advanced_data_protection"
  | "wrong_password"
  | "wrong_code"
  | "not_signed_in";

export interface ICloudFailure {
  problem: ICloudProblem | null;
  title: string;
  message: string;
  /** The dialog can stay on the code step (wrong code). */
  retry: boolean;
}

export type ICloudResult = { Ok: ICloudStep } | { Err: ICloudFailure };

/** Something that needs the user soon (dashboard banner, notification). */
export interface Reminder {
  kind: CloudKind;
  level: "reverify_needed" | "expires_soon" | "due";
  title: string;
  message: string;
}

export interface AccountsView {
  vault: VaultView;
  accounts: AccountView[];
}

export interface SignInStarted {
  kind: CloudKind;
  url: string;
  browserOpened: boolean;
}
