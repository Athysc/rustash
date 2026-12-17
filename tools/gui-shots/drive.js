// Drives the real Rustash UI (debug build, RUSTASH_DEV_SCRIPT) through
// onboarding, editing, dry run, real runs, the deletion confirmation,
// history and settings. Every step goes through the app's own event
// handlers and IPC; only the native folder dialog is bypassed (paths are
// typed into the same fields). `dev_mark` tells run.sh when to screenshot
// or to act on the filesystem. run.sh prepends: const ENV = {...};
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
  const type = (sel, v) => {
    const el = $(sel);
    el.value = v;
    el.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const change = (sel, v) => {
    const el = $(sel);
    el.value = v;
    el.dispatchEvent(new Event("change", { bubbles: true }));
  };
  const enter = (sel) => $(sel).dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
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

  async function addSource(name, path, dest, opts = {}) {
    R.startEdit(null, { path });
    await sleep(300);
    type("#f-name", name);
    if (opts.exclude === false) click("#f-enabled");
    if (opts.tree) await opts.tree();
    if (opts.shot) await mark(opts.shot + "-general");
    click("#tab-dests");
    type("#local-input", dest);
    enter("#local-input");
    await sleep(400);
    if (opts.shot) await mark(opts.shot + "-dests");
    if (opts.excl) {
      click("#tab-excl");
      await waitFor(() => R.ui.preview.report && !R.ui.preview.loading, "preview");
      await opts.excl();
    }
    click('[data-action="save-source"]');
    await waitFor(() => R.ui.view === "dashboard" && R.S.snap.sources.some((s) => s.name === name), "saved " + name);
  }

  try {
    if (ENV.pass === "light") {
      document.documentElement.dataset.theme = "light";
      await mark("01-onboarding-welcome");
      click("#onb-next");
      await sleep(300);
      click("#prov-gdrive");
      click("#prov-icloud");
      await mark("02-onboarding-providers");
      click("#onb-next");
      await waitFor(() => R.S.snap.exists && R.ui.onbStep === 2, "config created");
      await inv("set_setting", { key: "theme", value: "light" });
      document.documentElement.dataset.theme = "light";
      await mark("03-onboarding-add-folder");

      await addSource("Documents", ENV.docs, ENV.backup + "/Documents", {
        shot: "04-editor",
        tree: async () => {
          // "What to back up": expand a folder in the real tree, uncheck one
          // subfolder (pointer) and one file (keyboard: focus + Space).
          await waitFor(() => document.querySelector('[data-action="tree-twisty"][data-path="Archive"]'), "tree");
          click('[data-action="tree-twisty"][data-path="Archive"]');
          await waitFor(() => document.querySelector('[data-action="tree-check"][data-path="Archive/Old Scans"]'), "subtree");
          click('[data-action="tree-check"][data-path="Archive/Old Scans"]');
          await sleep(300);
          const fin = $('[role="treeitem"][data-tpath="Finance"]');
          fin.focus();
          fin.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
          await waitFor(() => document.querySelector('[role="treeitem"][data-tpath="Finance/2026 Taxes.pdf"]'), "finance");
          const pdf = $('[role="treeitem"][data-tpath="Finance/2026 Taxes.pdf"]');
          pdf.focus();
          pdf.dispatchEvent(new KeyboardEvent("keydown", { key: " ", bubbles: true }));
          await sleep(300);
          const st = (p) => $(`[role="treeitem"][data-tpath="${p}"]`).getAttribute("aria-checked");
          if (st("Archive") !== "mixed" || st("Archive/Old Scans") !== "false" || st("Finance/2026 Taxes.pdf") !== "false" || st("Notes") !== "true")
            throw new Error("tree states: " + ["Archive", "Archive/Old Scans", "Finance/2026 Taxes.pdf", "Notes"].map(st).join(","));
        },
        excl: async () => {
          type("#ext-input", "log");
          enter("#ext-input");
          click("#rule-input"); // focus
          click('[data-action="rule-kind"][data-v="glob"]');
          type("#rule-input", "**/*.bak");
          enter("#rule-input");
          await sleep(600);
          await waitFor(() => R.ui.preview.report && !R.ui.preview.loading, "preview 2");
          await mark("06-editor-exclusions", 1800);
        },
      });
      await addSource("Projects", ENV.projects, ENV.backup + "/Projects");
      await addSource("Bulk", ENV.bulk, ENV.backup + "/Bulk", { exclude: false });
      await mark("07-dashboard-new");

      // Dry run → Run for real.
      click(`[data-action="dry"][data-id="${srcId("Documents")}"]`);
      await waitFor(() => R.live.dryModal && R.live.dryModal.finished, "dry run");
      await mark("08-dry-run");
      click('[data-action="dry-to-run"]');
      await waitFor(() => R.live.run && R.live.run.jobs.size, "run started");
      await mark("09-run-progress", 200);
      await waitFor(() => R.live.run.finished, "run finished");
      await mark("10-run-done");

      // Deletion limit: 25 files, then delete 40 in the source (run.sh).
      R.go("settings");
      await sleep(300);
      change("#set-count", "25");
      await waitFor(() => R.S.snap.settings.maxDeleteCount === 25, "limit saved");
      await mark("11-settings");
      await mark("delete-files", 1500);
      R.go("dashboard");
      await sleep(300);
      click(`[data-action="run"][data-id="${srcId("Documents")}"]`);
      await waitFor(() => document.querySelector('[data-action="limit-ok"]'), "confirm dialog");
      document.querySelector(".modal details")?.setAttribute("open", "");
      await mark("12-confirm-dialog");
      click('[data-action="limit-ok"]');
      await waitFor(() => R.live.run.finished, "confirmed run finished");
      await mark("13-run-after-confirm");

      R.go("history");
      await waitFor(() => R.S.historyLoaded && R.S.history.length >= 3, "history");
      click('tr[data-action="hist-toggle"]');
      await waitFor(() => Array.isArray(R.S.events.get(R.S.history[0].id)), "events");
      await mark("14-history");
      R.go("automation");
      await mark("15-automation");
      R.go("accounts");
      await mark("16-accounts");

      // A real CLI run of "Bulk" holds its lock (run.sh starts it).
      R.go("dashboard");
      await mark("start-cli", 300);
      await waitFor(() => Object.keys(R.S.poll?.locks ?? {}).length, "CLI lock seen", 20000);
      await mark("17-dashboard-cli-running", 600);
      R.go("activity");
      await mark("18-activity-cli-running", 400);
      await waitFor(() => !Object.keys(R.S.poll?.locks ?? {}).length, "CLI done", 120000);
      await sleep(3500);
      R.go("dashboard");
      await mark("19-dashboard-after");
    } else {
      R.go("settings");
      await sleep(300);
      click('[data-action="theme"][data-v="dark"]');
      await waitFor(() => R.S.snap.settings.theme === "dark", "dark saved");
      await mark("d11-settings");
      R.go("dashboard");
      await mark("d07-dashboard");
      R.startEdit(R.S.snap.sources.find((s) => s.name === "Documents"));
      await sleep(300);
      await mark("d04-editor-general");
      click("#tab-dests");
      await mark("d05-editor-dests");
      click("#tab-excl");
      await waitFor(() => R.ui.preview.report && !R.ui.preview.loading, "preview");
      await mark("d06-editor-exclusions", 1500);
      click('[data-action="cancel-edit"]');
      await mark("delete-files", 1500);
      click(`[data-action="dry"][data-id="${srcId("Documents")}"]`);
      await waitFor(() => R.live.dryModal && R.live.dryModal.finished, "dry run");
      await mark("d08-dry-run");
      click('[data-action="dry-to-run"]');
      await waitFor(() => document.querySelector('[data-action="limit-skip"]'), "confirm dialog");
      await mark("d12-confirm-dialog");
      click('[data-action="limit-skip"]');
      await waitFor(() => R.live.run.finished, "run finished");
      await mark("d13-run-deletions-skipped");
      R.go("history");
      await waitFor(() => R.S.historyLoaded, "history");
      click('tr[data-action="hist-toggle"]');
      await sleep(800);
      await mark("d14-history");
      R.go("automation");
      await mark("d15-automation");
      R.go("accounts");
      await mark("d16-accounts");
      R.go("activity");
      await mark("d18-activity");
      // A longer GUI run (16,000 changed files) to see live progress, then Cancel.
      await mark("touch-bulk", 300);
      R.go("dashboard");
      await sleep(300);
      click(`[data-action="run"][data-id="${srcId("Bulk")}"]`);
      await waitFor(() => R.live.run && [...R.live.run.jobs.values()].some((j) => j.filesDone > 800), "bulk progress", 90000);
      await mark("d09-run-progress", 100);
      click('[data-action="cancel-run"]');
      await sleep(250);
      await mark("d09b-cancel-confirm", 100);
      click('[data-action="modal-ok"]');
      await waitFor(() => R.live.run.finished, "cancelled", 60000);
      await mark("d10-run-cancelled");
    }
    await mark("done", 200);
  } catch (e) {
    await inv("dev_mark", { name: "error: " + (e && e.message) + " view=" + (window.__rustash && window.__rustash.ui.view) + " toast=" + [...document.querySelectorAll(".toast")].map((t) => t.textContent).join(" / ") });
  }
})();
