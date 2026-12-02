// Lista virtualizada de resultados: só as linhas visíveis existem no DOM e as
// páginas são buscadas no serviço sob demanda enquanto o usuário rola.
import { api, fullPath, type Row, type SearchParams, type SortField } from "./api";
import { prefs, savePrefs } from "./prefs";
import { el, extOf, fmtDate, fmtSize, highlight } from "./ui";

const PAGE = 200;
const OVERSCAN = 8;

interface Column {
  id: string;
  label: string;
  sort: SortField;
  num?: boolean;
  defaultWidth: number;
  render: (cell: HTMLElement, r: Row) => void;
}

const iconCache = new Map<string, string>();
const PER_FILE_ICON = new Set(["exe", "ico", "lnk", "url", "cur", "ani", "msc", "scr", "cpl"]);

export function iconKey(r: Row): string {
  if (r.is_dir) return "folder";
  const ext = extOf(r.name);
  return PER_FILE_ICON.has(ext) ? fullPath(r) : `.${ext}`;
}

export function cachedIcon(key: string): string | undefined {
  return iconCache.get(key);
}

export class Results {
  total = 0;
  highlights: string[] = [];
  selected = new Set<number>();
  cursor = -1;
  private anchor = -1;
  private pages = new Map<number, Row[]>();
  private stale = new Map<number, Row[]>();
  private inflight = new Set<number>();
  private params: SearchParams | null = null;
  private epoch = 0;
  private pool: HTMLElement[] = [];
  private iconQueue = new Set<string>();
  private iconTimer = 0;
  private raf = 0;
  private columns: Column[] = [];
  onSelectionChange: () => void = () => {};
  onOpen: (index: number, e: MouseEvent | KeyboardEvent) => void = () => {};
  onContextMenu: (x: number, y: number) => void = () => {};
  onSortChange: () => void = () => {};
  onDragOut: (indices: number[]) => void = () => {};

  constructor(
    private viewport: HTMLElement,
    private spacer: HTMLElement,
    private thead: HTMLElement,
  ) {
    viewport.addEventListener("scroll", () => this.schedule());
    new ResizeObserver(() => this.schedule()).observe(viewport);
    viewport.addEventListener("mousedown", (e) => this.onMouseDown(e));
    viewport.addEventListener("dblclick", (e) => {
      const i = this.indexAt(e);
      if (i >= 0) this.onOpen(i, e);
    });
    viewport.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      const i = this.indexAt(e);
      if (i >= 0 && !this.selected.has(i)) this.selectOnly(i);
      if (this.selected.size) this.onContextMenu(e.clientX, e.clientY);
    });
    this.buildColumns();
  }

  // ------------------------------------------------------------ colunas
  buildColumns(): void {
    const name: Column = {
      id: "name", label: "Nome", sort: "name", defaultWidth: 34,
      render: (c, r) => {
        c.className = "cell name";
        const key = iconKey(r);
        const src = iconCache.get(key);
        const icon = src ? el("img", { src, alt: "", draggable: false }) : el("i", { class: "ph" });
        if (!src) this.queueIcon(key);
        const label = el("span");
        highlight(label, r.name, this.highlights);
        c.replaceChildren(icon, label);
        c.title = r.name;
      },
    };
    const path: Column = {
      id: "path", label: "Pasta", sort: "path", defaultWidth: 38,
      render: (c, r) => {
        c.className = "cell path";
        highlight(c, r.path, prefs.options.match_path ? this.highlights : []);
        c.title = r.path;
      },
    };
    const size: Column = {
      id: "size", label: "Tamanho", sort: "size", num: true, defaultWidth: 10,
      render: (c, r) => {
        c.className = "cell num";
        c.textContent = r.is_dir ? "" : fmtSize(r.size);
      },
    };
    const modified: Column = {
      id: "modified", label: "Modificado", sort: "modified", num: true, defaultWidth: 18,
      render: (c, r) => {
        c.className = "cell num";
        c.textContent = fmtDate(r.modified);
      },
    };
    const created: Column = {
      id: "created", label: "Criado", sort: "created", num: true, defaultWidth: 18,
      render: (c, r) => {
        c.className = "cell num";
        c.textContent = fmtDate(r.created);
      },
    };
    this.columns = [name, path, size, modified, ...(prefs.showCreated ? [created] : [])];
    this.pool.forEach((p) => p.remove());
    this.pool = [];
    this.applyWidths();
    this.renderHeader();
    this.schedule();
  }

  private applyWidths(): void {
    const ws = this.columns.map((c) => prefs.widths[c.id] ?? c.defaultWidth);
    const sum = ws.reduce((a, b) => a + b, 0);
    const tpl = ws.map((w) => `${((w / sum) * 100).toFixed(3)}%`).join(" ");
    document.documentElement.style.setProperty("--cols", tpl);
  }

  renderHeader(): void {
    this.thead.replaceChildren(
      ...this.columns.map((c, idx) => {
        const sorted = prefs.sort === c.sort;
        const th = el("div", { class: `th ${c.num ? "num" : ""} ${sorted ? "sorted" : ""}`, role: "columnheader" }, c.label);
        if (sorted) th.append(el("span", { class: "arrow" }, prefs.descending ? "▼" : "▲"));
        th.onclick = (e) => {
          if ((e.target as HTMLElement).classList.contains("grip")) return;
          if (prefs.sort === c.sort) prefs.descending = !prefs.descending;
          else {
            prefs.sort = c.sort;
            prefs.descending = c.num === true; // tamanho/datas: maiores/recentes primeiro
          }
          savePrefs();
          this.renderHeader();
          this.onSortChange();
        };
        const grip = el("div", { class: "grip" });
        grip.onmousedown = (e) => this.startResize(e, idx);
        th.append(grip);
        return th;
      }),
    );
  }

  private startResize(e: MouseEvent, idx: number): void {
    e.preventDefault();
    e.stopPropagation();
    const total = this.thead.getBoundingClientRect().width;
    const ws = this.columns.map((c) => prefs.widths[c.id] ?? c.defaultWidth);
    const sum = ws.reduce((a, b) => a + b, 0);
    const startX = e.clientX;
    const a = ws[idx], b = ws[idx + 1];
    const move = (ev: MouseEvent) => {
      const delta = ((ev.clientX - startX) / total) * sum;
      const na = Math.max(5, a + delta), nb = Math.max(5, b - (na - a));
      prefs.widths[this.columns[idx].id] = na;
      prefs.widths[this.columns[idx + 1].id] = nb;
      this.applyWidths();
    };
    const up = () => {
      removeEventListener("mousemove", move);
      removeEventListener("mouseup", up);
      savePrefs();
    };
    addEventListener("mousemove", move);
    addEventListener("mouseup", up);
  }

  // ------------------------------------------------------------ dados
  /** Instala um novo resultado. `keep` = atualização silenciosa (mantém rolagem e seleção). */
  setResult(params: SearchParams, total: number, rows: Row[], highlights: string[], keep: boolean): void {
    this.epoch++;
    this.params = params;
    this.total = total;
    this.highlights = highlights;
    this.stale = keep ? this.pages : new Map();
    this.pages = new Map([[0, rows]]);
    this.inflight.clear();
    if (!keep) {
      this.selected.clear();
      this.cursor = total > 0 ? 0 : -1;
      this.anchor = this.cursor;
      if (this.cursor === 0) this.selected.add(0);
      this.viewport.scrollTop = 0;
    } else {
      for (const i of [...this.selected]) if (i >= total) this.selected.delete(i);
      if (this.cursor >= total) this.cursor = total - 1;
    }
    this.spacer.style.height = `${total * this.rowH()}px`;
    this.render();
    this.onSelectionChange();
  }

  rowH(): number {
    return parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--row-h")) || 30;
  }

  row(i: number): Row | undefined {
    const p = Math.floor(i / PAGE);
    return (this.pages.get(p) ?? this.stale.get(p))?.[i % PAGE];
  }

  /** Garante as linhas carregadas (para ações sobre seleções grandes). */
  async rows(indices: number[]): Promise<Row[]> {
    const need = new Set(indices.map((i) => Math.floor(i / PAGE)).filter((p) => !this.pages.has(p)));
    await Promise.all([...need].map((p) => this.fetchPage(p)));
    return indices.map((i) => this.row(i)).filter((r): r is Row => !!r);
  }

  private async fetchPage(p: number): Promise<void> {
    if (!this.params || this.inflight.has(p)) return;
    this.inflight.add(p);
    const epoch = this.epoch;
    try {
      const res = await api.search({ ...this.params, offset: p * PAGE, count: PAGE });
      if (epoch !== this.epoch) return;
      this.pages.set(p, res.rows);
      this.schedule();
    } catch {
      /* a próxima rolagem tenta de novo */
    } finally {
      if (epoch === this.epoch) this.inflight.delete(p);
    }
  }

  // ------------------------------------------------------------ renderização
  schedule(): void {
    if (!this.raf) this.raf = requestAnimationFrame(() => {
      this.raf = 0;
      this.render();
    });
  }

  render(): void {
    const h = this.rowH();
    const top = this.viewport.scrollTop;
    const first = Math.max(0, Math.floor(top / h) - OVERSCAN);
    const last = Math.min(this.total - 1, Math.ceil((top + this.viewport.clientHeight) / h) + OVERSCAN);
    const count = Math.max(0, last - first + 1);
    while (this.pool.length < count) {
      const r = el("div", { class: "row", role: "row" });
      for (let k = 0; k < this.columns.length; k++) r.append(el("div", { class: "cell" }));
      this.spacer.append(r);
      this.pool.push(r);
    }
    for (let k = 0; k < this.pool.length; k++) {
      const node = this.pool[k];
      const i = first + k;
      if (k >= count) {
        node.style.display = "none";
        continue;
      }
      node.style.display = "";
      node.style.transform = `translateY(${i * h}px)`;
      node.dataset.i = String(i);
      const r = this.row(i);
      node.classList.toggle("sel", this.selected.has(i));
      node.classList.toggle("cursor", i === this.cursor);
      if (!r) {
        node.classList.add("loading");
        this.fetchPage(Math.floor(i / PAGE));
        continue;
      }
      if (!this.pages.has(Math.floor(i / PAGE))) this.fetchPage(Math.floor(i / PAGE));
      node.classList.remove("loading");
      node.classList.toggle("hidden-attr", (r.attrs & 0x2) !== 0);
      const key = `${this.epoch}|${r.path}|${r.name}|${r.size}|${r.modified}`;
      if (node.dataset.key === key && !node.querySelector(".ph")) continue;
      node.dataset.key = key;
      const cells = node.children;
      this.columns.forEach((c, ci) => c.render(cells[ci] as HTMLElement, r));
    }
  }

  private queueIcon(key: string): void {
    this.iconQueue.add(key);
    if (this.iconTimer) return;
    this.iconTimer = window.setTimeout(async () => {
      this.iconTimer = 0;
      const keys = [...this.iconQueue].filter((k) => !iconCache.has(k));
      this.iconQueue.clear();
      if (!keys.length) return;
      keys.forEach((k) => iconCache.set(k, "")); // evita pedir de novo
      try {
        const got = await api.icons(keys);
        for (const [k, v] of Object.entries(got)) iconCache.set(k, v);
        this.pool.forEach((n) => delete n.dataset.key);
        this.schedule();
      } catch {
        /* sem ícone, segue com o marcador */
      }
    }, 30);
  }

  // ------------------------------------------------------------ seleção
  private indexAt(e: MouseEvent): number {
    const row = (e.target as HTMLElement).closest<HTMLElement>(".row");
    return row?.dataset.i ? Number(row.dataset.i) : -1;
  }

  selectOnly(i: number): void {
    this.selected = new Set([i]);
    this.cursor = this.anchor = i;
    this.render();
    this.onSelectionChange();
  }

  selectAll(): void {
    this.selected = new Set(Array.from({ length: Math.min(this.total, 1_000_000) }, (_, i) => i));
    this.render();
    this.onSelectionChange();
  }

  private onMouseDown(e: MouseEvent): void {
    const i = this.indexAt(e);
    if (i < 0) return;
    this.viewport.focus({ preventScroll: true });
    if (e.button !== 0) return;
    if (e.shiftKey && this.anchor >= 0) {
      const [a, b] = [Math.min(this.anchor, i), Math.max(this.anchor, i)];
      if (!e.ctrlKey) this.selected.clear();
      for (let k = a; k <= b; k++) this.selected.add(k);
      this.cursor = i;
    } else if (e.ctrlKey) {
      if (this.selected.has(i)) this.selected.delete(i);
      else this.selected.add(i);
      this.cursor = this.anchor = i;
    } else if (!this.selected.has(i)) {
      this.selectOnly(i);
    } else {
      this.cursor = i;
    }
    this.render();
    this.onSelectionChange();
    // Arrastar para fora (Explorer, e-mail, etc.)
    const sx = e.clientX, sy = e.clientY;
    const move = (ev: MouseEvent) => {
      if (Math.abs(ev.clientX - sx) + Math.abs(ev.clientY - sy) > 6) {
        cleanup();
        this.onDragOut([...this.selected].sort((a, b) => a - b));
      }
    };
    const cleanup = () => {
      removeEventListener("mousemove", move);
      removeEventListener("mouseup", up);
    };
    const up = () => {
      cleanup();
      if (!e.shiftKey && !e.ctrlKey && this.selected.size > 1 && this.selected.has(i)) this.selectOnly(i);
    };
    addEventListener("mousemove", move);
    addEventListener("mouseup", up);
  }

  /** Move o cursor (setas, PgUp/PgDn, Home/End); `extend` = Shift. */
  move(delta: number | "home" | "end", extend: boolean): void {
    if (!this.total) return;
    const page = Math.max(1, Math.floor(this.viewport.clientHeight / this.rowH()) - 1);
    let n = delta === "home" ? 0 : delta === "end" ? this.total - 1 : this.cursor + delta * (Math.abs(delta) === 1 ? 1 : page);
    n = Math.max(0, Math.min(this.total - 1, n));
    if (extend) {
      if (this.anchor < 0) this.anchor = this.cursor;
      this.selected.clear();
      const [a, b] = [Math.min(this.anchor, n), Math.max(this.anchor, n)];
      for (let k = a; k <= b; k++) this.selected.add(k);
      this.cursor = n;
    } else {
      this.selected = new Set([n]);
      this.cursor = this.anchor = n;
    }
    this.ensureVisible(n);
    this.render();
    this.onSelectionChange();
  }

  ensureVisible(i: number): void {
    const h = this.rowH();
    const top = i * h;
    if (top < this.viewport.scrollTop) this.viewport.scrollTop = top;
    else if (top + h > this.viewport.scrollTop + this.viewport.clientHeight) this.viewport.scrollTop = top + h - this.viewport.clientHeight;
  }

  selectedIndices(): number[] {
    return [...this.selected].sort((a, b) => a - b);
  }
}
