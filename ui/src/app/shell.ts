// Sidebar and the first-run dashboard, ported from the approved mockup.
// Navigation and every feature view arrive in Phase 1b; until then the
// non-dashboard items are visibly disabled instead of pretending to work.
import { brandMark, icon, type IconName } from "../ui/icons";
import type { AppInfo } from "../services/ipc";

const esc = (s: string): string =>
  s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);

function navItem(label: string, ic: IconName, current: boolean): string {
  const attrs = current ? 'aria-current="page"' : 'disabled title="Coming in Phase 1b"';
  return `<button class="nav-item" ${attrs}>${icon(ic, 17)}<span>${label}</span></button>`;
}

export function renderSidebar(el: HTMLElement, info: AppInfo): void {
  const platform = info.platform === "windows" ? "Windows" : info.platform === "linux" ? "Linux" : info.platform;
  el.innerHTML = `
    <div class="brand">
      <div class="brand-mark">${brandMark()}</div>
      <div><div class="brand-name">Rustash</div><div class="brand-sub">One-way mirror backups</div></div>
    </div>
    ${navItem("Dashboard", "home", true)}
    ${navItem("Activity", "activity", false)}
    ${navItem("History", "history", false)}
    <div class="nav-label">Configure</div>
    ${navItem("Accounts", "key", false)}
    ${navItem("Automation", "terminal", false)}
    ${navItem("Settings", "gear", false)}
    <div class="nav-spacer"></div>
    <div class="sidebar-foot"><span>v${esc(info.version)}</span><span>${esc(platform)}</span></div>`;
}

export function renderDashboard(el: HTMLElement, info: AppInfo): void {
  const cfg = info.configPath
    ? `Configuration file: <code>${esc(info.configPath)}</code>`
    : "Configuration file location is shown when running inside the desktop app.";
  el.innerHTML = `<div class="page">
    <div class="page-head">
      <div><h1>Dashboard</h1><p>No sources yet · one-way mirror</p></div>
      <div class="actions">
        <button class="btn" disabled title="Coming in Phase 1b">${icon("plus")} Add source</button>
      </div>
    </div>
    <div class="banner info">${icon("info", 18)}<div class="grow"><b>Early development build (Phase 0)</b>
      This window shows the approved layout only. Backups run from the command line first (Phase 1),
      then from this app (Phase 1b).</div></div>
    <div class="card empty" style="margin-top:18px">
      <div class="ill">${icon("folder", 40)}</div>
      <h2>Add your first folder</h2>
      <p>Pick a folder to protect, then choose where its mirror goes: a local drive, iCloud Drive, Google Drive or OneDrive.</p>
      <p class="muted small" style="margin-top:12px">${cfg}</p>
    </div>
  </div>`;
}
