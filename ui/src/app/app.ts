// Controller: boot, rendering, actions (the mockup's A/C/I maps, now backed
// by IPC), run event handling and polling.
import { baseName, esc, fmt } from "../lib/format";
import { api, errText, inApp } from "../services/ipc";
import type { CloudKind, GuiEvent, Kind, ICloudResult, ICloudStep, RunSelection, SourceInput, SourceView, Theme } from "../services/types";
import { icon } from "../ui/icons";
import { pressHold } from "./presshold";
import { MODAL, closeModal, confirmModal, copyText, dismissModal, openModal, renderModal, toast } from "../ui/overlay";
import { fromDto, newSourceDraft, normExt, normRel, rebase, toDeselected, toDto } from "./exclusions";
import { clampDepth, joinRel, parentOf, setChecked, triState } from "./selection";
import { oneLiner, snippet } from "./snippets";
import {
  runToLabel,
  includedTo,
  DEST_KEYS,
  DEST,
  NATIVE,
  S,
  account,
  defaultFolderName,
  draftItems,
  folderNameError,
  getSource,
  included,
  isMulti,
  joinCloudPath,
  joinLocalPath,
  live,
  runActive,
  saveCollapsed,
  runnableTargets,
  sources,
  ui,
  type Draft,
  type JobView,
  type NativeCloud,
  type RunView,
  type View,
} from "./state";
import { applyTheme, followSystemTheme } from "./theme";
import { confirmBody, confirmFoot, dryRunBody, dryRunFoot, viewActivity } from "./views/activity";
import { viewAccounts, viewAutomation, viewSettings, licensesBody } from "./views/configure";
import { renderSidebar, viewConfigError, viewDashboard } from "./views/dashboard";
import { cloudHint, editorFoot, newLocalHint, previewPanel, treeChildren, treeDepth, treeItemId, validate, viewEditor } from "./views/editor";
import { viewHistory } from "./views/history";

const $ = <T extends HTMLElement = HTMLElement>(s: string, r: ParentNode = document) => r.querySelector(s) as T | null;
const $$ = (s: string, r: ParentNode = document) => Array.from(r.querySelectorAll<HTMLElement>(s));

/* ---------- render ---------- */
const VIEWS: Record<View, () => string> = {
  dashboard: viewDashboard,
  editor: viewEditor,
  activity: viewActivity,
  history: viewHistory,
  accounts: viewAccounts,
  automation: viewAutomation,
  settings: viewSettings,
};

function restoreFocus(id: string | null | undefined): void {
  if (!id) return;
  const el = document.getElementById(id) as HTMLInputElement | null;
  if (!el) return;
  el.focus({ preventScroll: true });
  try {
    if (el.value != null && el.setSelectionRange && /text|search|^$/.test(el.type)) el.setSelectionRange(el.value.length, el.value.length);
  } catch {
    /* number inputs */
  }
}

/** A dashboard source being dragged by its grip (manual order). Renders wait
 *  until it is dropped (the drop always renders), so a poll can't break it. */
let drag: { id: string; kind: string; card: HTMLElement; list: HTMLElement; pointer: number } | null = null;

/** While a button is pressed, re-renders wait for the release, so the click
 *  lands on the element that was pressed (see presshold.ts). */
const press = pressHold(document);

export function render(): void {
  if (!S.snap) return;
  if (drag) return;
  if (press.defer(render)) return;
  const active = document.activeElement && !MODAL ? document.activeElement.id : null;
  applySidebar();
  $("#sidebar")!.innerHTML = renderSidebar();
  delete $("#sidebar")!.dataset.html;
  const main = $("#main")!;
  const st = main.scrollTop;
  if (ui.view === "editor" && !ui.draft) ui.view = "dashboard";
  main.innerHTML = S.snap.error && S.snap.exists ? viewConfigError() : VIEWS[ui.view]();
  main.scrollTop = st;
  restoreFocus(active);
  if (MODAL?.id === "dry" || MODAL?.id === "confirm") renderModal();
}

/** Collapsed sidebar: an icon rail (class on the app grid). */
function applySidebar(): void {
  $(".app")?.classList.toggle("side-collapsed", ui.sidebarCollapsed);
}

function toggleSidebar(): void {
  ui.sidebarCollapsed = !ui.sidebarCollapsed;
  saveCollapsed(ui.sidebarCollapsed);
  applySidebar();
  $("#sidebar")!.innerHTML = renderSidebar();
  delete $("#sidebar")!.dataset.html;
}

let raf = 0;
/** Coalesce frequent re-renders (run progress) into one per frame. */
function renderSoon(): void {
  if (raf) return;
  raf = requestAnimationFrame(() => {
    raf = 0;
    if (ui.view === "activity" || MODAL?.id === "dry" || ui.view === "dashboard") render();
    else renderSidebarOnly();
  });
}

/** Only the sidebar (its run badge), on views that show no run progress.
 *  Held during a press like `render`: swapping the buttons between press
 *  and release would swallow the click (the Activity button stopped
 *  working during runs). Unchanged markup is left alone. */
function renderSidebarOnly(): void {
  if (drag || press.defer(renderSidebarOnly)) return;
  const html = renderSidebar();
  const side = $("#sidebar")!;
  if (side.dataset.html === html) return;
  side.innerHTML = html;
  side.dataset.html = html;
}

export function go(view: View): void {
  ui.view = view;
  ui.menu = null;
  if (view === "history" || view === "activity") void loadHistory();
  if (view === "accounts" || view === "editor" || view === "dashboard") void loadAccounts();
  render();
  $("#main")!.scrollTop = 0;
  $("#main")!.focus({ preventScroll: true });
}

/* ---------- data ---------- */
async function reload(): Promise<void> {
  S.snap = await api.snapshot();
  applyTheme(S.snap.settings.theme);
  render();
}

async function loadHistory(): Promise<void> {
  try {
    S.history = await api.history(200);
    S.historyLoaded = true;
    if (ui.view === "history" || ui.view === "activity") render();
  } catch (e) {
    toast(errText(e), "err");
  }
}

async function loadAccounts(): Promise<void> {
  try {
    S.accounts = await api.accountsView();
    S.reminders = await api.reminders().catch(() => []);
    if (ui.view === "accounts" || ui.view === "editor" || ui.view === "dashboard" || ui.view === "settings") render();
  } catch {
    /* the Accounts screen shows "Loading…"; try again on the next visit */
  }
}

/** Run an account/vault action, then refresh the Accounts screen. */
async function accountAction(p: Promise<unknown>, ok?: string): Promise<boolean> {
  try {
    await p;
    if (ok) toast(ok);
    return true;
  } catch (e) {
    toast(errText(e), "err");
    return false;
  } finally {
    await loadAccounts();
  }
}

/* ---------- sign-in (browser, loopback redirect) ---------- */
async function signIn(k: CloudKind): Promise<void> {
  const label = DEST[k].label;
  let started;
  try {
    started = await api.beginSignIn(k);
  } catch (e) {
    const msg = errText(e);
    if (/vault is locked/i.test(msg)) openUnlock(() => void signIn(k));
    else toast(msg, "err");
    return;
  }
  openModal({
    id: "signin",
    title: k === "gdrive" ? "Sign in with Google" : "Sign in with Microsoft",
    state: { k, url: started.url, step: 0, err: "" },
    body: () => {
      const st = MODAL!.state;
      if (st.step === 0)
        return `<div class="empty" style="padding:20px"><div class="ill" style="width:60px;height:60px">${icon("ext", 26)}</div>
          <h2>Finish in your browser</h2><p>${started.browserOpened ? "We opened" : "Open"} the ${k === "gdrive" ? "Google" : "Microsoft"} sign-in page and approve Rustash there, then come back. ${k === "onedrive" ? "Rustash only gets access to its own app folder." : "Rustash only gets access to the files it creates."}</p>
          <div class="progress indet" style="max-width:240px;margin:18px auto 0"><div></div></div>
          <p class="small">Browser didn't open? <button class="link-btn" data-action="copy-signin-link">Copy sign-in link</button></p></div>`;
      if (st.step === 1)
        return `<div class="empty" style="padding:20px"><div class="ill" style="width:60px;height:60px;background:var(--ok-soft);color:var(--ok)">${icon("check", 28)}</div>
          <h2>${label} connected</h2><p>Signed in as <b>${esc(st.acct ?? "")}</b>. You can close the browser tab.</p></div>`;
      return `<div class="banner err">${icon("alert", 16)}<div class="grow"><b>Sign-in did not complete</b>${esc(st.err)}</div></div>`;
    },
    foot: () => {
      const st = MODAL!.state;
      if (st.step === 0) return `<button class="btn" data-action="cancel-signin">Cancel</button>`;
      if (st.step === 1) return `<button class="btn primary" data-action="close-modal">Done</button>`;
      return `<button class="btn" data-action="close-modal">Close</button><button class="btn primary" data-action="sign-in" data-k="${k}">Try again</button>`;
    },
    onDismiss: () => void api.cancelSignIn(),
  });
  try {
    await api.finishSignIn(k);
    await loadAccounts();
    if (MODAL?.id === "signin") {
      MODAL.state.step = 1;
      MODAL.state.acct = account(k)?.account ?? "";
      renderModal();
    }
    toast(`${label} connected`);
  } catch (e) {
    if (MODAL?.id === "signin") {
      MODAL.state.step = 2;
      MODAL.state.err = errText(e);
      renderModal();
    }
    await loadAccounts();
  }
}

/* ---------- iCloud sign-in: Apple ID + password, then a two-factor code ---------- */
type ICloudPhase = "creds" | "wait" | "code" | "phone" | "question" | "done" | "fail";

function icloudFresh(reverify: boolean): Record<string, unknown> {
  return {
    phase: (reverify ? "wait" : "creds") as ICloudPhase,
    reverify,
    appleId: account("icloud")?.account ?? "",
    pw: "",
    digits: ["", "", "", "", "", ""],
    answer: "",
    sms: false,
    prompt: "",
    options: [] as { value: string; label: string }[],
    choice: "",
    err: "",
    busy: false,
    failTitle: "",
    failMsg: "",
    acct: "",
    days: null as number | null,
  };
}

function openICloud(reverify: boolean): void {
  openModal({
    id: "icloud",
    title: reverify ? "Re-verify iCloud" : "Sign in to iCloud",
    icon: `<span style="color:var(--c-icloud)">${icon("cloud", 18)}</span>`,
    state: icloudFresh(reverify),
    body: icloudBody,
    foot: icloudFoot,
    onDismiss: () => void api.icloudCancel(),
  });
  if (reverify) void icloudCall(api.icloudReverify());
}

function icloudBody(): string {
  const st = MODAL!.state;
  const phase = st.phase as ICloudPhase;
  const n = phase === "creds" ? 0 : phase === "done" ? 2 : 1;
  const steps = `<div class="steps">${[0, 1, 2].map((i) => `<span class="${i <= n ? "on" : ""}"></span>`).join("")}</div>`;
  const err = st.err ? `<div class="banner err" role="alert">${icon("alert", 16)}<div class="grow">${esc(st.err as string)}</div></div>` : "";
  const busy = (what: string) => `<div class="progress indet" style="max-width:240px;margin:14px auto 0"><div></div></div><p class="small muted" style="text-align:center">${what}</p>`;
  if (phase === "creds")
    return `${steps}<div class="stack">
      <div class="field"><label for="ic-user">Apple ID</label><input class="input" id="ic-user" data-input="modal" data-k="appleId" value="${esc(st.appleId as string)}" autocomplete="username" spellcheck="false" ${st.busy ? "disabled" : "autofocus"}></div>
      <div class="field"><label for="ic-pw">Password</label><input class="input" id="ic-pw" type="password" autocomplete="current-password" data-input="modal" data-k="pw" data-enter="icloud-continue" ${st.busy ? "disabled" : ""}>
        <div class="hint">Sent only to the helper running on this computer, which keeps it encrypted with a key from Rustash's vault. Apple then sends a code to your devices.</div></div>
      <div class="banner info">${icon("info", 16)}<div class="grow">iCloud <b style="display:inline">Advanced Data Protection</b> must be off, and “Access iCloud Data on the Web” on (Apple ID settings on your iPhone or Mac).</div></div>
      ${err}
      ${st.busy ? busy("Signing in to Apple…") : ""}
    </div>`;
  if (phase === "wait") return `${steps}<div class="empty" style="padding:16px"><h2>Contacting Apple</h2>${busy("Apple sends a new code to your trusted devices…")}</div>`;
  if (phase === "code") {
    const sms = st.sms as boolean;
    return `${steps}<div style="text-align:center">
      <div class="ill" style="width:54px;height:54px;border-radius:14px;margin:0 auto 12px;display:grid;place-items:center;background:var(--accent-soft);color:var(--accent-text)">${icon("shield", 26)}</div>
      <h2>Enter verification code</h2><p class="muted">${st.reverify && !sms ? "Apple asks for a new code about every 30 days. " : ""}${sms ? "Enter the 6-digit code from the text message." : "Enter the 6-digit code shown on your iPhone, iPad or Mac."}</p>
      <div class="code-inputs" style="margin:18px 0">${(st.digits as string[])
        .map((v, i) => `<input id="code-${i}" inputmode="numeric" autocomplete="one-time-code" maxlength="6" value="${esc(v)}" data-input="code" data-i="${i}" data-enter="icloud-verify" aria-label="Digit ${i + 1}" ${st.busy ? "disabled" : i === 0 ? "autofocus" : ""}>`)
        .join("")}</div>
      ${err}
      ${st.busy ? busy("Checking the code…") : sms ? "" : `<p class="small muted">No code? <button class="link-btn" data-action="icloud-sms">Text me instead</button></p>`}
    </div>`;
  }
  if (phase === "phone")
    return `${steps}<div class="stack"><p style="margin-top:0">${esc((st.prompt as string) || "Which phone number should Apple text?")}</p>
      ${(st.options as { value: string; label: string }[])
        .map(
          (o) =>
            `<label class="row" style="gap:8px;cursor:pointer"><input type="radio" name="ic-phone" data-change="icloud-phone" value="${esc(o.value)}" ${st.choice === o.value ? "checked" : ""}> ${esc(o.label)}</label>`,
        )
        .join("")}
      ${err}${st.busy ? busy("Asking Apple to send a text…") : ""}</div>`;
  if (phase === "question")
    return `${steps}<div class="stack"><p style="margin-top:0">${esc(st.prompt as string)}</p>
      <div class="field"><input class="input" id="ic-answer" data-input="modal" data-k="answer" data-enter="icloud-question" autofocus></div>${err}</div>`;
  if (phase === "done")
    return `${steps}<div class="empty" style="padding:20px"><div class="ill" style="width:60px;height:60px;background:var(--ok-soft);color:var(--ok)">${icon("check", 28)}</div>
      <h2>${st.reverify ? "iCloud verified" : "iCloud Drive connected"}</h2><p>Signed in as <b>${esc(st.acct as string)}</b>. ${
        st.days != null ? `Apple will ask for a new code in about ${st.days} days; Rustash reminds you before then.` : "Apple will ask you to re-verify every so often; Rustash will let you know."
      }</p></div>`;
  return `<div class="banner err" role="alert">${icon("alert", 16)}<div class="grow"><b>${esc(st.failTitle as string)}</b>${esc(st.failMsg as string)}</div></div>`;
}

function icloudFoot(): string {
  const st = MODAL!.state;
  const phase = st.phase as ICloudPhase;
  const cancel = `<button class="btn" data-action="dismiss-modal">Cancel</button>`;
  const dis = st.busy ? "disabled" : "";
  switch (phase) {
    case "creds":
      return `${cancel}<button class="btn primary" data-action="icloud-continue" ${dis}>Continue</button>`;
    case "wait":
      return cancel;
    case "code":
      return `${cancel}<button class="btn primary" data-action="icloud-verify" ${dis}>Verify</button>`;
    case "phone":
      return `${cancel}<button class="btn primary" data-action="icloud-phone-send" ${dis || (st.choice ? "" : "disabled")}>Send code</button>`;
    case "question":
      return `${cancel}<button class="btn primary" data-action="icloud-question">Continue</button>`;
    case "done":
      return `<button class="btn primary" data-action="close-modal">Done</button>`;
    default:
      return `<button class="btn" data-action="close-modal">Close</button><button class="btn primary" data-action="icloud-retry">Try again</button>`;
  }
}

function icloudShow(step: ICloudStep): void {
  const st = MODAL!.state;
  st.err = "";
  switch (step.step) {
    case "code":
      st.phase = "code";
      st.sms = step.sms;
      st.digits = ["", "", "", "", "", ""];
      if (step.error) st.err = step.error;
      break;
    case "choosePhone":
      st.phase = "phone";
      st.prompt = step.prompt;
      st.options = step.options;
      st.choice = step.options[0]?.value ?? "";
      break;
    case "question":
      st.phase = "question";
      st.prompt = step.prompt;
      st.answer = "";
      break;
    case "connected":
      st.phase = "done";
      st.acct = step.account;
      st.days = step.trust?.daysLeft ?? null;
      st.pw = "";
      toast(st.reverify ? "iCloud verified" : "iCloud Drive connected");
      break;
  }
}

/** Run one step against the sidecar and move the dialog on. */
async function icloudCall(p: Promise<ICloudResult>): Promise<void> {
  const st = MODAL?.state;
  if (!st) return;
  st.busy = true;
  st.err = "";
  renderModal();
  let res: ICloudResult;
  try {
    res = await p;
  } catch (e) {
    const msg = errText(e);
    if (MODAL?.id !== "icloud") return;
    if (/vault is locked/i.test(msg)) {
      const rv = st.reverify as boolean;
      closeModal();
      openUnlock(() => openICloud(rv));
      return;
    }
    Object.assign(st, { busy: false, phase: "fail", failTitle: "iCloud sign-in failed", failMsg: msg });
    renderModal();
    return;
  }
  if (MODAL?.id !== "icloud") return;
  st.busy = false;
  if ("Ok" in res) icloudShow(res.Ok);
  else {
    const f = res.Err;
    if (f.retry) {
      st.err = f.message;
      st.digits = ["", "", "", "", "", ""];
    } else if (f.problem === "wrong_password" && !st.reverify) {
      st.phase = "creds";
      st.pw = "";
      st.err = f.message;
    } else Object.assign(st, { phase: "fail", failTitle: f.title, failMsg: f.message });
  }
  renderModal(true);
  void loadAccounts();
}

/* ---------- vault dialogs ---------- */
function passField(id: string, label: string, k: string, enter?: string): string {
  return `<div class="field"><label for="${id}">${label}</label><input class="input" id="${id}" type="password" autocomplete="off" data-input="modal" data-k="${k}" ${enter ? `data-enter="${enter}"` : ""}></div>`;
}

function openUnlock(after?: () => void): void {
  openModal({
    id: "unlock",
    title: "Unlock vault",
    icon: `<span style="color:var(--warn)">${icon("lock", 18)}</span>`,
    state: { pw: "", err: "", busy: false, after },
    body: () => `<p style="margin-top:0" class="muted">The system keyring did not unlock the vault. Enter your recovery passphrase to use your cloud sign-ins while Rustash is open.</p>
      ${passField("unlock-pw", "Recovery passphrase", "pw", "unlock-ok")}
      ${MODAL!.state.err ? `<div class="banner err" style="margin-top:10px">${icon("alert", 16)}<div class="grow">${esc(MODAL!.state.err)}</div></div>` : ""}`,
    foot: () => `<button class="btn" data-action="dismiss-modal">Cancel</button><button class="btn primary" data-action="unlock-ok" ${MODAL!.state.busy ? "disabled" : ""}>${MODAL!.state.busy ? "Unlocking…" : "Unlock"}</button>`,
  });
  restoreFocus("unlock-pw");
}

/** A new passphrase, typed twice (recovery passphrase, backup). */
function openNewPassphrase(opts: { title: string; text: string; ok: string; run: (p: string) => Promise<unknown>; done: string }): void {
  openModal({
    id: "newpass",
    title: opts.title,
    state: { a: "", b: "", err: "", busy: false, opts },
    body: () => `<p style="margin-top:0" class="muted">${opts.text}</p>
      <div class="stack-sm">${passField("np-a", "Passphrase (at least 8 characters)", "a")}${passField("np-b", "Repeat it", "b", "newpass-ok")}</div>
      ${MODAL!.state.err ? `<div class="banner err" style="margin-top:10px">${icon("alert", 16)}<div class="grow">${esc(MODAL!.state.err)}</div></div>` : ""}`,
    foot: () => `<button class="btn" data-action="dismiss-modal">Cancel</button><button class="btn primary" data-action="newpass-ok" ${MODAL!.state.busy ? "disabled" : ""}>${MODAL!.state.busy ? "Working…" : opts.ok}</button>`,
  });
  restoreFocus("np-a");
}

/** Run a config change, then reload the snapshot. */
async function mutate(p: Promise<unknown>, ok?: string): Promise<boolean> {
  try {
    await p;
    await reload();
    if (ok) toast(ok);
    return true;
  } catch (e) {
    toast(errText(e), "err");
    await reload().catch(() => {});
    return false;
  }
}

let pollBusy = false;
async function poll(): Promise<void> {
  if (pollBusy || !S.snap) return;
  pollBusy = true;
  try {
    const p = await api.poll();
    const before = JSON.stringify([S.poll?.locks, S.poll?.externalRuns.map((r) => r.id)]);
    const ended = (S.poll?.externalRuns ?? []).some((r) => !p.externalRuns.some((x) => x.id === r.id));
    S.poll = p;
    if (p.configStamp !== S.snap.configStamp) {
      await reload();
      if (ui.view !== "editor") toast("Settings changed outside the app; reloaded", "info");
    } else if (before !== JSON.stringify([p.locks, p.externalRuns.map((r) => r.id)])) {
      if (ended) {
        await reload();
        void loadHistory();
      }
      if (ui.view !== "editor") render();
      else renderSidebarOnly();
    }
  } catch {
    /* transient (DB busy); try again next tick */
  } finally {
    pollBusy = false;
  }
}

/* ---------- editor ---------- */
function draftFrom(s: SourceView | null, path = ""): Draft {
  const locals = s ? s.targets.filter((t) => t.kind === "local") : [];
  return {
    id: s?.id ?? "",
    name: s?.name ?? (path ? baseName(path) : ""),
    path: s?.paths[0] ?? s?.path ?? path,
    more: s ? s.paths.slice(1) : [],
    kind: s?.kind ?? "folder",
    include: s?.includeInRunAll ?? true,
    locals: locals.map((t) => ({ ...t })),
    localOn: s ? locals.length > 0 : true,
    clouds: {
      icloud: cloudDraft(s, "icloud"),
      gdrive: cloudDraft(s, "gdrive"),
      onedrive: cloudDraft(s, "onedrive"),
    },
    ex: s ? fromDto(s.exclude, s.deselected) : newSourceDraft(),
    pathInfo: null,
    moreInfo: {},
    localInfo: {},
    newLocal: null,
    saving: false,
  };
}

function cloudDraft(s: SourceView | null, k: NativeCloud): Draft["clouds"][NativeCloud] {
  const t = s?.targets.find((x) => x.kind === k);
  return { on: !!t, id: t?.id ?? "", path: t?.path ?? "" };
}

/** Default folder for a new cloud destination: named after the source folder. */
export function defaultCloudPath(k: NativeCloud, d: Pick<Draft, "name" | "path">): string {
  const n = defaultFolderName(d);
  return k === "onedrive" ? n : `Rustash/${n}`;
}

function draftInput(d: Draft): SourceInput {
  const items = draftItems(d);
  const multi = items.length > 1;
  return {
    id: d.id,
    name: d.name.trim(),
    path: items[0] ?? "",
    paths: multi ? items : [],
    kind: multi ? "folder" : d.kind,
    includeInRunAll: d.include,
    exclude: toDto(d.ex),
    deselected: toDeselected(d.ex),
    targets: [
      ...(d.localOn ? d.locals : []),
      ...NATIVE.filter((k) => d.clouds[k].on).map((k) => ({ id: d.clouds[k].id, kind: k, path: d.clouds[k].path.trim() })),
    ],
  };
}

function startEdit(s: SourceView | null, opts: { path?: string; copyOf?: SourceView } = {}): void {
  const src = opts.copyOf ?? s;
  ui.draft = draftFrom(src ?? null, opts.path);
  if (opts.copyOf) {
    ui.draft.id = "";
    ui.draft.name = `${opts.copyOf.name} (copy)`;
    ui.draft.locals = [];
    for (const k of NATIVE) ui.draft.clouds[k] = { on: false, id: "", path: "" };
  }
  ui.draftNew = !s;
  ui.etab = "general";
  resetTree();
  ui.preview = { loading: false, report: null, error: null, seq: 0 };
  go("editor");
  void refreshPathInfo();
  for (const t of ui.draft.locals) void refreshLocalInfo(t.path);
  if (!s) restoreFocus(ui.draft.path ? "f-name" : "f-name");
}

function refreshEditorChrome(): void {
  const f = $("#editor-foot");
  if (f && ui.draft) f.innerHTML = editorFoot(validate(ui.draft));
}

/** Forget the loaded "What to back up" tree (new path, new depth). */
function resetTree(): void {
  ui.tree = { open: new Set(), children: new Map(), focus: "" };
}

/** The "What to back up" tree can be shown: an existing folder, or several items. */
export function treeReady(d: Draft): boolean {
  return isMulti(d) || (d.kind === "folder" && !!d.pathInfo?.exists && d.pathInfo.isDir);
}

let pathTimer = 0;
async function refreshPathInfo(): Promise<void> {
  const d = ui.draft;
  if (!d) return;
  const p = d.path.trim();
  d.pathInfo = p ? await api.pathInfo(p).catch(() => null) : null;
  const more = await Promise.all(d.more.map((m) => api.pathInfo(m.trim()).catch(() => null)));
  if (ui.draft !== d) return;
  d.moreInfo = {};
  d.more.forEach((m, i) => {
    const info = more[i];
    if (info) d.moreInfo[m.trim()] = info;
  });
  if (isMulti(d)) d.kind = "folder";
  // A path that exists decides the kind (typed paths, edited sources).
  else if (d.pathInfo?.exists && d.pathInfo.absolute) {
    const kind = d.pathInfo.isDir ? "folder" : "file";
    if (kind !== d.kind) {
      d.kind = kind;
      resetTree();
    }
  }
  if (treeReady(d)) void loadTree("");
  if (ui.view === "editor" && ui.etab === "general") {
    const active = document.activeElement?.id;
    render();
    restoreFocus(active);
  } else refreshEditorChrome();
}

async function refreshLocalInfo(path: string): Promise<void> {
  const d = ui.draft;
  if (!d) return;
  const i = await api.pathInfo(path).catch(() => null);
  if (i && ui.draft === d) {
    d.localInfo[path] = i;
    if (ui.view === "editor") render();
  }
}

let previewTimer = 0;
/** Debounced live preview from the engine (plan §6.3: ~300 ms). */
function schedulePreview(delay = 300): void {
  clearTimeout(previewTimer);
  previewTimer = window.setTimeout(runPreview, delay);
}

async function runPreview(): Promise<void> {
  const d = ui.draft;
  if (!d || ui.view !== "editor" || ui.etab !== "excl") return;
  if (!draftItems(d).length) {
    ui.preview = { loading: false, report: null, error: null, seq: ui.preview.seq };
    updatePreview();
    return;
  }
  const seq = ++ui.preview.seq;
  ui.preview.loading = true;
  updatePreview();
  try {
    const r = await api.previewDraft(draftInput(d));
    if (seq !== ui.preview.seq) return;
    ui.preview = { loading: false, report: r, error: null, seq };
  } catch (e) {
    if (seq !== ui.preview.seq) return;
    const msg = errText(e);
    if (msg === "cancelled") return;
    ui.preview = { ...ui.preview, loading: false, error: msg };
  }
  // Rule hit counts live in the rules list, so re-render the tab.
  const active = document.activeElement?.id;
  render();
  restoreFocus(active);
}

function updatePreview(): void {
  const el = $("#preview-panel");
  if (el) el.innerHTML = previewPanel();
}

async function loadTree(rel: string): Promise<void> {
  const d = ui.draft;
  if (!d || !draftItems(d).length || ui.tree.children.has(rel)) return;
  ui.tree.children.set(rel, "loading");
  try {
    const kids = await api.listEntries(draftItems(d), rel, treeDepth());
    if (ui.draft === d) ui.tree.children.set(rel, kids);
  } catch (e) {
    if (ui.draft === d) ui.tree.children.set(rel, errText(e));
  }
  if (ui.draft === d && ui.view === "editor" && ui.etab === "general") {
    const active = document.activeElement?.id;
    render();
    restoreFocus(active);
  }
}

/** After an exclusion change: re-render and refresh the preview. */
function exclChanged(focus?: string): void {
  render();
  if (focus) restoreFocus(focus);
  schedulePreview();
}

function addRule(): void {
  const inp = $<HTMLInputElement>("#rule-input");
  const raw = inp?.value.trim();
  if (!raw || !ui.draft) return;
  const v = ui.ruleKind === "path" ? normRel(raw) : raw;
  const ex = ui.draft.ex;
  if (v && !ex.rules.some((r) => r.v === v && r.kind === ui.ruleKind)) ex.rules.push({ kind: ui.ruleKind, v });
  exclChanged("rule-input");
}

/** A new source path: the old tree selection does not apply to it. */
function clearSelection(d: Draft): void {
  d.ex.unchecked = [];
  d.ex.uncheckedFiles = [];
  d.ex.kept = [];
}

const sameItem = (a: string, b: string): boolean => {
  const n = (p: string) => p.trim().replace(/[\\/]+$/, "");
  return S.info?.platform === "windows" ? n(a).toLowerCase() === n(b).toLowerCase() : n(a) === n(b);
};

/** Add a folder or file to the source. The first one is the source's path;
 *  going from one folder to several items moves the tree's unchecks and the
 *  path rules under that folder's name, as the destination layout does. */
function addItem(d: Draft, p: string, kind: "folder" | "file"): void {
  const items = draftItems(d);
  if (!items.length) {
    clearSelection(d);
    d.path = p;
    d.kind = kind;
  } else if (items.some((x) => sameItem(x, p))) {
    toast("That is already part of this source", "warn");
    return;
  } else {
    if (items.length === 1) {
      if (d.kind === "file") clearSelection(d);
      else {
        const top = baseName(items[0]!);
        rebase(d.ex, (rel) => joinRel(top, rel));
      }
    }
    d.path = items[0]!;
    d.more = [...items.slice(1), p];
    d.kind = "folder";
  }
  if (!d.name.trim()) d.name = baseName(p);
  resetTree();
  ui.preview.report = null;
  render();
  void refreshPathInfo();
}

/** Remove the item at `i` (0 = the first). Its unchecks and path rules go
 *  with it; back to one folder, the rest lose that folder's name again. */
function removeItem(d: Draft, i: number): void {
  const items = draftItems(d);
  const gone = items[i];
  if (gone === undefined) return;
  const name = baseName(gone);
  const rest = items.filter((_, j) => j !== i);
  const under = (rel: string, top: string) => rel === top || rel.startsWith(top + "/");
  rebase(d.ex, (rel) => (under(rel, name) ? null : rel));
  if (rest.length === 1) {
    const top = baseName(rest[0]!);
    rebase(d.ex, (rel) => (under(rel, top) && rel !== top ? rel.slice(top.length + 1) : null));
  }
  d.path = rest[0] ?? "";
  d.more = rest.slice(1);
  resetTree();
  ui.preview.report = null;
  render();
  void refreshPathInfo();
}

/** After a tree check change: re-render, keep focus, refresh the preview. */
function selectionChanged(focus?: string): void {
  render();
  restoreFocus(focus);
  schedulePreview();
}

function treeEntry(path: string) {
  return treeChildren(parentOf(path))?.find((k) => joinRel(parentOf(path), k.name) === path);
}

function toggleCheck(path: string): void {
  const d = ui.draft;
  const n = treeEntry(path);
  if (!d || !n) return;
  if (document.getElementById(treeItemId(path))?.getAttribute("aria-disabled") === "true") return;
  ui.tree.focus = path;
  // Checked or partly checked → unchecked; unchecked → checked (all of it).
  if (!setChecked(d.ex, treeChildren, path, n.isDir, triState(d.ex, path) === "unchecked")) return;
  selectionChanged(treeItemId(path));
}

function toggleOpen(path: string, open?: boolean): void {
  const n = treeEntry(path);
  if (!n?.expandable) return;
  const now = ui.tree.open.has(path);
  const want = open ?? !now;
  if (want === now) return;
  if (want) {
    ui.tree.open.add(path);
    void loadTree(path);
  } else ui.tree.open.delete(path);
  ui.tree.focus = path;
  render();
  restoreFocus(treeItemId(path));
}

/** WAI-ARIA tree keys: ↑ ↓ Home End move, → opens / enters, ← closes / goes
 *  up, Space toggles the checkbox, Enter opens a folder or toggles a file. */
function treeKey(t: HTMLElement, e: KeyboardEvent): boolean {
  const path = t.dataset.tpath;
  if (path === undefined) return false;
  const items = Array.from(document.querySelectorAll<HTMLElement>('[role="tree"] [role="treeitem"]'));
  const i = items.indexOf(t);
  const move = (el: HTMLElement | undefined) => {
    if (!el) return;
    for (const x of items) x.tabIndex = -1;
    el.tabIndex = 0;
    ui.tree.focus = el.dataset.tpath!;
    el.focus();
  };
  const expandable = t.hasAttribute("aria-expanded");
  const open = t.getAttribute("aria-expanded") === "true";
  switch (e.key) {
    case "ArrowDown":
      move(items[i + 1]);
      return true;
    case "ArrowUp":
      move(items[i - 1]);
      return true;
    case "Home":
      move(items[0]);
      return true;
    case "End":
      move(items[items.length - 1]);
      return true;
    case "ArrowRight":
      if (expandable && !open) toggleOpen(path, true);
      else if (open) move(t.querySelector<HTMLElement>('[role="group"] > [role="treeitem"]') ?? undefined);
      return true;
    case "ArrowLeft":
      if (open) toggleOpen(path, false);
      else move(t.parentElement?.closest<HTMLElement>('[role="treeitem"]') ?? undefined);
      return true;
    case " ":
      toggleCheck(path);
      return true;
    case "Enter":
      if (expandable) toggleOpen(path);
      else toggleCheck(path);
      return true;
  }
  return false;
}

function addLocal(path: string): void {
  const d = ui.draft;
  const p = path.trim();
  if (!d || !p) return;
  if (!d.locals.some((t) => t.path === p)) d.locals.push({ id: "", kind: "local", path: p });
  d.localOn = true;
  void refreshLocalInfo(p);
  render();
}

/** Point an existing local destination at another folder. A different folder
 *  is a new destination (new id), so the first-run checks apply to it again. */
function changeLocal(i: number, path: string): void {
  const d = ui.draft;
  const p = path.trim();
  const cur = d?.locals[i];
  if (!d || !cur || !p || p === cur.path) return;
  if (d.locals.some((t, j) => j !== i && t.path === p)) {
    toast("That folder is already a destination of this source", "warn");
    return;
  }
  d.locals[i] = { id: "", kind: "local", path: p };
  void refreshLocalInfo(p);
  render();
  restoreFocus(`chg-local-${i}`);
}

/** "New folder in…" → Add: the picked parent plus the typed name becomes a
 *  local destination; the first run creates the folder. */
function addNewLocal(): void {
  const d = ui.draft;
  const n = d?.newLocal;
  if (!d || !n || folderNameError(n.name)) return;
  d.newLocal = null;
  addLocal(joinLocalPath(n.parent, n.name));
  restoreFocus("new-local-pick");
}

async function saveSource(): Promise<void> {
  const d = ui.draft;
  if (!d || validate(d).errors.length) return;
  d.saving = true;
  refreshEditorChrome();
  try {
    await api.saveSource(draftInput(d));
    const isNew = ui.draftNew;
    ui.draft = null;
    ui.view = "dashboard";
    await reload();
    go("dashboard");
    toast(isNew ? `Created “${d.name.trim()}”. Try a dry run first to check it` : `Saved “${d.name.trim()}”`);
  } catch (e) {
    d.saving = false;
    refreshEditorChrome();
    toast(errText(e), "err");
  }
}

/* ---------- runs ---------- */
function newRun(selection: RunSelection, dry: boolean, label: string, targets: string[] = []): RunView {
  return {
    dry,
    selection,
    targets,
    label,
    started: Date.now(),
    finished: null,
    runId: null,
    sources: [],
    jobs: new Map(),
    confirm: null,
    answered: null,
    cancelling: false,
    report: null,
    error: null,
    warnings: [],
    lastEvent: Date.now(),
    activeJob: null,
    stall: null,
    thenDry: null,
  };
}

function selectionLabel(sel: RunSelection, targets: string[] = []): string {
  const to = targets.length === 1 && (DEST_KEYS as string[]).includes(targets[0]!) ? (targets[0] as Kind) : "";
  if (sel.kind === "runAll") return to ? `Run all to ${runToLabel(to)} (${includedTo(to).length})` : `Run all (${included().length})`;
  if (sel.kind === "allSources") return "All sources";
  const names = sel.ids.map((id) => getSource(id)?.name ?? id);
  return names.length === 1 ? names[0]! : `${names.length} sources`;
}

function job(r: RunView, n: number): JobView {
  let j = r.jobs.get(n);
  if (!j) {
    j = {
      job: n,
      source: "",
      target: "",
      kind: "local",
      location: "",
      stats: null,
      tripped: null,
      skipped: null,
      filesTotal: 0,
      bytesTotal: 0,
      filesDone: 0,
      bytesDone: 0,
      current: null,
      phase: null,
      phaseCount: null,
      foldersDone: 0,
      trashing: false,
      samples: null,
      speed: 0,
      lastSample: null,
      done: null,
    };
    r.jobs.set(n, j);
  }
  return j;
}

function srcRun(r: RunView, name: string, path = "") {
  let s = r.sources.find((x) => x.name === name);
  if (!s) {
    s = { name, path, scanning: false, scanFiles: 0, scanned: null, guard: null, locked: null };
    r.sources.push(s);
  }
  if (path) s.path = path;
  return s;
}

function onRunEvent(r: RunView, ev: GuiEvent): void {
  if (ev.type === "stalled") {
    // Not activity: the silence goes on; keep counting from the last real event.
    r.stall = { job: ev.job, detail: ev.detail };
    renderSoon();
    return;
  }
  r.lastEvent = Date.now();
  r.stall = null;
  switch (ev.type) {
    case "progress": {
      const j = job(r, ev.job);
      r.activeJob = ev.job;
      j.foldersDone = ev.foldersDone;
      const now = performance.now();
      if (j.lastSample && now - j.lastSample.t > 250) {
        const inst = ((ev.bytesDone - j.lastSample.b) * 1000) / (now - j.lastSample.t);
        j.speed = j.speed ? j.speed * 0.7 + inst * 0.3 : inst;
        j.lastSample = { t: now, b: ev.bytesDone };
      } else if (!j.lastSample) j.lastSample = { t: now, b: ev.bytesDone };
      j.filesDone = ev.filesDone;
      j.bytesDone = ev.bytesDone;
      if (ev.current) j.current = ev.current;
      break;
    }
    case "planSample":
      job(r, ev.job).samples = { copy: ev.copy, update: ev.update, trash: ev.trash };
      break;
    case "finished":
      r.report = ev.report;
      r.finished = Date.now();
      r.runId = ev.report.run_id;
      runEnded(r);
      return;
    case "failed":
      r.error = ev.message;
      r.finished = Date.now();
      runEnded(r);
      return;
    case "engine": {
      const e = ev.event;
      switch (e.event) {
        case "run_started":
          r.runId = e.run_id;
          break;
        case "scan_started":
          srcRun(r, e.source, e.path).scanning = true;
          break;
        case "scan_progress":
          srcRun(r, e.source).scanFiles = e.files;
          break;
        case "source_scanned": {
          const s = srcRun(r, e.source, e.path);
          s.scanning = false;
          s.scanned = { files: e.files, bytes: e.bytes, excluded: e.excluded };
          break;
        }
        case "source_locked":
          srcRun(r, e.source).locked = e.holder;
          break;
        case "source_guarded":
          srcRun(r, e.source).guard = e.reason;
          break;
        case "job_planned": {
          srcRun(r, e.source);
          const j = job(r, e.job);
          Object.assign(j, { source: e.source, target: e.target, kind: e.kind, location: e.location, stats: e.stats, tripped: e.tripped ?? null });
          j.filesTotal = e.stats.copy + e.stats.update;
          j.bytesTotal = e.stats.bytes;
          break;
        }
        case "job_skipped": {
          srcRun(r, e.source);
          const j = job(r, e.job);
          Object.assign(j, { source: e.source, target: e.target, kind: e.kind, location: e.location, skipped: { status: e.status, reason: e.reason } });
          break;
        }
        case "confirmation_required":
          r.confirm = e.jobs;
          if (!r.dry) openConfirm(r);
          break;
        case "confirmation_answered":
          r.answered = e.confirmed;
          break;
        case "job_phase": {
          srcRun(r, e.source);
          const j = job(r, e.job);
          Object.assign(j, { source: e.source, kind: e.kind, location: e.location, phase: e.phase, phaseCount: e.count ?? null, started: true });
          r.activeJob = e.job;
          break;
        }
        case "job_started": {
          const j = job(r, e.job);
          j.filesTotal = e.files;
          j.bytesTotal = e.bytes;
          j.started = true;
          j.phase = null;
          j.current = null;
          r.activeJob = e.job;
          break;
        }
        case "trash_started": {
          const j = job(r, e.job);
          j.trashing = true;
          j.started = true;
          r.activeJob = e.job;
          j.current = `Moving ${fmt(e.items)} item${e.items === 1 ? "" : "s"} (${fmt(e.files)} files) to the trash folder…`;
          break;
        }
        case "warning":
          if (r.warnings.length < 200) r.warnings.push({ source: e.source, path: e.path, message: e.message });
          break;
        case "target_done": {
          const j = job(r, e.job);
          const { event: _ignored, ...rep } = e;
          void _ignored;
          j.done = rep;
          if (j.skipped) j.done = null;
          break;
        }
        default:
          break;
      }
    }
  }
  renderSoon();
}

function runEnded(r: RunView): void {
  if (MODAL?.id === "confirm") closeModal();
  void reload().then(() => loadHistory());
  void loadAccounts();
  if (r.dry) {
    if (MODAL?.id === "dry") renderModal();
    else if (r.error) toast(r.error, "err");
    return;
  }
  const rep = r.report;
  if (r.error) toast(r.error, "err");
  else if (rep && rep.targets.some((t) => t.status === "sign_in_needed")) toast("Some destinations need you to sign in (Accounts)", "err");
  else if (rep?.cancelled) toast("Run cancelled. Partial progress kept", "warn");
  else if (rep && rep.targets.some((t) => ["failed", "unavailable", "partial"].includes(t.status))) toast("Run finished with problems", "err");
  else if (rep && rep.targets.some((t) => t.status === "locked")) toast("Some sources were skipped: running from the terminal", "warn");
  else if (rep?.deletes_confirmed === false) toast("Run finished. Over-limit deletions were skipped", "warn");
  else if (rep && rep.exit_code !== 0) toast("Run finished with warnings", "warn");
  else toast(rep?.targets.length ? "All sources mirrored successfully" : "Run finished");
  render();
  if (r.thenDry) {
    const sel = r.thenDry;
    r.thenDry = null;
    void startDry(sel, r.targets);
  }
}

async function startReal(sel: RunSelection, targets: string[] = []): Promise<void> {
  if (runActive()) {
    toast("A run is already in progress", "warn");
    go("activity");
    return;
  }
  const r = newRun(sel, false, selectionLabel(sel, targets), targets);
  live.run = r;
  go("activity");
  try {
    await api.startRun(sel, false, (e) => onRunEvent(r, e), targets);
  } catch (e) {
    r.error = errText(e);
    r.finished = Date.now();
    render();
  }
}

async function startDry(sel: RunSelection, targets: string[] = []): Promise<void> {
  if (runActive()) {
    toast("A run is already in progress", "warn");
    return;
  }
  const r = newRun(sel, true, selectionLabel(sel, targets), targets);
  live.dryModal = r;
  openModal({
    id: "dry",
    title: `Dry run: ${esc(r.label)}`,
    icon: `<span style="color:var(--accent-text)">${icon("flask", 18)}</span>`,
    size: "xl",
    body: () => dryRunBody(r),
    foot: () => dryRunFoot(r),
    onDismiss: () => {
      if (!r.finished) void api.cancelRun();
    },
  });
  try {
    await api.startRun(sel, true, (e) => onRunEvent(r, e), targets);
  } catch (e) {
    r.error = errText(e);
    r.finished = Date.now();
    renderModal();
  }
}

function openConfirm(r: RunView): void {
  const deletion = r.confirm?.some((j) => j.reason.kind === "deletion_limit");
  openModal({
    id: "confirm",
    title: deletion ? "Deletion limit reached" : "Mirror into an existing folder?",
    icon: `<span style="color:var(--warn)">${icon("alert", 20)}</span>`,
    size: "lg",
    body: () => confirmBody(r),
    foot: confirmFoot,
    onDismiss: () => answer(r, false),
  });
}

function answer(r: RunView, ok: boolean): void {
  if (r.answered !== null) return;
  r.answered = ok;
  api.answerConfirmation(ok).then(
    () => toast(ok ? "Deletions confirmed for this run" : "Deletions skipped. Copies continue", "info"),
    (e) => toast(errText(e), "err"),
  );
  renderSoon();
}

function runSel(ids: string[]): RunSelection {
  return { kind: "sources", ids };
}

/* ---------- config import / export ---------- */
async function importConfig(): Promise<void> {
  try {
    const file = await api.pickConfigFile(false);
    if (!file) return;
    const sum = await api.inspectImport(file);
    openModal({
      title: "Import configuration",
      size: "lg",
      body: () => `<p style="margin-top:0">${esc(sum.file)} has <b>${fmt(sum.sources.length)} source${sum.sources.length === 1 ? "" : "s"}</b>.${sum.replacesExisting ? " It replaces your current settings; the current file is kept as <code>config.toml.bak</code>." : ""} Sign-ins are never part of a config file.</p>
        <div class="list">${sum.sources
          .map(
            (s) => `<div class="list-row" style="align-items:flex-start">${icon("folder", 15)}<div class="grow" style="min-width:0"><b>${esc(s.name)}</b> <span class="mono small">${esc(s.path)}</span>
          ${s.pathExists ? "" : ` <span class="small" style="color:var(--warn)">missing on this computer</span>`}
          ${s.targets
            .filter((t) => !t.reachable)
            .map((t) => `<div class="small" style="color:var(--warn)">→ ${esc(t.path)}: not reachable here; edit the source after importing</div>`)
            .join("")}</div></div>`,
          )
          .join("") || '<div class="list-empty">No sources.</div>'}</div>`,
      foot: () => `<button class="btn" data-action="dismiss-modal">Cancel</button><button class="btn primary" data-action="import-ok">Import</button>`,
      state: { file },
    });
  } catch (e) {
    toast(errText(e), "err");
  }
}

async function exportConfig(): Promise<void> {
  try {
    const dest = await api.pickConfigFile(true);
    if (!dest) return;
    await api.exportConfig(dest);
    toast(`Exported to ${dest}`);
  } catch (e) {
    toast(errText(e), "err");
  }
}

function dirOf(p: string): string {
  return p.replace(/[\\/][^\\/]*$/, "");
}

/* ---------- click actions ---------- */
type Act = (el: HTMLElement, e: Event) => void;
const A: Record<string, Act> = {
  go: (el) => go(el.dataset.view as View),
  "toggle-sidebar": () => {
    toggleSidebar();
    restoreFocus("side-toggle");
  },
  "modal-backdrop": (el, e) => {
    if (e.target === el) dismissModal();
  },
  "dismiss-modal": () => dismissModal(),
  "close-modal": () => closeModal(),
  "modal-ok": () => {
    const ok = MODAL?.state.ok as (() => void) | undefined;
    closeModal();
    ok?.();
  },
  reload: () => void reload(),

  "add-source": () => startEdit(null),
  edit: (el) => {
    const s = getSource(el.dataset.id!);
    if (s) startEdit(s);
  },
  run: (el) => void startReal(runSel([el.dataset.id!])),
  dry: (el) => void startDry(runSel([el.dataset.id!])),
  "run-again": (el) => void startReal(runSel(el.dataset.ids!.split(","))),
  // "Run all", or with data-to one kind of destination only; a dry run when
  // the "Dry run" checkbox is checked.
  // A destination icon on a source card: that source, that kind of destination only.
  "run-dest": (el) => void (ui.dryRun ? startDry : startReal)(runSel([el.dataset.id!]), [el.dataset.to!]),
  "run-all": (el) => {
    const targets = el.dataset.to ? [el.dataset.to] : [];
    void (ui.dryRun ? startDry : startReal)({ kind: "runAll" }, targets);
  },
  "dry-all": () => void startDry({ kind: "runAll" }),
  menu: (el) => {
    ui.menu = ui.menu === el.dataset.id ? null : el.dataset.id!;
    render();
    $(".menu button")?.focus();
  },
  duplicate: (el) => {
    const s = getSource(el.dataset.id!);
    if (s) startEdit(null, { copyOf: s });
  },
  "src-history": (el) => {
    ui.hist.src = el.dataset.id!;
    go("history");
  },
  "copy-cli": (el) => {
    const s = getSource(el.dataset.id!);
    if (!s) return;
    const shell = S.info?.platform === "windows" ? "pwsh" : "bash";
    copyText(oneLiner({ ...ui.auto, shell, target: { name: s.name }, dry: false, quiet: false, output: "human", noProgress: false, verbose: false, yes: false }, S.info!.cliCommand), "CLI command copied");
  },
  reveal: (el) => {
    const s = getSource(el.dataset.id!);
    if (s) api.openPath(s.path).catch((e) => toast(errText(e), "err"));
  },
  "delete-source": (el) => {
    const s = getSource(el.dataset.id!);
    if (!s) return;
    confirmModal({
      title: `Delete “${s.name}”?`,
      danger: true,
      ok: "Delete source",
      text: `Rustash will stop mirroring <code>${esc(s.paths.join(", "))}</code>. <b>Files already on the destinations are kept</b>; delete them yourself if you no longer need them. History for this source is kept.`,
      onOk: () => void mutate(api.deleteSource(s.id), `Deleted “${s.name}”`),
    });
  },
  "import-config": () => void importConfig(),

  /* accounts & vault */
  "sign-in": (el) => {
    if (MODAL?.id === "signin") closeModal();
    void signIn(el.dataset.k as CloudKind);
  },
  "cancel-signin": () => {
    void api.cancelSignIn();
    closeModal();
  },
  "icloud-sign-in": () => openICloud(false),
  "icloud-reverify": () => openICloud(true),
  "icloud-continue": () => {
    const st = MODAL?.state;
    if (!st || st.busy) return;
    const id = (st.appleId as string).trim();
    if (!id || !st.pw) {
      st.err = "Enter your Apple ID and password.";
      renderModal();
      return;
    }
    void icloudCall(api.icloudBegin(id, st.pw as string));
  },
  "icloud-verify": () => {
    const st = MODAL?.state;
    if (!st || st.busy) return;
    const code = (st.digits as string[]).join("");
    if (!/^\d{6}$/.test(code)) {
      st.err = "Enter all 6 digits.";
      renderModal();
      return;
    }
    void icloudCall(api.icloudAnswer(code));
  },
  "icloud-sms": () => void icloudCall(api.icloudAnswer("sms")),
  "icloud-phone-send": () => {
    const st = MODAL?.state;
    if (st?.choice && !st.busy) void icloudCall(api.icloudAnswer(st.choice as string));
  },
  "icloud-question": () => {
    const st = MODAL?.state;
    if (st && !st.busy) void icloudCall(api.icloudAnswer((st.answer as string).trim()));
  },
  "icloud-retry": () => {
    const st = MODAL?.state;
    if (!st) return;
    const rv = st.reverify as boolean;
    const id = st.appleId;
    Object.assign(st, icloudFresh(rv), { appleId: id });
    renderModal(true);
    if (rv) void icloudCall(api.icloudReverify());
  },
  "copy-signin-link": () => copyText(MODAL?.state.url as string, "Sign-in link copied"),
  "sign-out": (el) => {
    const k = el.dataset.k as CloudKind;
    confirmModal({
      title: `Sign out of ${DEST[k].label}?`,
      danger: true,
      ok: "Sign out",
      text: `Rustash forgets this sign-in and removes its tokens from the vault. <b>Files already in ${DEST[k].label} are kept.</b> Sources with ${DEST[k].label} destinations stop with “Needs sign-in” until you sign in again.`,
      onOk: () => void accountAction(api.signOut(k), `Signed out of ${DEST[k].label}`),
    });
  },
  "test-account": (el) => {
    const k = el.dataset.k as CloudKind;
    void accountAction(api.refreshAccount(k), `${DEST[k].label}: the sign-in works`);
  },
  "unlock-vault": () => openUnlock(),
  "unlock-ok": async () => {
    const st = MODAL!.state;
    if (!st.pw) return;
    st.busy = true;
    st.err = "";
    renderModal();
    try {
      await api.unlockVault(st.pw as string);
      const after = st.after as (() => void) | undefined;
      closeModal();
      toast("Vault unlocked");
      await loadAccounts();
      after?.();
    } catch (e) {
      st.busy = false;
      st.err = errText(e);
      renderModal();
      restoreFocus("unlock-pw");
    }
  },
  "recovery-pass": () => {
    const had = !!S.accounts?.vault.passphraseSlot;
    openNewPassphrase({
      title: had ? "Change recovery passphrase" : "Add recovery passphrase",
      text: `It unlocks the vault if the system keyring is reset or you move to another computer, and lets scripts unlock it with <code>--passphrase-command</code>. Rustash cannot recover it for you: keep it in a password manager.`,
      ok: had ? "Change passphrase" : "Add passphrase",
      run: (p) => api.setRecoveryPassphrase(p),
      done: had ? "Recovery passphrase changed" : "Recovery passphrase added",
    });
  },
  "export-vault": () =>
    openNewPassphrase({
      title: "Back up the vault",
      text: "Saves an encrypted copy of your sign-ins to a file of your choice, protected by its own passphrase. Restore it with <code>rustash vault import</code>.",
      ok: "Choose file…",
      run: (p) => api.exportVault(p).then((f) => (f ? toast(`Backup saved to ${f}`) : undefined)),
      done: "",
    }),
  "newpass-ok": async () => {
    const st = MODAL!.state;
    const opts = st.opts as { run: (p: string) => Promise<unknown>; done: string };
    const a = (st.a as string) ?? "";
    if (a.length < 8) st.err = "Use at least 8 characters";
    else if (a !== st.b) st.err = "The two entries differ";
    else st.err = "";
    if (st.err) return renderModal();
    st.busy = true;
    renderModal();
    try {
      await opts.run(a);
      closeModal();
      if (opts.done) toast(opts.done);
    } catch (e) {
      st.busy = false;
      st.err = errText(e);
      renderModal();
    }
    await loadAccounts();
  },
  "toggle-cloud": (el) => {
    const d = ui.draft!;
    const k = el.dataset.k as NativeCloud;
    const c = d.clouds[k];
    c.on = !c.on;
    if (c.on && !c.path.trim()) c.path = defaultCloudPath(k, d);
    render();
    restoreFocus(c.on ? `cloud-${k}` : `dc-${k}`);
  },
  "import-ok": () => {
    const file = MODAL?.state.file as string;
    closeModal();
    void mutate(api.installImport(file), "Configuration imported").then((ok) => {
      if (ok) go("dashboard");
    });
  },
  "export-config": () => void exportConfig(),
  "open-config-folder": () => api.openPath(dirOf(S.snap!.configPath)).catch((e) => toast(errText(e), "err")),
  "open-data-folder": () => api.openPath(S.info!.dataDir!).catch((e) => toast(errText(e), "err")),
  "open-log-folder": () => api.openPath(S.info!.logDir!).catch((e) => toast(errText(e), "err")),
  "check-update": () => {
    api.checkUpdate().then(
      (v) => {
        if (!v) return toast("Rustash is up to date", "ok");
        openModal({
          title: `Rustash ${esc(v)} is available`,
          body: () => `<p style="margin-top:0">Download and install it now? Rustash restarts when it is done. Runs in progress are stopped.</p>`,
          foot: () => `<button class="btn" data-action="close-modal">Later</button><button class="btn primary" data-action="install-update">Install and restart</button>`,
        });
      },
      (e) => toast(errText(e), "err"),
    );
  },
  "install-update": () => {
    closeModal();
    toast("Downloading the update…", "info");
    api.installUpdate().catch((e) => toast(errText(e), "err"));
  },
  "view-config": () => {
    api.configText().then(
      (text) =>
        openModal({
          title: "config.toml",
          size: "lg",
          body: () => `<p class="muted small" style="margin-top:0">${esc(S.snap!.configPath)} · the command line reads the same file. Edit it in a text editor; the app reloads it automatically.</p><div class="term"><div class="term-body" style="max-height:420px">${esc(text)}</div></div>`,
          foot: () => `<button class="btn" data-action="copy-config">${icon("copy", 13)} Copy</button><button class="btn primary" data-action="close-modal">Close</button>`,
          state: { text },
        }),
      (e) => toast(errText(e), "err"),
    );
  },
  "copy-config": () => copyText(MODAL?.state.text as string, "Config copied"),
  licenses: () => openModal({ title: "Licenses", body: licensesBody, foot: () => `<button class="btn primary" data-action="close-modal">Close</button>` }),

  /* onboarding */
  "onb-next": async () => {
    if (ui.onbStep === 1 && !S.snap!.exists) {
      const ok = await mutate(api.initConfig(ui.onbProviders));
      if (!ok) return;
    }
    ui.onbStep = Math.min(2, ui.onbStep + 1);
    render();
    restoreFocus(ui.onbStep === 2 ? "onb-add" : "onb-next");
  },
  "onb-back": () => {
    ui.onbStep = Math.max(0, ui.onbStep - 1);
    render();
  },
  "onb-add": async () => {
    const p = await api.pickFolder("Choose a folder to back up").catch((e) => {
      toast(errText(e), "err");
      return null;
    });
    if (p) startEdit(null, { path: p });
  },

  /* editor */
  etab: (el) => {
    ui.etab = el.dataset.tab as typeof ui.etab;
    render();
    restoreFocus("tab-" + ui.etab);
    if (ui.etab === "general" && ui.draft && treeReady(ui.draft)) void loadTree("");
    if (ui.etab === "excl" && ui.draft?.kind === "folder" && !ui.preview.report) schedulePreview(0);
  },
  "cancel-edit": () => {
    ui.draft = null;
    go("dashboard");
  },
  "save-source": () => void saveSource(),
  "new-local-add": () => addNewLocal(),
  "new-local-cancel": () => {
    if (!ui.draft) return;
    ui.draft.newLocal = null;
    render();
    restoreFocus("new-local-pick");
  },
  "pick-folder": async (el) => {
    const d = ui.draft;
    if (!d) return;
    const kind = el.dataset.for;
    const at = kind === "local-change" ? +el.dataset.i! : -1;
    const current = at >= 0 ? d.locals[at] : undefined;
    if (kind === "local-change" && !current) return;
    const title =
      kind === "source"
        ? "Choose the folder to back up"
        : kind === "local"
          ? "Choose a destination folder"
          : kind === "local-change"
            ? "Choose a new destination folder"
            : kind === "local-parent"
              ? "Choose where to create the new folder"
              : "Choose a folder to exclude";
    const start =
      kind === "rule" || kind === "source"
        ? d.path
        : current
          ? current.path
          : kind === "local-parent" && d.newLocal
            ? d.newLocal.parent
            : (d.locals.at(-1)?.path ?? "");
    // An existing destination opens in itself; a new one next to the last one.
    const from =
      kind === "local" || (kind === "local-parent" && !d.newLocal) || (current && !d.localInfo[current.path]?.exists) ? dirOf(start) : start;
    const p = await api.pickFolder(title, from).catch((e) => {
      toast(errText(e), "err");
      return null;
    });
    if (!p || ui.draft !== d) return;
    if (kind === "source") {
      if (p !== d.path) clearSelection(d);
      d.path = p;
      d.kind = "folder";
      if (!d.name.trim()) d.name = baseName(p);
      resetTree();
      ui.preview.report = null;
      render();
      void refreshPathInfo();
    } else if (kind === "local") addLocal(p);
    else if (kind === "local-parent") {
      d.newLocal = { parent: p, name: d.newLocal?.name.trim() ? d.newLocal.name : defaultFolderName(d) };
      d.localOn = true;
      render();
      restoreFocus("new-local-name");
      // Prefilled with the source folder's name: selected, so typing replaces it.
      $<HTMLInputElement>("#new-local-name")?.select();
    } else if (current) changeLocal(at, p);
    else {
      const np = p.replace(/\\/g, "/");
      const multi = isMulti(d);
      const root = draftItems(d)
        .map((x) => x.replace(/[\\/]+$/, "").replace(/\\/g, "/"))
        .find((nr) => np.startsWith(nr + "/"));
      if (root === undefined) {
        toast(multi ? "Pick a folder inside one of the source's folders" : "Pick a folder inside the source folder", "warn");
        return;
      }
      const rel = normRel((multi ? baseName(root) + "/" : "") + np.slice(root.length + 1));
      ui.ruleKind = "path";
      if (!d.ex.rules.some((r) => r.v === rel)) d.ex.rules.push({ kind: "path", v: rel });
      exclChanged();
    }
  },
  "add-item": async (el) => {
    const d = ui.draft;
    if (!d) return;
    const kind = el.dataset.kind === "file" ? "file" : "folder";
    const last = draftItems(d).at(-1) ?? "";
    const from = last ? dirOf(last) : "";
    const p = await (kind === "file" ? api.pickFile("Add a file to back up", from) : api.pickFolder("Add a folder to back up", from)).catch((e) => {
      toast(errText(e), "err");
      return null;
    });
    if (!p || ui.draft !== d) return;
    addItem(d, p, kind);
    restoreFocus(kind === "file" ? "add-item-file" : "add-item-folder");
  },
  "rm-item": (el) => {
    const d = ui.draft;
    if (!d) return;
    removeItem(d, +el.dataset.i!);
    restoreFocus("add-item-folder");
  },
  "pick-file": async () => {
    const d = ui.draft;
    if (!d) return;
    const start = d.path.trim() ? (d.kind === "file" ? dirOf(d.path.trim()) : d.path.trim()) : "";
    const p = await api.pickFile("Choose the file to back up", start).catch((e) => {
      toast(errText(e), "err");
      return null;
    });
    if (!p || ui.draft !== d) return;
    if (p !== d.path) clearSelection(d);
    d.path = p;
    d.kind = "file";
    if (!d.name.trim()) d.name = baseName(p);
    resetTree();
    ui.preview.report = null;
    render();
    restoreFocus("pick-source-file");
    void refreshPathInfo();
  },
  "rm-local": (el) => {
    ui.draft!.locals.splice(+el.dataset.i!, 1);
    render();
  },
  "toggle-local": () => {
    const d = ui.draft!;
    d.localOn = !d.localOn;
    render();
    restoreFocus("dc-local");
  },
  "toggle-preset": (el) => {
    const p = ui.draft!.ex.presets;
    const v = el.dataset.v!;
    const at = p.indexOf(v);
    if (at >= 0) p.splice(at, 1);
    else p.push(v);
    exclChanged("preset-" + v);
  },
  "focus-tag": (el, e) => {
    if (e.target === el) $("#ext-input")?.focus();
  },
  "rm-ext": (el) => {
    ui.draft!.ex.exts.splice(+el.dataset.i!, 1);
    exclChanged("ext-input");
  },
  "add-ext": (el) => {
    const ex = ui.draft!.ex.exts;
    if (!ex.includes(el.dataset.v!)) ex.push(el.dataset.v!);
    exclChanged();
  },
  "rule-kind": (el) => {
    ui.ruleKind = el.dataset.v as "path" | "glob";
    render();
    restoreFocus("rule-input");
  },
  "add-rule": () => addRule(),
  "rm-rule": (el) => {
    ui.draft!.ex.rules.splice(+el.dataset.i!, 1);
    exclChanged();
  },
  "tree-twisty": (el) => {
    toggleOpen(el.dataset.path!);
  },
  "tree-check": (el) => {
    toggleCheck(el.dataset.path!);
  },
  "tree-all": () => {
    setChecked(ui.draft!.ex, treeChildren, "", true, true);
    selectionChanged("pick-source-folder");
  },
  "tree-none": () => {
    if (setChecked(ui.draft!.ex, treeChildren, "", true, false)) selectionChanged("pick-source-folder");
  },
  "pv-filter": (el) => {
    ui.pvFilter = el.dataset.v as typeof ui.pvFilter;
    updatePreview();
  },
  rescan: () => {
    ui.tree.children.clear();
    void loadTree("");
    for (const p of ui.tree.open) void loadTree(p);
    schedulePreview(0);
  },

  /* runs */
  "cancel-run": () => {
    const r = live.dryModal && !live.dryModal.finished ? live.dryModal : live.run;
    if (!r || r.finished) return;
    if (r.dry) {
      r.cancelling = true;
      void api.cancelRun();
      renderModal();
      return;
    }
    confirmModal({
      title: "Cancel this run?",
      ok: "Cancel run",
      danger: true,
      text: "Files already copied stay on the destinations. The next run picks up where this one stopped.",
      onOk: () => {
        r.cancelling = true;
        void api.cancelRun();
        render();
      },
    });
  },
  "limit-ok": () => {
    closeModal();
    if (live.run) answer(live.run, true);
  },
  "limit-skip": () => {
    closeModal();
    if (live.run) answer(live.run, false);
  },
  "limit-review": () => {
    const r = live.run;
    closeModal();
    if (!r) return;
    // Nothing has been copied yet (the question comes after planning): stop
    // this run, then show the dry run of the same sources.
    r.thenDry = r.selection;
    r.cancelling = true;
    void api.cancelRun();
    answer(r, false);
  },
  "dry-to-run": () => {
    const r = live.dryModal;
    closeModal();
    if (r) void startReal(r.selection, r.targets);
  },

  /* history */
  "hist-toggle": (el) => {
    const id = +el.dataset.id!;
    const o = ui.hist.open;
    if (o.has(id)) o.delete(id);
    else {
      o.add(id);
      if (!S.events.has(id)) {
        S.events.set(id, "loading");
        api.runEvents(id).then(
          (ev) => {
            S.events.set(id, ev);
            render();
          },
          (e) => {
            S.events.delete(id);
            toast(errText(e), "err");
          },
        );
      }
    }
    render();
  },
  "hist-status": (el) => {
    ui.hist.status = el.dataset.v!;
    render();
  },
  "refresh-history": () => {
    S.events.clear();
    void loadHistory();
  },
  "copy-log": (el) => {
    const ev = S.events.get(+el.dataset.id!);
    if (Array.isArray(ev)) copyText(ev.map((e) => `${e.ts} ${e.level.toUpperCase()} ${e.kind} ${e.rel_path ?? ""} ${e.message ?? ""}`).join("\n"), "Log copied");
  },

  /* automation */
  "auto-output": (el) => {
    ui.auto.output = el.dataset.v as typeof ui.auto.output;
    render();
  },
  "auto-shell": (el) => {
    ui.auto.shell = el.dataset.v as typeof ui.auto.shell;
    render();
  },
  "copy-snippet": () => copyText(snippet(ui.auto, S.info!.cliCommand), "Script copied"),
  "copy-oneliner": () => copyText(oneLiner(ui.auto, S.info!.cliCommand), "Command copied"),
  "auto-try": () => {
    const t = ui.autoTarget;
    void startDry(t === "all" ? { kind: "runAll" } : t === "every" ? { kind: "allSources" } : runSel([t]));
  },

  /* settings */
  theme: (el) => {
    const v = el.dataset.v as Theme;
    applyTheme(v);
    void mutate(api.setSetting("theme", v)).then(() => void api.applyDesktopSettings());
  },
  "setting-set": (el) => {
    const k = el.dataset.k as "deletionMode";
    void mutate(api.setSetting(k, el.dataset.v as "trash" | "permanent"));
  },
};

/* ---------- change / input handlers ---------- */
function setPath(obj: Record<string, unknown>, path: string, val: unknown): void {
  const ks = path.split(".");
  let o = obj as Record<string, unknown>;
  for (let i = 0; i < ks.length - 1; i++) o = o[ks[i]!] as Record<string, unknown>;
  o[ks[ks.length - 1]!] = val;
}

function draftChanged(path: string): void {
  if (path.startsWith("ex.")) exclChanged();
  else render();
}

const C: Record<string, (el: HTMLInputElement) => void> = {
  "icloud-phone": (el) => {
    if (MODAL?.id !== "icloud") return;
    MODAL.state.choice = el.value;
    renderModal();
  },
  keyring: (el) => {
    const on = el.checked;
    void accountAction(api.setKeyringUnlock(on), on ? "The system keyring unlocks the vault" : "The keyring no longer unlocks the vault; you will need the recovery passphrase");
  },
  "draft-bool": (el) => {
    setPath(ui.draft as unknown as Record<string, unknown>, el.dataset.path!, el.checked);
    draftChanged(el.dataset.path!);
    restoreFocus(el.id);
  },
  "draft-val": (el) => {
    setPath(ui.draft as unknown as Record<string, unknown>, el.dataset.path!, el.value === "" ? null : el.value);
    draftChanged(el.dataset.path!);
  },
  "draft-num": (el) => {
    setPath(ui.draft as unknown as Record<string, unknown>, el.dataset.path!, Math.max(0.1, +el.value || 1));
    draftChanged(el.dataset.path!);
  },
  include: (el) => void mutate(api.setInclude(el.dataset.id!, el.checked)).then(() => restoreFocus(el.id)),
  provider: (el) => {
    const k = el.dataset.k as CloudKind;
    const label = { icloud: "iCloud Drive", gdrive: "Google Drive", onedrive: "OneDrive" }[k];
    if (!S.snap!.exists) {
      ui.onbProviders[k] = el.checked;
      render();
      restoreFocus(el.id);
      return;
    }
    void mutate(api.setProviderEnabled(k, el.checked), el.checked ? `${label} enabled` : `${label} hidden. Sources keep their settings but skip it`).then(() =>
      restoreFocus(el.id),
    );
  },
  "hist-src": (el) => {
    ui.hist.src = el.value;
    render();
  },
  "auto-opt": (el) => {
    (ui.auto as unknown as Record<string, boolean>)[el.dataset.k!] = el.checked;
    render();
  },
  "dry-toggle": (el) => {
    ui.dryRun = el.checked;
    render();
    restoreFocus("dry-toggle");
  },
  "auto-target": (el) => {
    ui.autoTarget = el.value;
    const s = getSource(el.value);
    ui.auto.target = el.value === "all" || el.value === "every" ? el.value : { name: s?.name ?? el.value };
    render();
  },
  "setting-num": (el) => {
    const k = el.dataset.k as "maxDeleteCount" | "maxDeletePercent" | "trashRetentionDays" | "concurrency" | "sourceTreeDepth";
    if (k === "sourceTreeDepth") {
      const v = clampDepth(el.value);
      el.value = String(v);
      resetTree();
      void mutate(api.setSetting(k, v)).then(() => {
        restoreFocus(el.id);
        if (ui.draft && treeReady(ui.draft)) void loadTree("");
      });
      return;
    }
    const v = Math.max(k === "concurrency" ? 1 : 0, Math.round(+el.value || 0));
    void mutate(api.setSetting(k, v)).then(() => restoreFocus(el.id));
  },
  "setting-val": (el) => void mutate(api.setSetting("symlinks", el.value as "skip")),
  "setting-bool": (el) => {
    const k = el.dataset.k as "notifications" | "tray" | "closeToTray" | "deletionLimit";
    void mutate(api.setSetting(k, el.checked)).then(() => {
      if (k !== "deletionLimit") void api.applyDesktopSettings();
      restoreFocus(el.id);
    });
  },
  "setting-compare": (el) => void mutate(api.setSetting("compare", el.checked ? "checksum" : "size-mtime")),
};

const I: Record<string, (el: HTMLInputElement) => void> = {
  modal: (el) => {
    if (MODAL) MODAL.state[el.dataset.k!] = el.value;
  },
  /* six one-digit boxes; a pasted or autofilled code fills them all */
  code: (el) => {
    if (MODAL?.id !== "icloud") return;
    const d = MODAL.state.digits as string[];
    let i = Number(el.dataset.i);
    const typed = el.value.replace(/\D/g, "");
    if (!typed) {
      d[i] = "";
      return;
    }
    for (const ch of typed) {
      if (i > 5) break;
      d[i] = ch;
      const box = document.getElementById(`code-${i}`) as HTMLInputElement | null;
      if (box) box.value = ch;
      i++;
    }
    if (d.every((x) => x)) A["icloud-verify"]!(el, new Event("input"));
    else document.getElementById(`code-${Math.min(i, 5)}`)?.focus();
  },
  draft: (el) => {
    const d = ui.draft!;
    setPath(d as unknown as Record<string, unknown>, el.dataset.path!, el.value);
    refreshEditorChrome();
    if (el.dataset.path === "path") {
      resetTree();
      ui.preview.report = null;
      clearTimeout(pathTimer);
      pathTimer = window.setTimeout(() => void refreshPathInfo(), 300);
    }
  },
  "new-local": (el) => {
    const n = ui.draft?.newLocal;
    if (!n) return;
    n.name = el.value;
    const h = $("#new-local-hint");
    if (h) h.innerHTML = newLocalHint(n);
    const b = $<HTMLButtonElement>("#new-local-add");
    if (b) b.disabled = !n.name.trim() || !!folderNameError(n.name);
    refreshEditorChrome();
  },
  "cloud-part": (el) => {
    const k = el.dataset.k as NativeCloud;
    const c = ui.draft?.clouds[k];
    if (!c) return;
    const parent = $<HTMLInputElement>(`#cloud-${k}-parent`)?.value ?? "";
    const name = $<HTMLInputElement>(`#cloud-${k}`)?.value ?? "";
    c.path = joinCloudPath(parent, name);
    const h = $(`#cloud-${k}-hint`);
    if (h) h.innerHTML = cloudHint(k, c.path);
    refreshEditorChrome();
  },
  "hist-q": (el) => {
    ui.hist.q = el.value;
    render();
  },
  "setting-range": (el) => {
    const v = $("#conc-val");
    if (v) v.textContent = el.value;
  },
};

/* ---------- dashboard: manual source order ---------- */
const cardsOf = (list: HTMLElement): HTMLElement[] => [...list.querySelectorAll<HTMLElement>(":scope > .source, :scope > .sort-row")];

/** Editor lists in a manual order (the draft is saved with the source):
 *  the folders and files of a source, and its local destination folders.
 *  `order` lists the old positions in their new order. */
function reorderDraft(kind: string, order: number[], focusAt: number): void {
  const d = ui.draft;
  if (!d) return;
  if (kind === "items") {
    const items = draftItems(d);
    const next = order.map((i) => items[i]).filter((p): p is string => p !== undefined);
    if (next.length === items.length && next.some((p, i) => p !== items[i])) {
      const firstChanged = next[0] !== items[0];
      d.path = next[0]!;
      d.more = next.slice(1);
      // The tree's top level lists the items in this order too.
      const top = ui.tree.children.get("");
      if (Array.isArray(top)) {
        const pos = new Map(next.map((p, i) => [baseName(p), i]));
        ui.tree.children.set("", [...top].sort((a, b) => (pos.get(a.name) ?? 0) - (pos.get(b.name) ?? 0)));
      }
      if (firstChanged) void refreshPathInfo();
    }
  } else if (kind === "locals") {
    const next = order.map((i) => d.locals[i]).filter((t) => t !== undefined);
    if (next.length === d.locals.length) d.locals = next;
  }
  render();
  restoreFocus(`grip-${kind}-${focusAt}`);
}

/** Save a new source order: shown at once, then written to config.toml. */
async function saveOrder(ids: string[], focusId?: string): Promise<void> {
  const snap = S.snap;
  if (!snap) return;
  const same = ids.join("\n") === snap.sources.map((s) => s.id).join("\n");
  if (!same) {
    const byId = new Map(snap.sources.map((s) => [s.id, s]));
    snap.sources = ids.map((id) => byId.get(id)).filter((s): s is SourceView => !!s);
  }
  render();
  restoreFocus(focusId);
  if (same) return;
  await mutate(api.reorderSources(ids));
  restoreFocus(focusId);
}

/** Keyboard reorder on a focused grip: ↑ ↓ move one place, Home / End to the ends. */
function moveByKey(grip: HTMLElement, key: string): boolean {
  const kind = grip.dataset.gripList;
  if (kind) {
    const n = cardsOf(grip.closest<HTMLElement>(".sort-row")!.parentElement!).length;
    const from = +grip.dataset.grip!;
    const to = key === "ArrowUp" ? from - 1 : key === "ArrowDown" ? from + 1 : key === "Home" ? 0 : key === "End" ? n - 1 : -2;
    if (to === -2) return false;
    if (to < 0 || to >= n || to === from) return true;
    const order = [...Array(n).keys()];
    order.splice(from, 1);
    order.splice(to, 0, from);
    reorderDraft(kind, order, to);
    return true;
  }
  const ids = sources().map((s) => s.id);
  const id = grip.dataset.grip!;
  const from = ids.indexOf(id);
  const to = key === "ArrowUp" ? from - 1 : key === "ArrowDown" ? from + 1 : key === "Home" ? 0 : key === "End" ? ids.length - 1 : -2;
  if (to === -2) return false;
  if (from < 0 || to < 0 || to >= ids.length || to === from) return true;
  ids.splice(from, 1);
  ids.splice(to, 0, id);
  void saveOrder(ids, grip.id);
  return true;
}

function wireSourceDrag(): void {
  document.addEventListener("pointerdown", (e) => {
    const grip = (e.target as HTMLElement).closest<HTMLElement>("[data-grip]");
    const card = grip?.closest<HTMLElement>(".source, .sort-row");
    const list = card?.parentElement;
    if (!grip || !card || !list || e.button !== 0 || drag) return;
    e.preventDefault();
    try {
      grip.setPointerCapture(e.pointerId); // keep the moves coming when the pointer leaves the grip
    } catch {
      /* not an active pointer (e.g. synthetic): document listeners still see the moves */
    }
    grip.focus({ preventScroll: true });
    drag = { id: card.dataset.id!, kind: grip.dataset.gripList ?? "sources", card, list, pointer: e.pointerId };
    card.classList.add("dragging");
    list.classList.add("sorting");
  });
  document.addEventListener("pointermove", (e) => {
    if (!drag || e.pointerId !== drag.pointer) return;
    const { card, list } = drag;
    // Drop before the first other card whose middle is below the pointer.
    const next = cardsOf(list).find((c) => {
      if (c === card) return false;
      const r = c.getBoundingClientRect();
      return e.clientY < r.top + r.height / 2;
    });
    if (next) {
      if (card.nextElementSibling !== next) list.insertBefore(card, next);
    } else if (list.lastElementChild !== card) list.appendChild(card);
    // Scroll the page near its top and bottom edges.
    const main = $("#main")!;
    const r = main.getBoundingClientRect();
    if (e.clientY < r.top + 40) main.scrollTop -= 12;
    else if (e.clientY > r.bottom - 40) main.scrollTop += 12;
  });
  const end = (e: PointerEvent): void => {
    if (!drag || e.pointerId !== drag.pointer) return;
    const d = drag;
    drag = null;
    d.card.classList.remove("dragging");
    d.list.classList.remove("sorting");
    if (e.type === "pointercancel") {
      render();
      return;
    }
    const ids = cardsOf(d.list).map((c) => c.dataset.id!);
    if (d.kind !== "sources") {
      reorderDraft(
        d.kind,
        ids.map((x) => +x),
        ids.indexOf(d.id),
      );
      return;
    }
    void saveOrder(ids, `grip-${d.id}`);
  };
  document.addEventListener("pointerup", end);
  document.addEventListener("pointercancel", end);
}

/* ---------- event wiring ---------- */
function wire(): void {
  wireSourceDrag();
  document.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const el = t.closest<HTMLElement>("[data-action]");
    if (!el) {
      if (ui.menu && !t.closest(".menu")) {
        ui.menu = null;
        render();
      }
      return;
    }
    if ((el as HTMLButtonElement).disabled) return;
    const name = el.dataset.action!;
    if (name !== "menu" && ui.menu && !el.closest(".modal")) ui.menu = null;
    A[name]?.(el, e);
  });
  document.addEventListener("change", (e) => {
    const el = (e.target as HTMLElement).closest<HTMLInputElement>("[data-change]");
    if (el) C[el.dataset.change!]?.(el);
  });
  document.addEventListener("input", (e) => {
    const el = (e.target as HTMLElement).closest<HTMLInputElement>("[data-input]");
    if (el) I[el.dataset.input!]?.(el);
  });
  document.addEventListener("keydown", (e) => {
    const t = e.target as HTMLInputElement;
    // Ctrl+B (⌘B): collapse or expand the sidebar, except while typing.
    if (e.key.toLowerCase() === "b" && (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && !MODAL && !t.closest?.("input, textarea, select, [contenteditable]")) {
      e.preventDefault();
      toggleSidebar();
      return;
    }
    if (t.dataset?.grip && !drag && !e.altKey && !e.ctrlKey && !e.metaKey && moveByKey(t, e.key)) {
      e.preventDefault();
      return;
    }
    if (e.key === "Escape") {
      if (MODAL) {
        dismissModal();
        return;
      }
      if (ui.menu) {
        ui.menu = null;
        render();
        return;
      }
    }
    if (e.key === "Tab" && MODAL) {
      const f = $$(".modal button:not([disabled]), .modal input:not([disabled]), .modal select, .modal summary, .modal [tabindex='0']");
      if (f.length) {
        const first = f[0]!;
        const last = f[f.length - 1]!;
        if (e.shiftKey && document.activeElement === first) {
          last.focus();
          e.preventDefault();
        } else if (!e.shiftKey && document.activeElement === last) {
          first.focus();
          e.preventDefault();
        }
      }
    }
    if (t.getAttribute?.("role") === "treeitem" && !e.altKey && !e.ctrlKey && !e.metaKey && treeKey(t, e)) {
      e.preventDefault();
      return;
    }
    // Tabs (WAI-ARIA tabs pattern): arrow keys / Home / End move between tabs.
    if (t.getAttribute?.("role") === "tab" && ["ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key)) {
      const list = t.closest('[role="tablist"]');
      const tabs = list ? Array.from(list.querySelectorAll<HTMLElement>('[role="tab"]')) : [];
      const i = tabs.indexOf(t);
      if (i >= 0) {
        const j = e.key === "Home" ? 0 : e.key === "End" ? tabs.length - 1 : (i + (e.key === "ArrowRight" ? 1 : -1) + tabs.length) % tabs.length;
        e.preventDefault();
        tabs[j]!.click();
        return;
      }
    }
    const key = t.dataset?.key;
    if (key === "ext" && ui.draft) {
      if (e.key === "Enter" || e.key === ",") {
        e.preventDefault();
        const vals = t.value.split(/[,\s]+/).map(normExt).filter(Boolean);
        const ex = ui.draft.ex.exts;
        vals.forEach((v) => {
          if (!ex.includes(v)) ex.push(v);
        });
        exclChanged("ext-input");
      } else if (e.key === "Backspace" && !t.value && ui.draft.ex.exts.length) {
        ui.draft.ex.exts.pop();
        exclChanged("ext-input");
      }
      return;
    }
    if (e.key === "Enter" && t.dataset?.enter && A[t.dataset.enter]) {
      e.preventDefault();
      if (MODAL && t.dataset.k) MODAL.state[t.dataset.k] = (t as HTMLInputElement).value;
      A[t.dataset.enter](t, e);
      return;
    }
    if (key === "rule" && e.key === "Enter") {
      e.preventDefault();
      addRule();
      return;
    }
    if (key === "new-local" && (e.key === "Enter" || e.key === "Escape")) {
      e.preventDefault();
      A[e.key === "Enter" ? "new-local-add" : "new-local-cancel"]!(t, e);
      return;
    }
    if (key === "local" && e.key === "Enter") {
      e.preventDefault();
      addLocal(t.value);
      restoreFocus("local-input");
      return;
    }
    if ((e.key === "Enter" || e.key === " ") && t.dataset?.action && !/^(BUTTON|A|INPUT|SELECT|TEXTAREA)$/.test(t.tagName)) {
      e.preventDefault();
      t.click();
    }
  });
  window.addEventListener("focus", () => void poll());
}

/* ---------- boot ---------- */
export async function boot(): Promise<void> {
  followSystemTheme();
  wire();
  S.info = await api.appInfo();
  ui.auto.shell = S.info.platform === "windows" ? "pwsh" : "bash";
  if (!inApp) {
    $("#main")!.innerHTML = `<div class="page"><div class="banner info">${icon("info", 18)}<div class="grow"><b>Open Rustash with <code>npm run tauri dev</code></b>This page needs the desktop app: it reads and writes your real configuration and runs backups.</div></div></div>`;
    return;
  }
  try {
    await reload();
  } catch (e) {
    $("#main")!.innerHTML = `<div class="page"><div class="banner err">${icon("alert", 18)}<div class="grow"><b>Rustash could not start</b>${esc(errText(e))}</div></div></div>`;
    return;
  }
  if (S.snap!.exists && !S.snap!.sources.length) ui.onbStep = 2;
  void loadHistory();
  void loadAccounts();
  void poll();
  // Tray menu: Run all / Dry run all go through the normal run view and dialogs.
  api.onTrayAction((a) => {
    if (a === "run-all") void startReal({ kind: "runAll" });
    else if (a === "dry-run-all") void startDry({ kind: "runAll" });
  });
  setInterval(() => void poll(), 3000);
  // Keep elapsed times ticking during runs.
  setInterval(() => {
    if (runActive()) renderSoon();
  }, 1000);
  // Inspection hook for the debug-build screenshot/E2E harness (tools/gui-shots).
  (window as unknown as { __rustash: unknown }).__rustash = { S, ui, live, go, render, A, startEdit, runnableTargets, loadAccounts };
}
