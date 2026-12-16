// Phase 2: drives the real Accounts screen, the vault card and the editor's
// cloud destinations against the local fake cloud (run.sh GUI_SHOTS=cloud).
// Sign-in goes through the app's real loopback flow; the "browser" is the
// debug-only RUSTASH_TEST_BROWSER=fetch, which follows the fake's redirect.
// run.sh prepends: const ENV = {...};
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
  const waitFor = async (fn, what, ms = 30000) => {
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
  const acct = (k) => R.S.accounts && R.S.accounts.accounts.find((a) => a.kind === k);
  const theme = async (t) => {
    await inv("set_setting", { key: "theme", value: t });
    R.A.reload();
    await sleep(500);
    document.documentElement.dataset.theme = t;
  };
  async function signIn(k, shot) {
    click(`#acct-${k} [data-action="sign-in"]`);
    await waitFor(() => document.querySelector(".modal") && R.S.accounts, "sign-in modal");
    if (shot) await mark(shot + "-waiting", 600);
    await waitFor(() => acct(k).state === "signed_in", k + " signed in");
    await sleep(300);
    if (shot) await mark(shot + "-done");
    click('.modal [data-action="close-modal"]');
    await sleep(300);
  }
  try {
    if (ENV.pass === "light") {
      await inv("init_config", { providers: { icloud: false, gdrive: true, onedrive: true } });
      await theme("light");
      await inv("save_source", {
        input: {
          id: "",
          name: "Documents",
          path: ENV.docs,
          includeInRunAll: true,
          exclude: { folders: [], files: [], extensions: ["log", "tmp"], patterns: [], maxFileSize: null, excludeHidden: null, excludeJunk: null, respectGitignore: null, caseInsensitive: null },
          targets: [{ id: "", kind: "local", path: ENV.backup + "/Documents" }],
        },
      });
      R.A.reload();
      await sleep(600);
      R.go("accounts");
      await waitFor(() => acct("onedrive"), "accounts loaded");
      await mark("c01-accounts-signed-out");
      // Editor before sign-in: cloud cards point to Accounts.
      R.startEdit(R.S.snap.sources[0]);
      await sleep(300);
      click("#tab-dests");
      await mark("c02-editor-not-signed-in");
      click('[data-action="cancel-edit"]');
      R.go("accounts");
      await sleep(300);
      await signIn("onedrive", "c03-signin-onedrive");
      await signIn("gdrive");
      await mark("c04-accounts-signed-in");
      click('[data-action="recovery-pass"]');
      await sleep(300);
      await mark("c05-recovery-passphrase-dialog", 600);
      type("#np-a", "correct horse battery");
      type("#np-b", "correct horse battery");
      click('[data-action="newpass-ok"]');
      await waitFor(() => R.S.accounts.vault.passphraseSlot, "passphrase set", 30000);
      await sleep(400);
      await mark("c06-accounts-vault-ready");
      // Editor: both cloud destinations on.
      R.startEdit(R.S.snap.sources[0]);
      await sleep(300);
      click("#tab-dests");
      click("#dc-gdrive");
      await sleep(200);
      // Switched on, the new folder is named after the source folder.
      const srcBase = R.S.snap.sources[0].path.split(/[\\/]/).pop();
      if ($("#cloud-gdrive-parent").value !== "Rustash" || $("#cloud-gdrive").value !== srcBase)
        throw new Error(`default ${$("#cloud-gdrive-parent").value} / ${$("#cloud-gdrive").value}, want Rustash / ${srcBase}`);
      // Parent folder + new folder: a nested path the first run creates.
      type("#cloud-gdrive-parent", "Backups/2026");
      type("#cloud-gdrive", "");
      if (!/name for the new folder/.test($("#cloud-gdrive-hint").textContent)) throw new Error("empty new folder accepted");
      type("#cloud-gdrive", "Docs");
      if (!$("#cloud-gdrive-hint").textContent.includes("My Drive / Backups / 2026 / Docs")) throw new Error("hint: " + $("#cloud-gdrive-hint").textContent);
      click("#dc-onedrive");
      await sleep(300);
      await mark("c07-editor-cloud-dests");
      click('[data-action="save-source"]');
      await waitFor(() => R.ui.view === "dashboard" && R.S.snap.sources[0].targets.length === 3, "saved with cloud targets");
      const gd = R.S.snap.sources[0].targets.find((t) => t.kind === "gdrive");
      if (gd.path !== "Backups/2026/Docs") throw new Error("Google Drive path saved as " + gd.path);
      R.A.run({ dataset: { id: R.S.snap.sources[0].id } });
      await waitFor(() => R.live.run && R.live.run.finished, "cloud run", 300000);
      const jobs = [...R.live.run.jobs.values()].map((j) => `${j.kind}:${j.done ? j.done.status : "?"}:${j.location}`);
      await inv("dev_mark", { name: "info:jobs " + jobs.join(" | ") });
      R.go("dashboard");
      await sleep(800);
      await mark("c08-dashboard-after-cloud-run");
    } else {
      await theme("dark");
      R.go("accounts");
      await waitFor(() => acct("onedrive") && acct("onedrive").state === "signed_in", "accounts loaded");
      await mark("c11-accounts-dark");
      click('#acct-onedrive [data-action="sign-out"]');
      await sleep(300);
      await mark("c12-sign-out-confirm", 600);
      click('.modal .btn.danger, .modal [data-action="modal-ok"]');
      await waitFor(() => acct("onedrive").state === "signed_out", "signed out");
      await sleep(300);
      await mark("c13-accounts-onedrive-signed-out");
      R.startEdit(R.S.snap.sources[0]);
      await sleep(300);
      click("#tab-dests");
      await mark("c14-editor-dark-onedrive-signed-out");
      click('[data-action="cancel-edit"]');
      R.go("accounts");
      await sleep(300);
      await signIn("onedrive", "c15-signin-dark");
      R.startEdit(R.S.snap.sources[0]);
      await sleep(300);
      click("#tab-dests");
      await mark("c16-editor-dark-cloud-dests");
      click('[data-action="cancel-edit"]');
    }
    await mark("done", 200);
  } catch (e) {
    await inv("dev_mark", { name: "error:" + (e && e.message ? e.message : String(e)) });
  }
})();
