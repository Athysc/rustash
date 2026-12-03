// Light / dark / system theme (D9). The choice lives in config.toml
// (`settings.theme`); "system" follows OS changes live.
import type { Theme } from "../services/types";

const media = window.matchMedia("(prefers-color-scheme: dark)");
let current: Theme = "system";

export function applyTheme(choice: Theme): void {
  current = choice;
  const resolved = choice === "system" ? (media.matches ? "dark" : "light") : choice;
  document.documentElement.dataset.theme = resolved;
}

export function followSystemTheme(): void {
  applyTheme(current);
  media.addEventListener("change", () => applyTheme(current));
}
