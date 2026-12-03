// Lista virtualizada de resultados: só as linhas visíveis existem no DOM e as
// páginas são buscadas no serviço sob demanda enquanto o usuário rola.
import { api, errorText, fullPath, type Row, type SearchParams, type SearchResponse, type SortField } from "./api";
import { prefs, savePrefs } from "./prefs";
import { el, extOf, fmtDate, fmtSize, highlight } from "./ui";

const PAGE = 200;
const OVERSCAN = 8;
// Limite conservador para o tamanho de elementos no WebView2.
const MAX_SCROLL_HEIGHT = 8_000_000;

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
  private inflight = new Map<number, Promise<void>>();
  private snapshot = "";
  private params: SearchParams | null = null;
  private epoch = 0;
  private selectionVersion = 0;
  private pool: HTMLElement[] = [];
  private iconQueue = new Set<string>();
  private iconTimer = 0;
  private raf = 0;
  private columns: Column[] = [];
  onSelectionChange: () => void = () => {};
  onOpen: (index: number, e: MouseEvent | KeyboardEvent) => void = () => {};
  onContextMenu: (x: number, y: number) => void = () => {};
  onSortChange: () => void = () => {};
  onSnapshotExpired: () => void = () => {};
  onPageError: (message: string) => void = () => {};
  onDragOut: (indices: number[]) => void = () => {};

  constructor(
    private viewport: HTMLElement,
    private spacer: HTMLElement,
    private thead: HTMLElement,
  ) {
    spacer.style.overflow = "clip";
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
      if (i < 0) return;
      if (!this.selected.has(i)) this.selectOnly(i);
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
        if (idx + 1 < this.columns.length) {
          const grip = el("div", { class: "grip" });
          grip.onmousedown = (e) => this.startResize(e, idx);
          th.append(grip);
        }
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
      const na = Math.max(5, Math.min(a + b - 5, a + delta));
      const nb = a + b - na;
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
  /** Instala um novo resultado. Em atualizações, conserva só seleções identificadas por caminho. */
  setResult(params: SearchParams, result: SearchResponse | null, keep: boolean): void {
    const total = result?.total ?? 0;
    const rows = result?.rows ?? [];
    const pathAt = (i: number) => {
      const row = this.row(i);
      return row && fullPath(row);
    };
    const selectedPaths = new Set<string>();
    if (keep) {
      for (const i of this.selected) {
        const path = pathAt(i);
        if (path !== undefined) selectedPaths.add(path);
      }
    }
    const cursorPath = keep ? pathAt(this.cursor) : undefined;
    const anchorPath = keep ? pathAt(this.anchor) : undefined;
    const cursorPage = Math.floor(this.cursor / PAGE);
    const epoch = ++this.epoch;
    const selectionVersion = this.selectionVersion;
    this.params = params;
    this.total = total;
    this.highlights = result?.highlights ?? [];
    this.snapshot = result?.snapshot ?? "";
    this.pages = new Map([[0, rows]]);
    this.inflight.clear();
    if (!keep) {
      this.selected.clear();
      this.cursor = total > 0 ? 0 : -1;
      this.anchor = this.cursor;
      if (this.cursor === 0) this.selected.add(0);
      this.viewport.scrollTop = 0;
    } else {
      this.selected.clear();
      this.cursor = this.anchor = -1;
      const restore = (page: number) => {
        this.pages.get(page)?.forEach((row, offset) => {
          const index = page * PAGE + offset;
          const path = fullPath(row);
          if (selectedPaths.has(path)) this.selected.add(index);
          if (path === cursorPath) this.cursor = index;
          if (path === anchorPath) this.anchor = index;
        });
      };
      restore(0);
      if (cursorPage > 0 && cursorPage * PAGE < total && cursorPath && this.cursor < 0) {
        void this.fetchPage(cursorPage).then(() => {
          if (epoch !== this.epoch || selectionVersion !== this.selectionVersion || !this.pages.has(cursorPage)) return;
          restore(cursorPage);
          this.render();
          this.onSelectionChange();
        });
      }
    }
    this.render();
    this.onSelectionChange();
  }

  rowH(): number {
    return parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--row-h")) || 30;
  }

  private scrollMetrics(height: number): { physicalHeight: number; scale: number } {
    const logicalHeight = this.total * height;
    const physicalHeight = Math.min(logicalHeight, MAX_SCROLL_HEIGHT);
    const viewport = this.viewport.clientHeight;
    const scale = logicalHeight > physicalHeight && physicalHeight > viewport
      ? (logicalHeight - viewport) / (physicalHeight - viewport)
      : 1;
    return { physicalHeight, scale };
  }

  row(i: number): Row | undefined {
    const p = Math.floor(i / PAGE);
    return this.pages.get(p)?.[i % PAGE];
  }

  /** Garante as linhas carregadas (para ações sobre seleções grandes). */
  async rows(indices: number[]): Promise<Row[]> {
    const need = new Set(indices.map((i) => Math.floor(i / PAGE)).filter((p) => !this.pages.has(p)));
    const epoch = this.epoch;
    for (const page of need) {
      await this.fetchPage(page);
      if (epoch !== this.epoch || !this.pages.has(page)) return [];
    }
    const rows = indices.map((i) => this.row(i)).filter((r): r is Row => !!r);
    return rows.length === indices.length ? rows : [];
  }

  private fetchPage(p: number): Promise<void> {
    if (this.pages.has(p)) return Promise.resolve();
    const pending = this.inflight.get(p);
    if (pending) return pending;
    if (!this.params || !this.snapshot) return Promise.resolve();
    const epoch = this.epoch;
    const request = api.search({ ...this.params, offset: p * PAGE, count: PAGE, snapshot: this.snapshot }).then((res) => {
      if (epoch !== this.epoch) return;
      this.pages.set(p, res.rows);
      this.schedule();
    }).catch((error) => {
      if (epoch !== this.epoch || !this.snapshot) return;
      const message = errorText(error);
      if (message === "search_snapshot_expired") {
        this.snapshot = "";
        this.onSnapshotExpired();
      } else {
        this.onPageError(message);
      }
    }).finally(() => {
      if (epoch === this.epoch) this.inflight.delete(p);
    });
    this.inflight.set(p, request);
    return request;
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
    const { physicalHeight, scale } = this.scrollMetrics(h);
    this.spacer.style.height = `${physicalHeight}px`;
    const physicalTop = this.viewport.scrollTop;
    const top = physicalTop * scale;
    const first = Math.max(0, Math.floor(top / h) - OVERSCAN);
    const last = Math.min(this.total - 1, Math.ceil((top + this.viewport.clientHeight) / h) + OVERSCAN);
    const count = Math.max(0, last - first + 1);
    while (this.pool.length < count) {
      const r = el("div", { class: "row", role: "row" });
      for (let k = 0; k < this.columns.length; k++) r.append(el("div", { class: "cell", role: "gridcell" }));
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
      node.style.transform = `translateY(${physicalTop + i * h - top}px)`;
      node.dataset.i = String(i);
      const r = this.row(i);
      node.classList.toggle("sel", this.selected.has(i));
      node.classList.toggle("cursor", i === this.cursor);
      node.setAttribute("aria-selected", String(this.selected.has(i)));
      node.setAttribute("aria-rowindex", String(i + 1));
      if (!r) {
        node.classList.add("loading");
        node.classList.remove("hidden-attr");
        delete node.dataset.key;
        for (const cell of node.children) {
          cell.textContent = "";
          cell.removeAttribute("title");
        }
        this.fetchPage(Math.floor(i / PAGE));
        continue;
      }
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
    return row?.dataset.i && !row.classList.contains("loading") ? Number(row.dataset.i) : -1;
  }

  selectOnly(i: number): void {
    if (i < 0 || i >= this.total) return;
    this.selectionVersion++;
    this.selected = new Set([i]);
    this.cursor = this.anchor = i;
    this.render();
    this.onSelectionChange();
  }

  selectAll(): void {
    this.selectionVersion++;
    this.selected = new Set(Array.from({ length: Math.min(this.total, 1_000_000) }, (_, i) => i));
    this.render();
    this.onSelectionChange();
  }

  private onMouseDown(e: MouseEvent): void {
    const i = this.indexAt(e);
    if (i < 0) return;
    this.viewport.focus({ preventScroll: true });
    if (e.button !== 0) return;
    this.selectionVersion++;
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
    this.selectionVersion++;
    const page = Math.max(1, Math.floor(this.viewport.clientHeight / this.rowH()) - 1);
    let n = delta === "home" ? 0 : delta === "end" ? this.total - 1 : this.cursor + delta * (Math.abs(delta) === 1 ? 1 : page);
    n = Math.max(0, Math.min(this.total - 1, n));
    if (extend) {
      if (this.anchor < 0) this.anchor = this.cursor < 0 ? n : this.cursor;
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
    const { scale } = this.scrollMetrics(h);
    const top = i * h;
    const current = this.viewport.scrollTop * scale;
    if (top < current) this.viewport.scrollTop = top / scale;
    else if (top + h > current + this.viewport.clientHeight) this.viewport.scrollTop = Math.ceil((top + h - this.viewport.clientHeight) / scale);
  }

  selectedIndices(): number[] {
    return [...this.selected].sort((a, b) => a - b);
  }
}
