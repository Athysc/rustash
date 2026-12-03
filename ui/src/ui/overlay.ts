// Toasts and modal dialogs (ported from the mockup's infrastructure).
import { esc } from "../lib/format";
import { icon } from "./icons";

const $ = <T extends Element = HTMLElement>(s: string, r: ParentNode = document) => r.querySelector(s) as T | null;

export function toast(msg: string, kind: "ok" | "err" | "warn" | "info" = "ok"): void {
  const ic = ({ ok: "check", err: "x", warn: "alert", info: "info" } as const)[kind];
  const el = document.createElement("div");
  el.className = `toast ${kind}`;
  // Errors interrupt screen readers; the rest is announced politely (#toasts is role=status).
  if (kind === "err") el.setAttribute("role", "alert");
  el.innerHTML = `${icon(ic, 16)}<span>${esc(msg)}</span>`;
  const box = $("#toasts")!;
  while (box.children.length >= 3) box.firstElementChild!.remove();
  box.appendChild(el);
  setTimeout(() => {
    el.classList.add("out");
    setTimeout(() => el.remove(), 250);
  }, kind === "err" ? 6000 : 3200);
}

export function copyText(text: string, label = "Copied to clipboard"): void {
  const fallback = () => {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    try {
      document.execCommand("copy");
      toast(label);
    } catch {
      toast("Copy failed. Select the text manually", "warn");
    }
    ta.remove();
  };
  if (navigator.clipboard && window.isSecureContext) navigator.clipboard.writeText(text).then(() => toast(label), fallback);
  else fallback();
}

export interface Modal {
  title: string;
  icon?: string;
  size?: string;
  body: () => string;
  foot?: () => string;
  /** Called when closed by Esc, the X or the backdrop (not by an action that closes it itself). */
  onDismiss?: () => void;
  state: Record<string, any>;
  returnFocus?: Element | null;
  id?: string;
}

export let MODAL: Modal | null = null;

export function openModal(m: Omit<Modal, "state"> & { state?: Modal["state"] }): void {
  MODAL = { ...m, state: m.state ?? {}, returnFocus: document.activeElement };
  renderModal(true);
}

export function renderModal(first = false): void {
  const root = $("#modal-root")!;
  if (!MODAL) {
    root.innerHTML = "";
    return;
  }
  const active = document.activeElement?.id;
  const scroll = $(".modal-body", root)?.scrollTop ?? 0;
  root.innerHTML = `
    <div class="modal-backdrop" data-action="modal-backdrop">
      <div class="modal ${MODAL.size ?? ""}" role="dialog" aria-modal="true" aria-labelledby="modal-title">
        <div class="modal-head">
          ${MODAL.icon ?? ""}<h2 id="modal-title">${MODAL.title}</h2>
          <button class="btn ghost sm icon" data-action="dismiss-modal" aria-label="Close">${icon("x", 16)}</button>
        </div>
        <div class="modal-body">${MODAL.body()}</div>
        ${MODAL.foot ? `<div class="modal-foot">${MODAL.foot()}</div>` : ""}
      </div>
    </div>`;
  const body = $(".modal-body", root);
  if (body && !first) body.scrollTop = scroll;
  const el = active ? document.getElementById(active) : null;
  if (el && root.contains(el)) el.focus();
  else if (first) {
    const f = $<HTMLElement>(".modal [autofocus]") || $<HTMLElement>(".modal-foot .btn.primary") || $<HTMLElement>(".modal-foot .btn") || $<HTMLElement>(".modal .btn");
    f?.focus();
  }
}

/** Close without triggering onDismiss. */
export function closeModal(): void {
  if (!MODAL) return;
  const m = MODAL;
  MODAL = null;
  renderModal();
  if (m.returnFocus instanceof HTMLElement && document.contains(m.returnFocus)) m.returnFocus.focus();
}

/** Close as a "cancel" (Esc, X, backdrop). */
export function dismissModal(): void {
  const m = MODAL;
  closeModal();
  m?.onDismiss?.();
}

export function confirmModal(o: { title: string; text: string; ok?: string; danger?: boolean; onOk: () => void }): void {
  openModal({
    title: esc(o.title),
    icon: o.danger ? `<span style="color:var(--err)">${icon("alert", 18)}</span>` : "",
    body: () => `<p style="margin:0">${o.text}</p>`,
    foot: () => `<button class="btn" data-action="dismiss-modal">Cancel</button>
      <button class="btn ${o.danger ? "danger solid" : "primary"}" data-action="modal-ok">${esc(o.ok ?? "Confirm")}</button>`,
    state: { ok: o.onOk },
  });
}
