// Painel de detalhes: miniatura do Windows, metadados e prévia de texto.
import { api, fullPath, type Row } from "./api";
import { cachedIcon, iconKey } from "./results";
import { el, extOf, fmtDate, fmtSize } from "./ui";

const TEXT_EXT = new Set(
  "txt md log json jsonc yaml yml toml ini cfg conf csv tsv xml html htm css scss js mjs cjs ts tsx jsx rs py rb go java kt cs c h cpp hpp sh ps1 bat cmd sql lua php vue svelte env gitignore editorconfig dockerfile makefile".split(" "),
);
const ATTRS: [number, string][] = [
  [0x1, "Somente leitura"], [0x2, "Oculto"], [0x4, "Sistema"], [0x20, "Arquivo"],
  [0x400, "Ponto de nova análise"], [0x800, "Compactado"], [0x4000, "Criptografado"],
];

let token = 0;
let shownKey = "";

export type PreviewAction = "open" | "reveal" | "copy";

export function renderPreview(pane: HTMLElement, rows: Row[], onAction: (a: PreviewAction, row: Row) => void): void {
  // O polling refaz a busca a cada mudança do índice e dispara onSelectionChange;
  // sem esta checagem o painel inteiro era recriado (e piscava) mesmo com o mesmo item.
  const key = rows.length === 1
    ? `${fullPath(rows[0])}|${rows[0].size}|${rows[0].modified}|${rows[0].created}|${rows[0].attrs}`
    : `n${rows.length}|${rows.filter((r) => !r.is_dir).length}|${rows.reduce((s, r) => s + (r.is_dir ? 0 : r.size), 0)}`;
  if (key === shownKey && pane.childElementCount) return;
  shownKey = key;
  const my = ++token;
  if (rows.length !== 1) {
    pane.replaceChildren(
      el("div", { class: "placeholder" }, rows.length ? `${rows.length.toLocaleString("pt-BR")} itens selecionados` : "Selecione um item para ver os detalhes"),
    );
    if (rows.length > 1) {
      const files = rows.filter((r) => !r.is_dir);
      const total = files.reduce((s, r) => s + r.size, 0);
      pane.append(el("div", { class: "placeholder" }, `${files.length} arquivos · ${fmtSize(total)}`));
    }
    return;
  }
  const r = rows[0];
  const path = fullPath(r);
  const icon = cachedIcon(iconKey(r));
  const thumb = el("div", { class: "thumb" }, icon ? el("img", { src: icon, alt: "", width: 64, height: 64 }) : "");
  const btn = (label: string, a: PreviewAction, primary = false) => {
    const b = el("button", { class: `btn small ${primary ? "primary" : ""}`, textContent: label });
    b.onclick = () => onAction(a, r);
    return b;
  };
  const attrs = ATTRS.filter(([m]) => r.attrs & m).map(([, n]) => n).join(", ");
  const dl = el("dl", {},
    el("dt", {}, "Tipo"), el("dd", {}, r.is_dir ? "Pasta" : extOf(r.name) ? `Arquivo ${extOf(r.name).toUpperCase()}` : "Arquivo"),
    ...(r.is_dir ? [] : [el("dt", {}, "Tamanho"), el("dd", { class: "data" }, `${fmtSize(r.size)} (${r.size.toLocaleString("pt-BR")} bytes)`)]),
    el("dt", {}, "Pasta"), el("dd", {}, r.path),
    el("dt", {}, "Modificado"), el("dd", { class: "data" }, fmtDate(r.modified) || "—"),
    el("dt", {}, "Criado"), el("dd", { class: "data" }, fmtDate(r.created) || "—"),
    ...(attrs ? [el("dt", {}, "Atributos"), el("dd", {}, attrs)] : []),
  );
  pane.replaceChildren(
    thumb,
    el("h3", {}, r.name),
    el("div", { class: "row-actions" }, btn("Abrir", "open", true), btn("Mostrar pasta", "reveal"), btn("Copiar caminho", "copy")),
    dl,
  );
  // Carrega miniatura e texto sem travar a navegação pela lista.
  setTimeout(async () => {
    if (my !== token) return;
    const src = await api.thumbnail(path, 256).catch(() => null);
    if (my !== token) return;
    if (src) thumb.replaceChildren(el("img", { src, alt: "" }));
    if (!r.is_dir && r.size < 8 << 20 && (TEXT_EXT.has(extOf(r.name)) || !extOf(r.name))) {
      const text = await api.textPreview(path).catch(() => null);
      if (my === token && text) pane.append(el("pre", {}, text.slice(0, 20000)));
    }
  }, 90);
}
