// Light / dark / system theme (D9, plan §3.2). The choice is persisted in
// config.toml from Phase 1b; until then it follows the system preference.
export type ThemeChoice = "system" | "light" | "dark";

const media = window.matchMedia("(prefers-color-scheme: dark)");

export function applyTheme(choice: ThemeChoice): void {
  const resolved = choice === "system" ? (media.matches ? "dark" : "light") : choice;
  document.documentElement.dataset.theme = resolved;
}

export function followSystemTheme(getChoice: () => ThemeChoice): void {
  applyTheme(getChoice());
  media.addEventListener("change", () => applyTheme(getChoice()));
}
