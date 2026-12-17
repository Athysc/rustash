import { describe, expect, it, vi } from "vitest";
import { pressHold } from "../presshold";
import type { RunView } from "../state";
import { cancelButton, dryRunFoot, statusLine } from "../views/activity";

/**
 * A model of the run page: every render replaces the Cancel button with a
 * new element (innerHTML), and a browser delivers a click to the button only
 * when the same element got both the press and the release.
 */
function page(useHold: boolean) {
  const doc = new EventTarget();
  const queue: (() => void)[] = [];
  const hold = pressHold(doc, { later: (fn) => queue.push(fn), maxHoldMs: 60_000 });
  let gen = 0;
  const p = {
    button: { gen },
    renders: 0,
    clicks: 0,
    render(): void {
      if (useHold && hold.defer(p.render)) return;
      p.renders += 1;
      p.button = { gen: ++gen };
    },
    /** Press, let `ticks` progress events re-render meanwhile, release. */
    click(ticks: number): void {
      doc.dispatchEvent(new Event("pointerdown"));
      const pressed = p.button;
      for (let i = 0; i < ticks; i++) p.render();
      doc.dispatchEvent(new Event("pointerup"));
      if (p.button === pressed) p.clicks += 1; // the click event
      while (queue.length) queue.shift()!(); // after the click: owed render
    },
  };
  return p;
}

describe("Cancel button during a busy run", () => {
  it("loses the click when a progress re-render lands mid-press (the bug)", () => {
    const p = page(false);
    p.click(3);
    expect(p.clicks).toBe(0);
  });

  it("keeps the button in place while pressed, so the click lands", () => {
    const p = page(true);
    for (let i = 0; i < 20; i++) p.click(i % 5);
    expect(p.clicks).toBe(20);
  });

  it("renders once after the release, never during the press", () => {
    const p = page(true);
    p.render();
    expect(p.renders).toBe(1);
    p.click(10);
    expect(p.renders).toBe(2);
    p.click(0);
    expect(p.renders).toBe(2);
  });

  it("stops holding if the release never arrives", () => {
    vi.useFakeTimers();
    try {
      const doc = new EventTarget();
      const done: string[] = [];
      const hold = pressHold(doc, { maxHoldMs: 2000, later: (fn) => fn() });
      doc.dispatchEvent(new Event("pointerdown"));
      expect(hold.defer(() => done.push("render"))).toBe(true);
      vi.advanceTimersByTime(1999);
      expect(done).toEqual([]);
      vi.advanceTimersByTime(1);
      expect(done).toEqual(["render"]);
      expect(hold.held()).toBe(false);
      expect(hold.defer(() => done.push("x"))).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });
});

const T0 = 1_000_000;
function run(over: Partial<RunView> = {}): RunView {
  return {
    dry: false,
    selection: { kind: "runAll" },
    label: "Run all",
    started: T0,
    finished: null,
    runId: 3,
    sources: [],
    jobs: new Map(),
    confirm: null,
    answered: null,
    cancelling: false,
    report: null,
    error: null,
    warnings: [],
    lastEvent: T0,
    activeJob: null,
    stall: null,
    thenDry: null,
    ...over,
  } as RunView;
}

describe("Cancel feedback", () => {
  it("the button keeps a stable id and says Stopping… once pressed", () => {
    const a = cancelButton(run());
    expect(a).toContain('id="run-cancel"');
    expect(a).toContain("Cancel run");
    expect(a).not.toContain("disabled");
    const b = cancelButton(run({ cancelling: true }));
    expect(b).toContain('id="run-cancel"');
    expect(b).toContain("Stopping…");
    expect(b).toContain("disabled");
  });

  it("the dry-run Stop button shows Stopping… too", () => {
    expect(dryRunFoot(run({ dry: true }))).toContain('id="dry-stop"');
    expect(dryRunFoot(run({ dry: true, cancelling: true }))).toMatch(/disabled[^>]*>Stopping…/);
  });

  it("the status bar says Stopping…, then Cancelled", () => {
    expect(statusLine(run({ cancelling: true }), T0 + 1000).text).toMatch(/^Stopping…/);
    const done = statusLine(
      run({ cancelling: true, finished: T0 + 5000, report: { cancelled: true, targets: [] } as unknown as RunView["report"] }),
      T0 + 6000,
    );
    expect(done.text).toMatch(/^Cancelled after/);
    expect(done.tone).toBe("warn");
  });
});
