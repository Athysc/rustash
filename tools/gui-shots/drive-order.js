// GUI_SHOTS=order: the dashboard's manual source order (drag the grip with
// the pointer, and ↑ / ↓ / Home / End on a focused grip) and changing a local
// destination folder in the editor. run.sh sets up three sources with the
// CLI and checks afterwards that the CLI sees the order the GUI saved.
// The native folder dialog is bypassed: the "pick:<path>" mark makes run.sh
// write the answer to RUSTASH_TEST_PICK_FOLDER (debug builds only).
// run.sh prepends: const ENV = {...};
(async () => {
  const inv = window.__TAURI_INTERNALS__.invoke;
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const mark = async (name, after = 1200) => {
    await sleep(350);
    await inv("dev_mark", { name });
    await sleep(after);
  };
  const $ = (sel) => {
    const el = document.querySelector(sel);
    if (!el) throw new Error("missing " + sel);
    return el;
  };
  const waitFor = async (fn, what, ms = 20000) => {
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
  const names = async () => (await inv("snapshot")).sources.map((s) => s.name);
  const domNames = () => [...document.querySelectorAll("#source-list > .source .name")].map((n) => n.firstChild.textContent.trim());
  const expectOrder = async (want, what) => {
    await waitFor(async () => true, what);
    const t = Date.now();
    for (;;) {
      const got = await names();
      if (got.join() === want.join() && domNames().join() === want.join()) return;
      if (Date.now() - t > 10000) throw new Error(`${what}: config ${got.join()} / screen ${domNames().join()}, want ${want.join()}`);
      await sleep(100);
    }
  };
  const gripOf = (name) => {
    const s = (window.__rustash.S.snap.sources || []).find((x) => x.name === name);
    return $(`#grip-${s.id}`);
  };
  const key = (el, k) => {
    el.focus();
    el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
  };
  const pointer = (type, el, x, y) =>
    el.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, pointerId: 7, button: 0, clientX: x, clientY: y, isPrimary: true }));

  try {
    await waitFor(() => document.querySelectorAll("#source-list > .source").length === 3, "three sources");
    const start = await names();
    await mark(`order-${ENV.pass}-1-start`);

    // Keyboard: the last source to the top with ↑ ↑, then back with End.
    const last = start[2];
    key(gripOf(last), "ArrowUp");
    await expectOrder([start[0], last, start[1]], "ArrowUp");
    key(gripOf(last), "ArrowUp");
    await expectOrder([last, start[0], start[1]], "second ArrowUp");
    if (document.activeElement !== gripOf(last)) throw new Error("focus did not stay on the moved grip");
    await mark(`order-${ENV.pass}-2-keyboard`);
    key(gripOf(last), "End");
    await expectOrder(start, "End");

    // Pointer: drag the first source below the last one.
    const first = start[0];
    const g = gripOf(first);
    const gr = g.getBoundingClientRect();
    const lastCard = [...document.querySelectorAll("#source-list > .source")].at(-1).getBoundingClientRect();
    pointer("pointerdown", g, gr.x + 5, gr.y + 5);
    for (let y = gr.y + 5; y <= lastCard.bottom - 5; y += 20) pointer("pointermove", g, gr.x + 5, y);
    await mark(`order-${ENV.pass}-3-dragging`, 600);
    pointer("pointerup", g, gr.x + 5, lastCard.bottom - 5);
    await expectOrder([start[1], start[2], first], "drag to the bottom");
    await mark(`order-${ENV.pass}-4-dragged`);

    // Editor: change the first local destination of "Documents".
    const docs = window.__rustash.S.snap.sources.find((s) => s.name === "Documents");
    const oldTarget = docs.targets.find((t) => t.kind === "local");
    $(`[data-action="edit"][data-id="${docs.id}"]`).click();
    await waitFor(() => document.querySelector("#tab-dests"), "editor");
    $("#tab-dests").click();
    await waitFor(() => document.querySelector("#chg-local-0"), "Change… button");
    const nextPick = `${ENV.backup}/Documents-${ENV.pass}-new`;
    await mark(`pick:${nextPick}`, 600);
    $("#chg-local-0").click();
    const rows = () => [...document.querySelectorAll(".list-row .mono")].map((e) => e.textContent);
    await waitFor(() => rows().includes(nextPick), "new path shown");
    if (rows().includes(oldTarget.path)) throw new Error("old path still listed");
    await mark(`order-${ENV.pass}-5-dest-changed`);
    $('[data-action="save-source"]').click();
    await waitFor(() => !document.querySelector("#tab-dests"), "back on the dashboard");
    const after = (await inv("snapshot")).sources.find((s) => s.id === docs.id).targets.filter((t) => t.kind === "local");
    if (after.length !== 1 || after[0].path !== nextPick) throw new Error("destination not changed: " + JSON.stringify(after));
    if (after[0].id === oldTarget.id) throw new Error("changed destination kept the old id");
    await inv("dev_mark", { name: `info:Documents destination now ${after[0].path}` });
    await mark("done", 200);
  } catch (e) {
    await inv("dev_mark", { name: "error:" + (e && e.message ? e.message : e) });
  }
})();
