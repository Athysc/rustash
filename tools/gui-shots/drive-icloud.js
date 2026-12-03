// Phase 3: drives the real iCloud Accounts card, the sign-in dialog (Apple ID
// + password, 6-digit code, "Text me instead"), the editor's iCloud
// destination and a mirror run, against `rustash-fakecloud icloud` (run.sh
// GUI_SHOTS=icloud). The fake plays Apple's side of the sign-in; file
// operations go through the real slim rclone sidecar into a local folder
// standing in for iCloud Drive. No Apple account is used.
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
  const phase = () => document.querySelector(".modal-body") && document.querySelector(".modal-body").innerHTML;
  const theme = async (t) => {
    await inv("set_setting", { key: "theme", value: t });
    R.A.reload();
    await sleep(500);
    document.documentElement.dataset.theme = t;
  };
  const typeCode = async (code) => {
    // One digit per box, as a person types.
    for (let i = 0; i < code.length; i++) {
      const el = $(`#code-${i}`);
      el.value = code[i];
      el.dispatchEvent(new Event("input", { bubbles: true }));
      await sleep(60);
    }
  };
  const reloadAccounts = async () => {
    R.go("dashboard");
    await sleep(200);
    R.go("accounts");
    await R.loadAccounts();
    await sleep(400);
  };
  try {
    if (ENV.pass === "light") {
      await inv("init_config", { providers: { icloud: true, gdrive: false, onedrive: false } });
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
      await waitFor(() => acct("icloud"), "accounts loaded");
      await mark("i01-accounts-icloud-signed-out");

      click('#acct-icloud [data-action="icloud-sign-in"]');
      await waitFor(() => document.querySelector("#ic-user"), "sign-in dialog");
      await mark("i02-signin-apple-id", 600);
      // Wrong password first: the dialog stays on step 1 with Apple's answer.
      type("#ic-user", ENV.appleId);
      type("#ic-pw", "not the password");
      click('.modal [data-action="icloud-continue"]');
      await waitFor(() => /Apple ID or password/.test(phase()), "wrong password shown");
      await mark("i03-signin-wrong-password", 600);
      type("#ic-pw", ENV.password);
      click('.modal [data-action="icloud-continue"]');
      await waitFor(() => document.querySelector("#code-0"), "code step");
      await mark("i04-signin-code", 600);
      // Wrong code: stays on the code step.
      await typeCode("000000");
      await waitFor(() => /did not accept/.test(phase()) && document.querySelector("#code-0"), "wrong code shown");
      await mark("i05-signin-wrong-code", 600);
      // Text me instead → choose the phone → SMS code.
      click('.modal [data-action="icloud-sms"]');
      await waitFor(() => document.querySelector('input[name="ic-phone"]'), "phone choice");
      await mark("i06-signin-choose-phone", 600);
      click('.modal [data-action="icloud-phone-send"]');
      await waitFor(() => document.querySelector("#code-0") && /text message/.test(phase()), "sms code step");
      await mark("i07-signin-sms-code", 600);
      await typeCode(ENV.smsCode);
      await waitFor(() => /iCloud Drive connected/.test(phase()), "connected");
      await mark("i08-signin-connected");
      click('.modal [data-action="close-modal"]');
      await reloadAccounts();
      await waitFor(() => acct("icloud").state === "signed_in", "signed in");
      await mark("i09-accounts-icloud-connected");

      // Editor: turn on the iCloud destination and save.
      R.startEdit(R.S.snap.sources[0]);
      await sleep(300);
      click("#tab-dests");
      click("#dc-icloud");
      await sleep(300);
      await mark("i10-editor-icloud-dest");
      click('[data-action="save-source"]');
      await waitFor(() => R.ui.view === "dashboard" && R.S.snap.sources[0].targets.some((t) => t.kind === "icloud"), "saved with iCloud");
      // Mirror run to the local stand-in for iCloud Drive (real sidecar).
      R.A.run({ dataset: { id: R.S.snap.sources[0].id } });
      await waitFor(() => R.live.run && R.live.run.jobs && [...R.live.run.jobs.values()].some((j) => j.kind === "icloud" && j.filesDone > 0), "iCloud upload under way", 120000).catch(() => null);
      await mark("i11-activity-icloud-run", 300);
      await waitFor(() => R.live.run && R.live.run.finished, "iCloud run", 600000);
      await sleep(500);
      await mark("i12-activity-icloud-run-finished");
      R.go("dashboard");
      await sleep(800);
      await mark("i13-dashboard-after-icloud-run");
      // Trust token close to its 30 days: countdown + dashboard reminder.
      await mark("age-signin", 400);
      await reloadAccounts();
      await mark("i14-accounts-reverify-soon");
      R.go("dashboard");
      await sleep(800);
      await mark("i15-dashboard-reverify-reminder");
    } else {
      await theme("dark");
      R.go("accounts");
      await waitFor(() => acct("icloud") && acct("icloud").state === "signed_in", "accounts loaded");
      await mark("i21-accounts-dark");
      // Apple expires the trust token: Test → Re-verify needed.
      await mark("expire-trust", 300);
      click('#acct-icloud [data-action="test-account"]');
      await waitFor(() => acct("icloud").state === "needs_reauth", "needs re-verify", 60000);
      await sleep(600);
      await mark("i22-accounts-reverify-needed");
      R.go("dashboard");
      await sleep(800);
      await mark("i23-dashboard-reverify-needed");
      R.startEdit(R.S.snap.sources[0]);
      await sleep(300);
      click("#tab-dests");
      await mark("i24-editor-dark-reverify-needed");
      click('[data-action="cancel-edit"]');
      // Re-verify: saved session, only a new code.
      await mark("restore-trust", 300);
      R.go("accounts");
      await sleep(300);
      click('#acct-icloud [data-action="icloud-reverify"]');
      await waitFor(() => document.querySelector("#code-0"), "re-verify code step", 60000);
      await mark("i25-reverify-code", 600);
      await typeCode(ENV.code);
      await waitFor(() => /iCloud verified/.test(phase()), "verified");
      await mark("i26-reverify-done");
      click('.modal [data-action="close-modal"]');
      await reloadAccounts();
      await waitFor(() => acct("icloud").state === "signed_in", "signed in again");
      await mark("i27-accounts-dark-connected");
      // Web access off: the dialog explains the setting.
      await mark("web-access-off", 300);
      // Apple's 412 comes when Rustash lists iCloud Drive after the code.
      click('#acct-icloud [data-action="icloud-reverify"]');
      await waitFor(() => document.querySelector("#code-0"), "code step", 60000);
      await typeCode(ENV.code);
      await waitFor(() => /Access iCloud Data on the Web/.test(phase() || ""), "web access message", 60000);
      await mark("i28-reverify-web-access-off", 600);
      click('.modal [data-action="close-modal"]');
      await reloadAccounts();
      await mark("i29-accounts-dark-after-web-access-off");
      // Disconnect.
      click('#acct-icloud [data-action="sign-out"]');
      await sleep(300);
      await mark("i30-disconnect-confirm", 600);
      click('.modal .btn.danger, .modal [data-action="modal-ok"]');
      await waitFor(() => acct("icloud").state === "signed_out", "signed out");
      await sleep(300);
      await mark("i31-accounts-dark-signed-out");
    }
    await mark("done", 200);
  } catch (e) {
    await inv("dev_mark", { name: "error:" + (e && e.message ? e.message : String(e)) });
  }
})();
