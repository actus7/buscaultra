// Ponto de entrada da interface: liga busca, filtros, lista, painel, menus e atalhos.
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { startDrag } from "@crabnebula/tauri-plugin-drag";
import { api, errorText, fullPath, type Row, type SearchOptions, type SearchParams, type StatusResponse } from "./api";
import { openHelp } from "./help";
import { applyTheme, favorites, history, prefs, savePrefs } from "./prefs";
import { toContentQuery } from "./content";
import { renderPreview, type PreviewAction } from "./preview";
import { Results } from "./results";
import { openSettings } from "./settings";
import { closeMenu, confirmDialog, el, fmtCount, fmtSize, openMenu, promptDialog, toast, type MenuItem } from "./ui";

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
const input = $<HTMLInputElement>("q");
const searchbox = $("searchbox");
const viewport = $("viewport");
const previewPane = $("preview");
const emptyEl = $("empty");
const banner = $("banner");
const dateSel = $<HTMLSelectElement>("f-date");
const sizeSel = $<HTMLSelectElement>("f-size");
const win = getCurrentWindow();

const CHIPS: [string, string, string][] = [
  ["", "Tudo", "#8a8a99"],
  ["pasta:", "Pastas", "#ffc857"],
  ["doc:", "Documentos", "#4ea8ff"],
  ["pic:", "Imagens", "#3ddc97"],
  ["audio:", "Áudio", "#ff7ab6"],
  ["video:", "Vídeo", "#b388ff"],
  ["zip:", "Compactados", "#ff9f43"],
  ["exe:", "Executáveis", "#ff6b7a"],
];
let chip = "";

const results = new Results(viewport, $("spacer"), $("thead"));
let lastStatus: StatusResponse | null = null;
let serviceDown = false;
let searchSeq = 0;
let running = false;
let rerun: boolean | null = null; // null = nada pendente; boolean = "keep"
let lastGen = 0;
let lastElapsed = 0;
let lastRefresh = 0;
let historyTimer = 0;

applyTheme();
matchMedia("(prefers-color-scheme: dark)").addEventListener("change", applyTheme);

// ------------------------------------------------------------ montagem da consulta
/** Título e texto do estado vazio no modo "dentro do arquivo" (null = mensagem padrão). */
let emptyHint: [string, string] | null = null;

function canSearchContent(): boolean {
  const query = toContentQuery(input.value);
  // Com o índice de conteúdo pronto, não precisa restringir onde procurar.
  return !!query.query && (!!lastStatus?.content?.ready || query.hasFilter || !!chip || !!dateSel.value || !!sizeSel.value);
}

function params(offset = 0, count = 200): SearchParams {
  const options = { ...prefs.options };
  const filter_query = [chip, dateSel.value, sizeSel.value].filter(Boolean).join(" ") || undefined;
  if (prefs.searchContent) {
    const query = toContentQuery(input.value).query;
    // No modo conteúdo só "Aa" vale: as outras opções se referem ao nome.
    return { query, filter_query, options: { ...options, whole_word: false, match_path: false, regex: false }, sort: prefs.sort, descending: prefs.descending, offset, count };
  }
  return {
    query: input.value,
    filter_query,
    options, sort: prefs.sort, descending: prefs.descending, offset, count,
  };
}

async function runSearch(keep = false): Promise<void> {
  const seq = keep ? searchSeq : ++searchSeq;
  const p = params();
  const historyQuery = input.value;
  if (!keep) {
    window.clearTimeout(historyTimer);
    searchbox.classList.remove("error");
    searchbox.title = "";
    results.setResult(p, null, false);
  }
  emptyHint = null;
  if (prefs.searchContent && !canSearchContent()) {
    const cq = toContentQuery(input.value);
    rerun = null;
    emptyHint = cq.query
      ? ["Restrinja onde procurar", "Para buscar dentro dos arquivos, escolha um tipo (ex.: Documentos), uma data ou digite um filtro junto do texto, como ext:txt ou C:\\projetos. Quando o índice de conteúdo terminar, isso deixa de ser necessário."]
      : ["Buscar dentro dos arquivos", "Digite o texto que os arquivos devem conter. Funciona com arquivos de texto, como código, TXT, Markdown, JSON, CSV e logs."];
    $("st-count").textContent = "—";
    $("st-time").textContent = "";
    updateEmpty();
    return;
  }
  if (prefs.searchContent && !keep) {
    emptyHint = ["Buscando dentro dos arquivos…", "Lendo o conteúdo dos arquivos que passam pelos filtros. Pode levar alguns segundos."];
    $("st-count").textContent = "Buscando dentro dos arquivos…";
    $("st-time").textContent = "";
    updateEmpty();
  }
  if (running) {
    rerun = rerun === null ? keep : rerun && keep;
    return;
  }
  running = true;
  try {
    const res = await api.search(p);
    if (seq !== searchSeq) return;
    serviceDown = false;
    searchbox.classList.remove("error");
    searchbox.title = "";
    lastGen = res.generation;
    lastElapsed = res.elapsed_ms;
    lastRefresh = performance.now();
    emptyHint = null;
    results.setResult(p, res, keep);
    $("st-count").textContent = `${fmtCount(res.total)} ${res.total === 1 ? "objeto" : "objetos"}`;
    $("st-time").textContent = `${res.elapsed_ms < 1 ? "<1" : Math.round(res.elapsed_ms)} ms`;
    updateEmpty();
    if (!keep) {
      window.clearTimeout(historyTimer);
      historyTimer = window.setTimeout(() => history.push(historyQuery), 1500);
    }
  } catch (e) {
    if (seq !== searchSeq) return;
    const msg = errorText(e);
    if (msg === "service_unavailable") {
      serviceDown = true;
      results.setResult(p, null, false);
      updateEmpty();
    } else if (msg === "search_index_changed") {
      const description = "O índice mudou durante a busca. Tente novamente.";
      results.setResult(p, null, false);
      emptyHint = ["Índice em atualização", description];
      $("st-count").textContent = description;
      $("st-time").textContent = "";
      updateEmpty();
    } else {
      searchbox.classList.add("error");
      searchbox.title = msg;
      emptyHint = ["Consulta inválida", msg];
      $("st-count").textContent = msg;
      $("st-time").textContent = "";
      updateEmpty();
    }
  } finally {
    running = false;
    if (rerun !== null) {
      const k = rerun;
      rerun = null;
      runSearch(k);
    }
  }
}

results.onSnapshotExpired = () => { void runSearch(true); };
results.onPageError = (message) => toast(message, "error");

function updateEmpty(): void {
  emptyEl.classList.toggle("hidden", results.total > 0 && !serviceDown);
  if (serviceDown) {
    const btn = el("button", { class: "btn primary", textContent: "Instalar / iniciar serviço" });
    btn.onclick = async () => {
      try {
        await api.installService();
        toast("Confirme a permissão de administrador. O índice será criado em seguida.");
        setTimeout(pollStatus, 3000);
      } catch (e) {
        toast(errorText(e), "error");
      }
    };
    emptyEl.replaceChildren(
      el("div", { class: "big" }, "⚡"),
      el("h2", {}, "O serviço de indexação não está rodando"),
      el("p", {}, "O BuscaUltra usa um serviço do Windows para ler a MFT e manter o índice em tempo real. Ele precisa de permissão de administrador uma única vez."),
      btn,
    );
  } else if (results.total === 0 && emptyHint) {
    emptyEl.replaceChildren(el("h2", {}, emptyHint[0]), el("p", {}, emptyHint[1]));
  } else if (results.total === 0) {
    const scanning = lastStatus?.volumes.some((v) => v.state === "scanning");
    emptyEl.replaceChildren(
      el("h2", {}, scanning ? "Indexando…" : "Nada encontrado"),
      el("p", {}, scanning ? "Os resultados aparecem assim que as unidades terminarem de ser lidas." : "Tente menos palavras, remova filtros ou use curingas como *.pdf. Pressione F1 para ver a sintaxe."),
    );
  }
}

// ------------------------------------------------------------ status do serviço
let polling = false;
async function pollStatus(): Promise<void> {
  if (polling) return;
  polling = true;
  try {
    const s = await api.status();
    const wasDown = serviceDown;
    serviceDown = false;
    lastStatus = s;
    renderStatus(s);
    const visible = document.visibilityState === "visible";
    const minGap = Math.max(1500, lastElapsed * 6);
    if (wasDown || (visible && !prefs.searchContent && s.generation !== lastGen && performance.now() - lastRefresh > minGap && !document.querySelector(".overlay, #menu:not(.hidden)"))) {
      runSearch(!wasDown);
    }
  } catch (e) {
    if (errorText(e) === "service_unavailable" && !serviceDown) {
      serviceDown = true;
      results.setResult(params(), null, false);
      updateEmpty();
      $("st-volumes").replaceChildren(el("span", { class: "vol error" }, el("i"), "serviço parado"));
    }
  } finally {
    polling = false;
  }
}

function contentChip(s: StatusResponse): HTMLElement[] {
  const c = s.content;
  if (!c) return [];
  const size = `${(c.bytes_on_disk / 1e6).toFixed(0)} MB`;
  const title = c.ready
    ? `Conteúdo indexado: ${fmtCount(c.indexed)} arquivos (${size})`
    : `Indexando conteúdo: ${fmtCount(c.indexed)} prontos, ${fmtCount(c.pending)} na fila (${size}). Até terminar, a busca por conteúdo pede um filtro.`;
  return [el("span", { class: `vol ${c.ready ? "ready" : "scanning"}`, title }, el("i"), c.ready ? "conteúdo" : `conteúdo ${fmtCount(c.pending)}`)];
}

function renderStatus(s: StatusResponse): void {
  $("st-volumes").replaceChildren(
    ...s.volumes.map((v) => {
      const name = /^[A-Z]:$/.test(v.root) ? v.root : v.root.split("\\").pop() || v.root;
      const title = `${v.root} ${v.label} · ${v.filesystem} · ${v.method === "mft" ? "MFT/USN" : "varredura"} · ${fmtCount(v.entries)} itens${v.error ? ` · ${v.error}` : ""}`;
      return el("span", { class: `vol ${v.state}`, title }, el("i"), name);
    }),
    ...contentChip(s),
  );
  const scanning = s.volumes.filter((v) => v.state === "scanning");
  if (scanning.length) {
    banner.className = "banner";
    banner.replaceChildren(el("div", { class: "progress" }), el("span", {}, `Indexando ${scanning.map((v) => v.root).join(", ")}…`), el("span", { class: "grow" }));
  } else if (!s.elevated && s.volumes.length) {
    banner.className = "banner warn";
    const btn = el("button", { class: "btn small", textContent: "Corrigir" });
    btn.onclick = () => api.installService().catch((e) => toast(errorText(e), "error"));
    banner.replaceChildren(el("span", { class: "grow" }, "Serviço sem privilégio de administrador: usando varredura lenta em vez da MFT."), btn);
  } else {
    banner.className = "banner hidden";
  }
  if (!results.total) updateEmpty();
}

// ------------------------------------------------------------ seleção / ações
async function selectedRows(limit = 100_000): Promise<Row[]> {
  return results.rows(results.selectedIndices().slice(0, limit));
}

let previewTimer = 0;
let previewVersion = 0;
results.onSelectionChange = () => {
  const version = ++previewVersion;
  window.clearTimeout(previewTimer);
  const n = results.selected.size;
  $("st-sel").textContent = n > 1 ? `${fmtCount(n)} selecionados` : "";
  if (!prefs.showPreview) return;
  if (n === 1) {
    const [index] = results.selected;
    const row = results.row(index);
    renderPreview(previewPane, row ? [row] : [], previewAction);
    if (row) return;
  } else {
    renderPreview(previewPane, [], previewAction);
  }
  if (n === 0 || n > 5000) return;
  previewTimer = window.setTimeout(async () => {
    const rows = await selectedRows();
    if (version !== previewVersion || !prefs.showPreview) return;
    renderPreview(previewPane, rows, previewAction);
    if (n > 1 && rows.length === n) {
      const files = rows.filter((r) => !r.is_dir);
      $("st-sel").textContent = `${fmtCount(n)} selecionados · ${fmtSize(files.reduce((s, r) => s + r.size, 0))}`;
    }
  }, 60);
};

async function previewAction(a: PreviewAction, row: Row): Promise<void> {
  const path = fullPath(row);
  try {
    if (a === "copy") {
      await navigator.clipboard.writeText(path);
      toast(`Copiado: ${path}`);
    } else {
      await api.fileAction(a, path);
    }
  } catch (e) {
    toast(errorText(e), "error");
  }
}

async function openSelected(reveal: boolean): Promise<void> {
  if (results.selected.size > 20) {
    toast(`Selecione no máximo 20 itens para abrir (${results.selected.size} selecionados).`, "error");
    return;
  }
  const rows = await selectedRows(20);
  if (rows.length > 10 && !(await confirmDialog("Abrir vários itens", `Abrir ${rows.length} itens?`, "Abrir"))) return;
  for (const r of rows) {
    await api.fileAction(reveal ? "reveal" : "open", fullPath(r)).catch((e) => toast(errorText(e), "error"));
  }
}

async function copyText(kind: "path" | "name" | "folder"): Promise<void> {
  const rows = await selectedRows();
  if (!rows.length) return;
  const text = rows.map((r) => (kind === "path" ? fullPath(r) : kind === "name" ? r.name : r.path)).join("\r\n");
  try {
    await navigator.clipboard.writeText(text);
    toast(rows.length > 1 ? `${rows.length} ${kind === "name" ? "nomes copiados" : "caminhos copiados"}` : `Copiado: ${text}`);
  } catch (e) {
    toast(errorText(e), "error");
  }
}

async function copyFiles(cut: boolean): Promise<void> {
  if (results.selected.size > 10_000) {
    toast("Selecione no máximo 10.000 itens para copiar ou recortar.", "error");
    return;
  }
  const rows = await selectedRows(10_000);
  if (!rows.length) return;
  try {
    await api.copyFiles(rows.map(fullPath), cut);
    toast(`${rows.length} ${rows.length === 1 ? "item" : "itens"} ${cut ? "recortado(s)" : "copiado(s)"} — cole no Explorer`);
  } catch (e) {
    toast(errorText(e), "error");
  }
}

async function deleteSelected(permanent: boolean): Promise<void> {
  if (results.selected.size > 10_000) {
    toast("Selecione até 10.000 itens para excluir por vez.", "error");
    return;
  }
  const rows = await selectedRows(10_000);
  if (!rows.length) return;
  const what = rows.length === 1 ? `"${rows[0].name}"` : `${rows.length} itens`;
  const ok = await confirmDialog(
    permanent ? "Excluir permanentemente" : "Mover para a Lixeira",
    permanent ? `Excluir ${what} para sempre? Isso não pode ser desfeito.` : `Mover ${what} para a Lixeira?`,
    permanent ? "Excluir" : "Mover para a Lixeira",
    true,
  );
  if (!ok) return;
  try {
    const deleted = await api.deletePaths(rows.map(fullPath), permanent);
    if (deleted) toast(permanent ? "Excluído" : "Movido para a Lixeira");
    setTimeout(() => runSearch(true), 700);
  } catch (e) {
    toast(errorText(e), "error");
  }
}

async function renameSelected(): Promise<void> {
  if (results.selected.size !== 1) return;
  const [r] = await selectedRows(1);
  if (!r) return;
  const dot = r.is_dir ? -1 : r.name.lastIndexOf(".");
  const name = await promptDialog("Renomear", r.name, "Renomear", dot > 0 ? dot : undefined);
  if (!name || name === r.name) return;
  try {
    await api.renamePath(fullPath(r), name);
    toast("Renomeado");
    setTimeout(() => runSearch(true), 700);
  } catch (e) {
    toast(errorText(e), "error");
  }
}

async function single(action: "open_with" | "terminal" | "admin" | "properties"): Promise<void> {
  if (results.selected.size !== 1) return;
  const [r] = await selectedRows(1);
  if (!r) return;
  const target = action === "terminal" ? (r.is_dir ? fullPath(r) : r.path) : fullPath(r);
  api.fileAction(action, target).catch((e) => toast(errorText(e), "error"));
}

function searchIn(folder: string): void {
  setExternalQuery(`"${folder.replace(/\\$/, "")}\\" `);
  input.focus();
}

results.onOpen = (index, e) => {
  const row = results.row(index);
  if (row) void api.fileAction(e.ctrlKey ? "reveal" : "open", fullPath(row)).catch((err) => toast(errorText(err), "error"));
};
results.onSortChange = () => runSearch(true);
results.onDragOut = async (indices) => {
  const rows = await results.rows(indices.slice(0, 2000));
  if (!rows.length) return;
  try {
    await startDrag({ item: rows.map(fullPath), icon: await api.dragIcon() });
  } catch (e) {
    toast(errorText(e), "error");
  }
};

results.onContextMenu = async (x, y) => {
  const version = previewVersion;
  const rows = await selectedRows(2);
  if (version !== previewVersion) return;
  const r = rows[0];
  if (!r) return;
  const one = results.selected.size === 1;
  const ext = r.name.split(".").pop()?.toLowerCase() ?? "";
  const runnable = !r.is_dir && ["exe", "bat", "cmd", "msi", "ps1", "com"].includes(ext);
  const items: MenuItem[] = [
    { label: "Abrir", kbd: "Enter", action: () => openSelected(false) },
    ...(one && !r.is_dir ? [{ label: "Abrir com…", action: () => single("open_with") }] : []),
    ...(one && runnable ? [{ label: "Executar como administrador", action: () => single("admin") }] : []),
    { label: "Mostrar na pasta", kbd: "Ctrl+Enter", action: () => openSelected(true) },
    ...(one ? [{ label: "Abrir terminal aqui", action: () => single("terminal") }] : []),
    { sep: true },
    { label: "Copiar", kbd: "Ctrl+C", action: () => copyFiles(false) },
    { label: "Recortar", kbd: "Ctrl+X", action: () => copyFiles(true) },
    { label: "Copiar caminho completo", kbd: "Ctrl+Shift+C", action: () => copyText("path") },
    { label: "Copiar nome", action: () => copyText("name") },
    { label: "Copiar caminho da pasta", action: () => copyText("folder") },
    { sep: true },
    ...(one ? [{ label: r.is_dir ? "Buscar dentro desta pasta" : "Buscar na mesma pasta", action: () => searchIn(r.is_dir ? fullPath(r) : r.path) }] : []),
    ...(one ? [{ label: "Renomear", kbd: "F2", action: renameSelected }] : []),
    { label: "Excluir", kbd: "Del", danger: true, action: () => deleteSelected(false) },
    { sep: true },
    ...(one ? [{ label: "Propriedades", kbd: "Alt+Enter", action: () => single("properties") }] : []),
  ];
  openMenu(items, x, y);
};

// ------------------------------------------------------------ busca: entrada e filtros
function onInput(): void {
  searchbox.classList.toggle("has-text", input.value.length > 0);
  runSearch(false);
}
input.addEventListener("input", onInput);

$("clear").onclick = () => {
  input.value = "";
  onInput();
  input.focus();
};

function renderChips(): void {
  $("chips").replaceChildren(
    ...CHIPS.map(([q, label, color]) => {
      const b = el("button", { class: `chip ${chip === q ? "on" : ""}` }, el("span", { class: "dot" }), label);
      b.style.setProperty("--c", color);
      b.onclick = () => {
        chip = q;
        renderChips();
        runSearch(false);
      };
      return b;
    }),
  );
}
renderChips();

for (const s of [dateSel, sizeSel]) {
  s.onchange = () => {
    s.parentElement!.classList.toggle("on", !!s.value);
    runSearch(false);
  };
}

function renderToggles(): void {
  document.querySelectorAll<HTMLButtonElement>(".toggle").forEach((b) => {
    b.classList.toggle("on", prefs.options[b.dataset.opt as keyof SearchOptions]);
  });
}
// Botão "Conteúdo": procura o texto digitado dentro dos arquivos.
const contentBtn = $("opt-content");
function renderContentMode(): void {
  contentBtn.classList.toggle("on", prefs.searchContent);
  contentBtn.setAttribute("aria-pressed", String(prefs.searchContent));
  searchbox.classList.toggle("content-mode", prefs.searchContent);
  input.placeholder = prefs.searchContent
    ? "Texto dentro dos arquivos…   ex.: senha ext:txt   ou   TODO C:\\projetos"
    : "Buscar arquivos e pastas…   ex.: relatorio *.pdf dm:hoje";
}
function toggleContentMode(): void {
  prefs.searchContent = !prefs.searchContent;
  savePrefs();
  renderContentMode();
  runSearch(false);
  input.focus();
}
contentBtn.onclick = toggleContentMode;
renderContentMode();

function toggleOption(opt: keyof SearchOptions): void {
  prefs.options = { ...prefs.options, [opt]: !prefs.options[opt] };
  savePrefs();
  renderToggles();
  runSearch(false);
}
document.querySelectorAll<HTMLButtonElement>(".toggle").forEach((b) => {
  b.onclick = () => toggleOption(b.dataset.opt as keyof SearchOptions);
});
renderToggles();

// ------------------------------------------------------------ barra de ações
function setPreview(on: boolean): void {
  prefs.showPreview = on;
  savePrefs();
  previewPane.classList.toggle("hidden", !on);
  splitter.classList.toggle("hidden", !on);
  $("btn-preview").classList.toggle("on", on);
  results.schedule();
  if (on) results.onSelectionChange();
}
// Arrastar a divisória: o CSS limita a largura (clamp), aqui só guardamos o valor pedido.
const splitter = $("splitter");
previewPane.style.setProperty("--preview-w", `${prefs.previewWidth}px`);
splitter.onpointerdown = (e) => {
  e.preventDefault();
  splitter.setPointerCapture(e.pointerId);
  const startX = e.clientX, startW = previewPane.getBoundingClientRect().width;
  splitter.onpointermove = (ev) => {
    prefs.previewWidth = Math.round(Math.min(Math.max(startW + startX - ev.clientX, 300), 640));
    previewPane.style.setProperty("--preview-w", `${prefs.previewWidth}px`);
    results.schedule();
  };
  splitter.onpointerup = () => {
    splitter.onpointermove = splitter.onpointerup = null;
    savePrefs();
  };
};
setPreview(prefs.showPreview);
$("btn-preview").onclick = () => setPreview(!prefs.showPreview);

$("btn-help").onclick = () => openHelp($("popover"), $("btn-help"), (q) => {
  input.value = input.value.trim() ? `${input.value.trim()} ${q}` : q;
  onInput();
  input.focus();
});

const exportResults = async () => {
  if (prefs.searchContent && !canSearchContent()) {
    toast("Informe um texto e um filtro para exportar a busca por conteúdo.", "error");
    return;
  }
  try {
    const path = await api.exportResults(params(0, 0));
    if (path) toast(`Exportado para ${path}`);
  } catch (e) {
    toast(errorText(e), "error");
  }
};
$("btn-export").onclick = exportResults;

let settingsOpen = false;
const settings = async () => {
  if (settingsOpen) return;
  settingsOpen = true;
  try {
    await openSettings(() => {
      results.buildColumns();
      runSearch(true);
      pollStatus();
    });
  } finally {
    settingsOpen = false;
  }
};
$("btn-settings").onclick = () => settings();

async function saveFavorite(): Promise<void> {
  const q = [input.value.trim(), chip, dateSel.value, sizeSel.value].filter(Boolean).join(" ");
  if (!q) {
    toast("Digite uma busca para salvar");
    return;
  }
  const name = await promptDialog("Salvar busca nos favoritos", input.value.trim() || q, "Salvar");
  if (!name) return;
  favorites.add({ name, query: input.value, chip, date: dateSel.value, size: sizeSel.value, searchContent: prefs.searchContent });
  toast("Busca salva nos favoritos");
}

function applySaved(f: { query: string; chip?: string; date?: string; size?: string; searchContent?: boolean }): void {
  if (f.searchContent !== undefined) {
    prefs.searchContent = f.searchContent;
    renderContentMode();
  }
  input.value = f.query;
  chip = f.chip ?? "";
  dateSel.value = f.date ?? "";
  sizeSel.value = f.size ?? "";
  for (const s of [dateSel, sizeSel]) s.parentElement!.classList.toggle("on", !!s.value);
  renderChips();
  onInput();
  input.focus();
}

$("btn-fav").onclick = () => {
  const r = $("btn-fav").getBoundingClientRect();
  const favs = favorites.list();
  const hist = history.list();
  const items: MenuItem[] = [
    { label: "★ Salvar busca atual", kbd: "Ctrl+D", action: saveFavorite },
    { header: "Favoritos" },
    ...(favs.length ? favs.map((f) => ({ label: f.name, action: () => applySaved(f), remove: () => favorites.remove(f.name) })) : [{ note: "Nenhum favorito ainda" }]),
    { header: "Recentes" },
    ...(hist.length ? hist.map((h) => ({ label: h, action: () => applySaved({ query: h }) })) : [{ note: "Sem buscas recentes" }]),
    ...(hist.length ? [{ sep: true }, { label: "Limpar recentes", action: () => history.clear() }] : []),
  ];
  openMenu(items, r.right - 260, r.bottom + 6);
};

// ------------------------------------------------------------ teclado
input.addEventListener("keydown", (e) => {
  if (e.isComposing) return;
  if (e.key === "ArrowDown" || e.key === "PageDown") {
    e.preventDefault();
    viewport.focus();
    if (results.total) results.move(e.key === "ArrowDown" ? (results.cursor < 0 ? 1 : 0) : 2, false);
  } else if (e.key === "Enter") {
    e.preventDefault();
    if (!results.total && !running) {
      void runSearch();
      return;
    }
    if (results.total) {
      if (results.cursor < 0) results.selectOnly(0);
      openSelected(e.ctrlKey);
    }
  } else if (e.key === "Escape") {
    e.preventDefault();
    if (input.value) {
      input.value = "";
      onInput();
    } else if (prefs.escHides) {
      win.hide();
    }
  }
});

viewport.addEventListener("keydown", (e) => {
  const k = e.key;
  const handled = () => {
    e.preventDefault();
    e.stopPropagation();
  };
  if (k === "ArrowDown") (handled(), results.move(1, e.shiftKey));
  else if (k === "ArrowUp") {
    handled();
    if (results.cursor <= 0 && !e.shiftKey) input.focus();
    else results.move(-1, e.shiftKey);
  } else if (k === "PageDown") (handled(), results.move(2, e.shiftKey));
  else if (k === "PageUp") (handled(), results.move(-2, e.shiftKey));
  else if (k === "Home") (handled(), results.move("home", e.shiftKey));
  else if (k === "End") (handled(), results.move("end", e.shiftKey));
  else if (k === "Enter" && e.altKey) (handled(), single("properties"));
  else if (k === "Enter") (handled(), openSelected(e.ctrlKey));
  else if (k === "Delete") (handled(), deleteSelected(e.shiftKey));
  else if (k === "F2") (handled(), renameSelected());
  else if (e.ctrlKey && e.shiftKey && k.toLowerCase() === "c") (handled(), copyText("path"));
  else if (e.ctrlKey && k.toLowerCase() === "c") (handled(), copyFiles(false));
  else if (e.ctrlKey && k.toLowerCase() === "x") (handled(), copyFiles(true));
  else if (e.ctrlKey && k.toLowerCase() === "a") (handled(), results.selectAll());
  else if (k === "ContextMenu" || (e.shiftKey && k === "F10")) {
    handled();
    const row = viewport.querySelector<HTMLElement>(".row.cursor") ?? viewport;
    const rr = row.getBoundingClientRect();
    results.onContextMenu(rr.left + 40, rr.top + rr.height);
  } else if (k === "Escape") (handled(), input.focus());
  else if (k.length === 1 && !e.ctrlKey && !e.altKey && !e.metaKey) {
    // Digitar com a lista focada continua a busca, como no Everything.
    input.focus();
  }
});

document.addEventListener("keydown", (e) => {
  if (document.querySelector(".overlay")) return;
  const k = e.key.toLowerCase();
  if ((e.ctrlKey && (k === "f" || k === "l")) || k === "f3") {
    e.preventDefault();
    input.focus();
    input.select();
  } else if (e.ctrlKey && k === ",") {
    e.preventDefault();
    settings();
  } else if (e.ctrlKey && k === "d") {
    e.preventDefault();
    saveFavorite();
  } else if (e.ctrlKey && k === "e") {
    e.preventDefault();
    exportResults();
  } else if (e.ctrlKey && k === "q") {
    e.preventDefault();
    api.quit();
  } else if (k === "f5") {
    e.preventDefault();
    runSearch(true);
  } else if (k === "f1") {
    e.preventDefault();
    $("btn-help").click();
  } else if (e.altKey && k === "t") {
    e.preventDefault();
    toggleContentMode();
  } else if (e.altKey && k === "p") {
    e.preventDefault();
    setPreview(!prefs.showPreview);
  } else if (e.altKey && ["c", "w", "u", "r"].includes(k)) {
    e.preventDefault();
    toggleOption(({ c: "match_case", w: "whole_word", u: "match_path", r: "regex" } as const)[k as "c" | "w" | "u" | "r"]);
  }
});

// Sem menu de contexto do navegador fora da lista/campos.
document.addEventListener("contextmenu", (e) => {
  if (!(e.target as HTMLElement).closest("input, textarea, pre, .preview dd, .preview h3")) e.preventDefault();
});
addEventListener("blur", closeMenu);

// ------------------------------------------------------------ eventos do backend
listen("app://focus-search", () => {
  input.focus();
  input.select();
});
function setExternalQuery(query: string): void {
  prefs.options = { ...prefs.options, regex: false };
  renderToggles();
  applySaved({ query, searchContent: false });
  input.setSelectionRange(input.value.length, input.value.length);
}
const queryListener = listen<string>("app://set-query", (e) => setExternalQuery(e.payload));
listen("app://open-settings", () => settings());
listen("app://close-requested", () => {
  if (prefs.closeToTray) win.hide();
  else api.quit();
});

// ------------------------------------------------------------ início
if (prefs.hotkey) api.setHotkey(prefs.hotkey).catch((e) => toast(`Atalho global: ${errorText(e)}`, "error"));
input.focus();
void queryListener.then(async () => {
  const initial = await api.takeInitialQuery();
  if (searchSeq !== 0) return;
  if (initial !== null) setExternalQuery(initial);
  else void runSearch(false);
}).catch(() => { if (searchSeq === 0) void runSearch(false); });
pollStatus();
setInterval(pollStatus, 1500);
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible") pollStatus();
});
