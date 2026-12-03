// Utilitários de interface: formatação, destaque, toasts, diálogos e menus.

const nf = new Intl.NumberFormat("pt-BR");
const df = new Intl.DateTimeFormat("pt-BR", { dateStyle: "short", timeStyle: "short" });

export function fmtCount(n: number): string {
  return nf.format(n);
}

export function fmtSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = bytes / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toLocaleString("pt-BR", { maximumFractionDigits: v < 10 ? 1 : 0 })} ${units[i]}`;
}

export function fmtDate(ms: number): string {
  return ms > 0 ? df.format(new Date(ms)) : "";
}

export function extOf(name: string): string {
  const i = name.lastIndexOf(".");
  return i > 0 ? name.slice(i + 1).toLowerCase() : "";
}

/** Cria um elemento com classes e filhos (texto é sempre inserido como texto, nunca HTML). */
export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<HTMLElementTagNameMap[K]> & { class?: string } = {},
  ...children: (Node | string | null | undefined | false)[]
): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  const { class: cls, ...rest } = props;
  if (cls) e.className = cls;
  Object.assign(e, rest);
  for (const c of children) if (c !== null && c !== undefined && c !== false) e.append(c);
  return e;
}

/** Preenche `target` com `text`, envolvendo os trechos encontrados em <mark>. */
export function highlight(target: HTMLElement, text: string, terms: string[]): void {
  target.textContent = "";
  if (!terms.length) {
    target.textContent = text;
    return;
  }
  const lower = text.toLowerCase();
  const marks: [number, number][] = [];
  for (const t of terms) {
    if (!t) continue;
    let i = lower.indexOf(t);
    while (i >= 0) {
      marks.push([i, i + t.length]);
      i = lower.indexOf(t, i + t.length);
    }
  }
  if (!marks.length || lower.length !== text.length) {
    target.textContent = text;
    return;
  }
  marks.sort((a, b) => a[0] - b[0]);
  let pos = 0;
  for (const [s, e] of marks) {
    if (s < pos) continue;
    if (s > pos) target.append(text.slice(pos, s));
    target.append(el("mark", {}, text.slice(s, e)));
    pos = e;
  }
  if (pos < text.length) target.append(text.slice(pos));
}

export function toast(msg: string, kind: "info" | "error" = "info"): void {
  const t = el("div", { class: `toast ${kind === "error" ? "error" : ""}` }, msg);
  document.getElementById("toasts")!.append(t);
  setTimeout(() => t.remove(), kind === "error" ? 5000 : 2200);
}

/** Abre um diálogo modal; resolve quando fechado. */
export function modal(build: (close: () => void) => HTMLElement, onClose?: () => void): () => void {
  const root = document.getElementById("modal-root")!;
  const app = document.getElementById("app")!;
  const overlay = el("div", { class: "overlay" });
  const prevFocus = document.activeElement as HTMLElement | null;
  const previousOverlay = root.lastElementChild as HTMLElement | null;
  closeMenu();
  const close = () => {
    if (root.lastElementChild !== overlay) return;
    overlay.remove();
    document.removeEventListener("keydown", onKey, true);
    app.inert = root.childElementCount > 0;
    if (previousOverlay) previousOverlay.inert = false;
    onClose?.();
    prevFocus?.focus();
  };
  const onKey = (e: KeyboardEvent) => {
    if (root.lastElementChild !== overlay) return;
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      close();
    } else if (e.key === "Tab") {
      const controls = [...overlay.querySelectorAll<HTMLElement>("button, input, textarea, select, a[href], [tabindex]")]
        .filter((control) => control.tabIndex >= 0 && !control.matches(":disabled") && control.getClientRects().length > 0);
      const first = controls[0];
      const last = controls.at(-1);
      const active = document.activeElement;
      if (!first || !overlay.contains(active) || active === (e.shiftKey ? first : last)) {
        e.preventDefault();
        (e.shiftKey ? last : first)?.focus();
      }
    }
  };
  overlay.addEventListener("mousedown", (e) => {
    if (e.target === overlay) close();
  });
  document.addEventListener("keydown", onKey, true);
  const dialog = build(close);
  dialog.setAttribute("aria-modal", "true");
  const heading = dialog.querySelector("h2");
  if (heading?.textContent) dialog.setAttribute("aria-label", heading.textContent);
  overlay.append(dialog);
  root.append(overlay);
  app.inert = true;
  if (previousOverlay) previousOverlay.inert = true;
  dialog.querySelector<HTMLElement>("button, input, select, a[href]")?.focus();
  return close;
}

export function confirmDialog(title: string, text: string, okLabel: string, danger = false): Promise<boolean> {
  return new Promise((resolve) => {
    let result = false;
    modal(
      (close) => {
        const ok = el("button", { class: `btn ${danger ? "danger" : "primary"}`, textContent: okLabel });
        const cancel = el("button", { class: "btn", textContent: "Cancelar" });
        ok.onclick = () => {
          result = true;
          close();
        };
        cancel.onclick = close;
        const d = el("div", { class: "dialog", role: "dialog" }, el("h2", {}, title), el("p", {}, text), el("div", { class: "buttons" }, cancel, ok));
        setTimeout(() => (danger ? cancel : ok).focus());
        return d;
      },
      () => resolve(result),
    );
  });
}

export function promptDialog(title: string, value: string, okLabel: string, selectUntil?: number): Promise<string | null> {
  return new Promise((resolve) => {
    let result: string | null = null;
    modal(
      (close) => {
        const input = el("input", { type: "text", value, ariaLabel: title });
        const ok = el("button", { class: "btn primary", textContent: okLabel });
        const cancel = el("button", { class: "btn", textContent: "Cancelar" });
        const submit = () => {
          result = input.value;
          close();
        };
        ok.onclick = submit;
        cancel.onclick = close;
        input.onkeydown = (e) => {
          if (e.key === "Enter") submit();
        };
        setTimeout(() => {
          input.focus();
          input.setSelectionRange(0, selectUntil ?? value.length);
        });
        return el("div", { class: "dialog", role: "dialog" }, el("h2", {}, title), input, el("div", { class: "buttons" }, cancel, ok));
      },
      () => resolve(result),
    );
  });
}

export interface MenuItem {
  label?: string;
  kbd?: string;
  danger?: boolean;
  action?: () => void;
  remove?: () => void;
  sep?: boolean;
  header?: string;
  note?: string;
}

const menuEl = () => document.getElementById("menu")!;

export function closeMenu(): void {
  menuEl().classList.add("hidden");
}

/** Menu flutuante posicionado em (x, y), ajustado para caber na janela. */
export function openMenu(items: MenuItem[], x: number, y: number): void {
  const m = menuEl();
  m.textContent = "";
  for (const it of items) {
    if (it.sep) m.append(el("div", { class: "sep" }));
    else if (it.header) m.append(el("div", { class: "label" }, it.header));
    else if (it.note) m.append(el("div", { class: "empty-note" }, it.note));
    else {
      const b = el("button", { class: `item ${it.danger ? "danger" : ""}`, role: "menuitem" }, el("span", {}, it.label ?? ""));
      if (it.kbd) b.append(el("span", { class: "kbd" }, it.kbd));
      if (it.remove) {
        const x = el("button", { class: "x", title: "Remover", textContent: "✕" });
        x.onclick = (e) => {
          e.stopPropagation();
          it.remove!();
          closeMenu();
        };
        b.append(x);
      }
      b.onclick = () => {
        closeMenu();
        it.action?.();
      };
      m.append(b);
    }
  }
  m.classList.remove("hidden");
  const r = m.getBoundingClientRect();
  m.style.left = `${Math.max(4, Math.min(x, innerWidth - r.width - 6))}px`;
  m.style.top = `${Math.max(4, Math.min(y, innerHeight - r.height - 6))}px`;
  (m.querySelector(".item") as HTMLElement | null)?.focus();
}

document.addEventListener("mousedown", (e) => {
  const m = menuEl();
  if (!m.classList.contains("hidden") && !m.contains(e.target as Node)) closeMenu();
  const p = document.getElementById("popover")!;
  if (!p.classList.contains("hidden") && !p.contains(e.target as Node) && !(e.target as HTMLElement).closest("#btn-help")) {
    p.classList.add("hidden");
  }
});

document.addEventListener("keydown", (e) => {
  const m = menuEl();
  if (m.classList.contains("hidden")) return;
  const items = [...m.querySelectorAll<HTMLElement>(".item")];
  const i = items.indexOf(document.activeElement as HTMLElement);
  if (e.key === "Escape") {
    closeMenu();
    e.preventDefault();
    e.stopPropagation();
  } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    const n = items.length;
    items[(i + (e.key === "ArrowDown" ? 1 : -1) + n) % n]?.focus();
    e.preventDefault();
    e.stopPropagation();
  }
}, true);
