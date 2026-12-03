// Typed wrappers over Tauri commands. TODO(phase-1b): generate these types
// from Rust with ts-rs (plan §3.2).
import { invoke, isTauri } from "@tauri-apps/api/core";

export interface AppInfo {
  version: string;
  platform: "linux" | "windows" | string;
  configPath: string | null;
}

/** App info from the Rust side; falls back when opened in a plain browser (`npm run dev`). */
export async function appInfo(): Promise<AppInfo> {
  if (!isTauri()) {
    return { version: "dev", platform: "browser", configPath: null };
  }
  return invoke<AppInfo>("app_info");
}
