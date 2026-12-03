// Controller: boot, rendering, actions (the mockup's A/C/I maps, now backed
// by IPC), run event handling and polling.
import { baseName, esc, fmt } from "../lib/format";
import { api, errText, inApp } from "../services/ipc";
import type { CloudKind, GuiEvent, RunSelection, SourceInput, SourceView, Theme } from "../services/types";
import { icon } from "../ui/icons";
import { MODAL, closeModal, confirmModal, copyText, dismissModal, openModal, renderModal, toast } from "../ui/overlay";
import { fromDto, newSourceDraft, normExt, normRel, toDto, toggleUnchecked } from "./exclusions";
import { oneLiner, snippet } from "./snippets";
import {
  S,
  getSource,
  included,
  live,
  runActive,
  runnableTargets,
  ui,
  type Draft,
  type JobView,
  type RunView,
  type View,
} from "./state";
import { applyTheme, followSystemTheme } from "./theme";
import { confirmBody, confirmFoot, dryRunBody, dryRunFoot, viewActivity } from "./views/activity";
import { viewAccounts, viewAutomation, viewSettings, licensesBody } from "./views/configure";
import { renderSidebar, viewConfigError, viewDashboard } from "./views/dashboard";
import { editorFoot, previewPanel, validate, viewEditor } from "./views/editor";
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

export function render(): void {
  if (!S.snap) return;
  const active = document.activeElement && !MODAL ? document.activeElement.id : null;
  $("#sidebar")!.innerHTML = renderSidebar();
  const main = $("#main")!;
  const st = main.scrollTop;
  if (ui.view === "editor" && !ui.draft) ui.view = "dashboard";
  main.innerHTML = S.snap.error && S.snap.exists ? viewConfigError() : VIEWS[ui.view]();
  main.scrollTop = st;
  restoreFocus(active);
  if (MODAL?.id === "dry" || MODAL?.id === "confirm") renderModal();
}

let raf = 0;
/** Coalesce frequent re-renders (run progress) into one per frame. */
function renderSoon(): void {
  if (raf) return;
  raf = requestAnimationFrame(() => {
    raf = 0;
    if (ui.view === "activity" || MODAL?.id === "dry" || ui.view === "dashboard") render();
    else $("#sidebar")!.innerHTML = renderSidebar();
  });
}

export function go(view: View): void {
  ui.view = view;
  ui.menu = null;
  if (view === "history" || view === "activity") void loadHistory();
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
      else $("#sidebar")!.innerHTML = renderSidebar();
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
    path: s?.path ?? path,
    include: s?.includeInRunAll ?? true,
    locals: locals.map((t) => ({ ...t })),
    localOn: s ? locals.length > 0 : true,
    kept: s ? s.targets.filter((t) => t.kind !== "local").map((t) => ({ ...t })) : [],
    ex: s ? fromDto(s.exclude) : newSourceDraft(),
    pathInfo: null,
    localInfo: {},
    saving: false,
  };
}

function draftInput(d: Draft): SourceInput {
  return {
    id: d.id,
    name: d.name.trim(),
    path: d.path.trim(),
    includeInRunAll: d.include,
    exclude: toDto(d.ex),
    targets: [...(d.localOn ? d.locals : []), ...d.kept],
  };
}

function startEdit(s: SourceView | null, opts: { path?: string; copyOf?: SourceView } = {}): void {
  const src = opts.copyOf ?? s;
  ui.draft = draftFrom(src ?? null, opts.path);
  if (opts.copyOf) {
    ui.draft.id = "";
    ui.draft.name = `${opts.copyOf.name} (copy)`;
    ui.draft.locals = [];
    ui.draft.kept = [];
  }
  ui.draftNew = !s;
  ui.etab = "general";
  ui.tree = { open: new Set(), children: new Map() };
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

let pathTimer = 0;
async function refreshPathInfo(): Promise<void> {
  const d = ui.draft;
  if (!d) return;
  const p = d.path.trim();
  d.pathInfo = p ? await api.pathInfo(p).catch(() => null) : null;
  if (ui.draft !== d) return;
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
  if (!d.path.trim()) {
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
  if (!d || !d.path.trim() || ui.tree.children.has(rel)) return;
  ui.tree.children.set(rel, "loading");
  try {
    const kids = await api.listDirs(d.path.trim(), rel);
    if (ui.draft === d) ui.tree.children.set(rel, kids);
  } catch (e) {
    if (ui.draft === d) ui.tree.children.set(rel, errText(e));
  }
  if (ui.view === "editor" && ui.etab === "excl") {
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

function addLocal(path: string): void {
  const d = ui.draft;
  const p = path.trim();
  if (!d || !p) return;
  if (!d.locals.some((t) => t.path === p)) d.locals.push({ id: "", kind: "local", path: p });
  d.localOn = true;
  void refreshLocalInfo(p);
  render();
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
function newRun(selection: RunSelection, dry: boolean, label: string): RunView {
  return {
    dry,
    selection,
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
    thenDry: null,
  };
}

function selectionLabel(sel: RunSelection): string {
  if (sel.kind === "runAll") return `Run all (${included().length})`;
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
  switch (ev.type) {
    case "progress": {
      const j = job(r, ev.job);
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
        case "job_started": {
          const j = job(r, e.job);
          j.filesTotal = e.files;
          j.bytesTotal = e.bytes;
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
  if (r.dry) {
    if (MODAL?.id === "dry") renderModal();
    else if (r.error) toast(r.error, "err");
    return;
  }
  const rep = r.report;
  if (r.error) toast(r.error, "err");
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
    void startDry(sel);
  }
}

async function startReal(sel: RunSelection): Promise<void> {
  if (runActive()) {
    toast("A run is already in progress", "warn");
    go("activity");
    return;
  }
  const r = newRun(sel, false, selectionLabel(sel));
  live.run = r;
  go("activity");
  try {
    await api.startRun(sel, false, (e) => onRunEvent(r, e));
  } catch (e) {
    r.error = errText(e);
    r.finished = Date.now();
    render();
  }
}

async function startDry(sel: RunSelection): Promise<void> {
  if (runActive()) {
    toast("A run is already in progress", "warn");
    return;
  }
  const r = newRun(sel, true, selectionLabel(sel));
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
    await api.startRun(sel, true, (e) => onRunEvent(r, e));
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
  "run-all": () => void startReal({ kind: "runAll" }),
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
      text: `Rustash will stop mirroring <code>${esc(s.path)}</code>. <b>Files already on the destinations are kept</b>; delete them yourself if you no longer need them. History for this source is kept.`,
      onOk: () => void mutate(api.deleteSource(s.id), `Deleted “${s.name}”`),
    });
  },
  "import-config": () => void importConfig(),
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
    if (ui.etab === "excl") {
      void loadTree("");
      if (!ui.preview.report) schedulePreview(0);
    }
  },
  "cancel-edit": () => {
    ui.draft = null;
    go("dashboard");
  },
  "save-source": () => void saveSource(),
  "pick-folder": async (el) => {
    const d = ui.draft;
    if (!d) return;
    const kind = el.dataset.for;
    const title = kind === "source" ? "Choose the folder to back up" : kind === "local" ? "Choose a destination folder" : "Choose a folder to exclude";
    const start = kind === "rule" || kind === "source" ? d.path : (d.locals.at(-1)?.path ?? "");
    const p = await api.pickFolder(title, kind === "local" ? dirOf(start) : start).catch((e) => {
      toast(errText(e), "err");
      return null;
    });
    if (!p || ui.draft !== d) return;
    if (kind === "source") {
      d.path = p;
      if (!d.name.trim()) d.name = baseName(p);
      ui.tree = { open: new Set(), children: new Map() };
      ui.preview.report = null;
      render();
      void refreshPathInfo();
    } else if (kind === "local") addLocal(p);
    else {
      const root = d.path.replace(/[\\/]+$/, "");
      const np = p.replace(/\\/g, "/");
      const nr = root.replace(/\\/g, "/");
      if (!np.startsWith(nr + "/")) {
        toast("Pick a folder inside the source folder", "warn");
        return;
      }
      const rel = normRel(np.slice(nr.length));
      ui.ruleKind = "path";
      if (!d.ex.rules.some((r) => r.v === rel)) d.ex.rules.push({ kind: "path", v: rel });
      exclChanged();
    }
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
    const p = el.dataset.path!;
    if (ui.tree.open.has(p)) ui.tree.open.delete(p);
    else {
      ui.tree.open.add(p);
      void loadTree(p);
    }
    render();
  },
  "tree-all": () => {
    ui.draft!.ex.unchecked = [];
    exclChanged();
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
      void api.cancelRun();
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
    if (r) void startReal(r.selection);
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
    void mutate(api.setSetting("theme", v));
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
  tree: (el) => {
    toggleUnchecked(ui.draft!.ex, el.dataset.path!, el.checked);
    exclChanged(el.id);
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
  "auto-target": (el) => {
    ui.autoTarget = el.value;
    const s = getSource(el.value);
    ui.auto.target = el.value === "all" || el.value === "every" ? el.value : { name: s?.name ?? el.value };
    render();
  },
  "setting-num": (el) => {
    const k = el.dataset.k as "maxDeleteCount" | "maxDeletePercent" | "trashRetentionDays" | "concurrency";
    const v = Math.max(k === "concurrency" ? 1 : 0, Math.round(+el.value || 0));
    void mutate(api.setSetting(k, v)).then(() => restoreFocus(el.id));
  },
  "setting-val": (el) => void mutate(api.setSetting("symlinks", el.value as "skip")),
  "setting-compare": (el) => void mutate(api.setSetting("compare", el.checked ? "checksum" : "size-mtime")),
};

const I: Record<string, (el: HTMLInputElement) => void> = {
  draft: (el) => {
    const d = ui.draft!;
    setPath(d as unknown as Record<string, unknown>, el.dataset.path!, el.value);
    refreshEditorChrome();
    if (el.dataset.path === "path") {
      ui.tree = { open: new Set(), children: new Map() };
      ui.preview.report = null;
      clearTimeout(pathTimer);
      pathTimer = window.setTimeout(() => void refreshPathInfo(), 300);
    }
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

/* ---------- event wiring ---------- */
function wire(): void {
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
    if (key === "rule" && e.key === "Enter") {
      e.preventDefault();
      addRule();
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
  void poll();
  setInterval(() => void poll(), 3000);
  // Keep elapsed times ticking during runs.
  setInterval(() => {
    if (runActive()) renderSoon();
  }, 1000);
  // Inspection hook for the debug-build screenshot/E2E harness (tools/gui-shots).
  (window as unknown as { __rustash: unknown }).__rustash = { S, ui, live, go, render, A, startEdit, runnableTargets };
}
