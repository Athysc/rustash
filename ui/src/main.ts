import "./styles/mockup.css";
import "./styles/app.css";
import { renderDashboard, renderSidebar } from "./app/shell";
import { followSystemTheme } from "./app/theme";
import { appInfo } from "./services/ipc";

async function boot(): Promise<void> {
  followSystemTheme(() => "system");
  const info = await appInfo();
  renderSidebar(document.getElementById("sidebar")!, info);
  renderDashboard(document.getElementById("main")!, info);
}

void boot();
