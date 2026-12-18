// Typed wrappers over the Tauri commands in src-tauri/src/commands.rs.
import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  AccountsView,
  AppInfo,
  CloudKind,
  EventRow,
  GuiEvent,
  ICloudResult,
  ImportSummary,
  PathInfo,
  PollDto,
  PreviewReport,
  Providers,
  RunRow,
  Reminder,
  RunSelection,
  Settings,
  SignInStarted,
  Snapshot,
  SourceInput,
  TreeEntry,
} from "./types";

export const inApp = isTauri();

/** Errors from commands are plain strings meant for the user. */
export function errText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : JSON.stringify(e);
}

export const api = {
  appInfo: (): Promise<AppInfo> =>
    inApp
      ? invoke("app_info")
      : Promise.resolve({
          version: "dev",
          platform: "browser",
          configPath: null,
          dataDir: null,
          cliCommand: "rustash",
          cliPath: null,
          cliOnPath: false,
          logDir: null,
          logError: null,
          updater: false,
        }),
  applyDesktopSettings: (): Promise<void> => (inApp ? invoke("apply_desktop_settings") : Promise.resolve()),
  checkUpdate: (): Promise<string | null> => invoke("check_update"),
  installUpdate: (): Promise<void> => invoke("install_update"),
  /** Tray menu actions forwarded by the app ("run-all", "dry-run-all"). */
  onTrayAction: (f: (action: string) => void): void => {
    if (inApp) void listen<string>("tray-action", (e) => f(e.payload));
  },
  snapshot: (): Promise<Snapshot> => invoke("snapshot"),
  poll: (): Promise<PollDto> => invoke("poll"),
  initConfig: (providers: Providers): Promise<void> => invoke("init_config", { providers }),
  setProviderEnabled: (kind: CloudKind, enabled: boolean): Promise<void> => invoke("set_provider_enabled", { kind, enabled }),
  setInclude: (sourceId: string, on: boolean): Promise<void> => invoke("set_include", { sourceId, on }),
  reorderSources: (ids: string[]): Promise<void> => invoke("reorder_sources", { ids }),
  setSetting: <K extends keyof Settings>(key: K, value: Settings[K]): Promise<void> => invoke("set_setting", { key, value }),
  saveSource: (input: SourceInput): Promise<string> => invoke("save_source", { input }),
  deleteSource: (id: string): Promise<void> => invoke("delete_source", { id }),
  previewDraft: (input: SourceInput): Promise<PreviewReport> => invoke("preview_draft", { input }),
  listEntries: (roots: string[], rel: string, depth: number): Promise<TreeEntry[]> => invoke("list_entries", { roots, rel, depth }),
  pathInfo: (path: string): Promise<PathInfo> => invoke("path_info", { path }),
  pickFolder: (title: string, start?: string): Promise<string | null> => invoke("pick_folder", { title, start: start || null }),
  pickFile: (title: string, start?: string): Promise<string | null> => invoke("pick_file", { title, start: start || null }),
  pickConfigFile: (save: boolean): Promise<string | null> => invoke("pick_config_file", { save }),
  configText: (): Promise<string> => invoke("config_text"),
  exportConfig: (dest: string): Promise<void> => invoke("export_config", { dest }),
  inspectImport: (file: string): Promise<ImportSummary> => invoke("inspect_import", { file }),
  installImport: (file: string): Promise<void> => invoke("install_import", { file }),
  openPath: (path: string): Promise<void> => invoke("open_path", { path }),
  revealPath: (path: string): Promise<void> => invoke("reveal_path", { path }),
  history: (limit: number, sourceId?: string): Promise<RunRow[]> => invoke("history", { limit, sourceId: sourceId ?? null }),
  runEvents: (runId: number): Promise<EventRow[]> => invoke("run_events", { runId }),
  /** `targets`: only these destinations (kinds such as "icloud", or target ids); empty = all. */
  startRun: (selection: RunSelection, dryRun: boolean, onEvent: (e: GuiEvent) => void, targets: string[] = []): Promise<void> => {
    const channel = new Channel<GuiEvent>();
    channel.onmessage = onEvent;
    return invoke("start_run", { selection, dryRun, targets, channel });
  },
  answerConfirmation: (confirmed: boolean): Promise<void> => invoke("answer_confirmation", { confirmed }),
  cancelRun: (): Promise<boolean> => invoke("cancel_run"),
  accountsView: (): Promise<AccountsView> => invoke("accounts_view"),
  beginSignIn: (kind: CloudKind): Promise<SignInStarted> => invoke("begin_sign_in", { kind }),
  finishSignIn: (kind: CloudKind): Promise<void> => invoke("finish_sign_in", { kind }),
  cancelSignIn: (): Promise<void> => invoke("cancel_sign_in"),
  signOut: (kind: CloudKind): Promise<void> => invoke("sign_out", { kind }),
  refreshAccount: (kind: CloudKind): Promise<void> => invoke("refresh_account", { kind }),
  icloudBegin: (appleId: string, password: string): Promise<ICloudResult> => invoke("icloud_begin", { appleId, password }),
  icloudReverify: (): Promise<ICloudResult> => invoke("icloud_reverify"),
  icloudAnswer: (answer: string): Promise<ICloudResult> => invoke("icloud_answer", { answer }),
  icloudCancel: (): Promise<void> => invoke("icloud_cancel"),
  reminders: (): Promise<Reminder[]> => (inApp ? invoke("reminders") : Promise.resolve([])),
  unlockVault: (passphrase: string): Promise<void> => invoke("unlock_vault", { passphrase }),
  setRecoveryPassphrase: (passphrase: string): Promise<void> => invoke("set_recovery_passphrase", { passphrase }),
  setKeyringUnlock: (on: boolean): Promise<void> => invoke("set_keyring_unlock", { on }),
  exportVault: (passphrase: string): Promise<string | null> => invoke("export_vault", { passphrase }),
};
