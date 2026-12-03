// Phase 4 screenshots (GUI_SHOTS=desktop): Settings → Desktop (notifications,
// tray, close-to-tray, log folder), the editor save bar on a short tab, the
// deletion dialog with a long destination path, keyboard focus, and run
// notifications recorded by the debug-only RUSTASH_TEST_NOTIFY hook (the
// window sits on a headless output without focus, so notifications fire).
// run.sh prepares the config with the CLI and prepends: const ENV = {...};
(async () => {
  const inv = window.__TAURI_INTERNALS__.invoke;
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const mark = async (name, after = 1400) => {
    await sleep(350);
    await inv("dev_mark", { name });
    await sleep(after);
  };
  const $ = (sel) => {
    const el = document.querySelector(sel);
    if (!el) throw new Error("missing " + sel);
    return el;
  };
  const click = (sel) => $(sel).click();
  const change = (sel, v) => {
    const el = $(sel);
    el.value = v;
    el.dispatchEvent(new Event("change", { bubbles: true }));
  };
  const waitFor = async (fn, what, ms = 60000) => {
    const t = Date.now();
    for (;;) {
      try {
        const v = fn();
        if (v) return v;
      } catch {
        /* not yet */
      }
      if (Date.now() - t > ms) throw new Error("timeout: " + what);
      await sleep(100);
    }
  };
  const R = await waitFor(() => window.__rustash && window.__rustash.S.snap && window.__rustash, "app ready");
  const srcId = (name) => R.S.snap.sources.find((s) => s.name === name).id;
  const dark = ENV.pass === "dark";
  try {
    await inv("set_setting", { key: "theme", value: ENV.pass });
    await R.A["theme"]?.({ dataset: { v: ENV.pass } });
    await sleep(400);

    // Settings → Desktop section.
    R.go("settings");
    await sleep(400);
    document.querySelector("#set-notif").closest(".card").scrollIntoView({ block: "center" });
    await mark(dark ? "d01-settings-desktop" : "01-settings-desktop");
    if (dark) {
      await mark("done", 200);
      return;
    }
    // Close-to-tray on (persisted, tray applied).
    click("#set-ctt");
    await waitFor(() => R.S.snap.settings.closeToTray === true, "close-to-tray saved");
    document.querySelector("#set-ctt").closest(".card").scrollIntoView({ block: "center" });
    await mark("02-settings-close-to-tray");

    // Keyboard focus ring on the tab list.
    R.A.edit({ dataset: { id: srcId("Documents") } });
    await sleep(500);
    $("#tab-general").focus();
    $("#tab-general").dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    await waitFor(() => R.ui.etab === "dests", "arrow key switched tab");
    await mark("03-editor-tabs-keyboard-focus");
    // Short tab: the save bar sits at the bottom of the window.
    click("#tab-general");
    await sleep(400);
    await mark("04-editor-short-tab-footer");
    click('[data-action="cancel-edit"]');
    await sleep(300);

    // A finished run while the window is in the background → notification.
    click(`[data-action="run"][data-id="${srcId("Documents")}"]`);
    await waitFor(() => R.live.run && R.live.run.finished, "first run");
    await mark("05-run-done");

    // Deletion limit with a long destination path.
    await mark("delete-files", 1500);
    R.go("dashboard");
    await sleep(300);
    click(`[data-action="run"][data-id="${srcId("Documents")}"]`);
    await waitFor(() => document.querySelector('[data-action="limit-ok"]'), "confirm dialog");
    await sleep(600);
    await mark("06-confirm-dialog-long-path");
    document.querySelector(".modal details")?.setAttribute("open", "");
    await mark("07-confirm-dialog-open");
    click('[data-action="limit-skip"]');
    await waitFor(() => R.live.run.finished, "skipped run finished");
    await mark("08-run-deletions-skipped");

    // Tray "Run all" goes through the window (the tray emits tray-action).
    await inv("plugin:event|emit", { event: "tray-action", payload: "dry-run-all" });
    await waitFor(() => R.live.dryModal && R.live.dryModal.finished, "tray dry run all");
    await mark("09-tray-dry-run-all");
    click('[data-action="dismiss-modal"]');
    await mark("tray-check", 800);
    await mark("close-window", 2500);
    await mark("done", 400);
  } catch (e) {
    await inv("dev_mark", { name: "error:" + (e && e.message ? e.message : e) });
  }
})();
