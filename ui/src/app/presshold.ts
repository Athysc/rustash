// Keeps the page still while a mouse button (or finger) is down.
//
// The window re-renders by replacing innerHTML: every progress tick during a
// run, and once a second for the elapsed time. A click is only delivered to
// a button when the same element receives both the press and the release;
// if a re-render swaps the button in between, the browser sends the click to
// a common ancestor (or nowhere) and the button's action never runs. That is
// how "Cancel run" stopped working while a run was busy.
//
// So renders that arrive during a press are postponed until it ends, then
// done once, after the click has been dispatched.

export interface PressHold {
  /** A press is in progress. */
  held(): boolean;
  /** During a press: remember `fn` (latest wins) and return `true`; the caller skips its work. */
  defer(fn: () => void): boolean;
}

export interface PressHoldOptions {
  /** Give up holding after this long (a release outside the window may never arrive). */
  maxHoldMs?: number;
  /** Runs the owed render after the release (default: a 0 ms timeout, i.e. after the click event). */
  later?: (fn: () => void) => void;
  setTimer?: (fn: () => void, ms: number) => unknown;
  clearTimer?: (t: unknown) => void;
}

export function pressHold(target: EventTarget, o: PressHoldOptions = {}): PressHold {
  const maxHold = o.maxHoldMs ?? 2000;
  const later = o.later ?? ((fn) => void setTimeout(fn, 0));
  const setTimer = o.setTimer ?? ((fn, ms) => setTimeout(fn, ms));
  const clearTimer = o.clearTimer ?? ((t) => clearTimeout(t as ReturnType<typeof setTimeout>));
  let pressed = false;
  let owed: (() => void) | null = null;
  let timer: unknown = null;

  const release = (): void => {
    if (!pressed) return;
    pressed = false;
    if (timer !== null) clearTimer(timer);
    timer = null;
    const fn = owed;
    owed = null;
    if (fn) later(fn);
  };
  target.addEventListener("pointerdown", () => {
    pressed = true;
    if (timer !== null) clearTimer(timer);
    timer = setTimer(release, maxHold);
  });
  // Capture: runs before handlers that might stop the event.
  target.addEventListener("pointerup", release, true);
  target.addEventListener("pointercancel", release, true);
  return {
    held: () => pressed,
    defer(fn) {
      if (!pressed) return false;
      owed = fn;
      return true;
    },
  };
}
