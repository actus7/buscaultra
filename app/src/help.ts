// Cartão de ajuda com a sintaxe de busca. Clicar num exemplo o aplica.
import { el } from "./ui";

const SECTIONS: [string, [string, string][]][] = [
  ["Básico", [
    ["relatorio final", "nomes com as duas palavras (E)"],
    ["foto | imagem", "uma OU outra"],
    ["!temp", "sem a palavra (NÃO)"],
    ["<jpg | png> praia", "agrupamento com < >"],
    ["\"nota fiscal\"", "texto exato com espaço"],
  ]],
  ["Curingas e caminho", [
    ["*.pdf", "nome inteiro casando com curinga"],
    ["relat??.docx", "? = um caractere"],
    ["C:\\Users\\ projeto", "texto com \\ busca no caminho"],
    ["parent:C:\\Downloads", "só itens diretamente nessa pasta"],
    ["path:backup", "procura também no caminho"],
  ]],
  ["Tipos", [
    ["pasta:", "só pastas (folder:)"],
    ["arquivo:", "só arquivos (file:)"],
    ["ext:pdf;docx", "por extensão"],
    ["imagem:  video:  audio:", "também doc:  zip:  exe:"],
  ]],
  ["Tamanho e datas", [
    ["size:>100mb", "maior que 100 MB (kb, mb, gb)"],
    ["size:1mb..10mb", "intervalo"],
    ["dm:hoje", "modificados hoje (ontem, estasemana, estemes…)"],
    ["dm:ultimos7dias", "também ultimos3horas, ultimos2semanas"],
    ["dm:2024  dc:31/12/2023", "ano, mês ou dia (dm = modificado, dc = criado)"],
  ]],
  ["Avançado", [
    ["regex:^IMG_\\d+", "expressão regular"],
    ["case:Readme", "diferencia maiúsculas"],
    ["ww:ata", "palavra inteira"],
    ["content:\"senha\" ext:txt", "busca dentro dos arquivos (mais lento)"],
    ["dupe: ext:mp3", "nomes duplicados"],
    ["attrib:H", "atributos (R H S A C E…)"],
    ["depth:2  len:>50", "profundidade e tamanho do nome"],
  ]],
  ["Atalhos", [
    ["Enter / Ctrl+Enter", "abrir / mostrar na pasta"],
    ["Ctrl+C  Ctrl+X", "copiar / recortar arquivos"],
    ["Ctrl+Shift+C", "copiar caminho completo"],
    ["F2  Del  Shift+Del", "renomear / lixeira / excluir de vez"],
    ["Alt+Enter", "propriedades"],
    ["Ctrl+Alt+Espaço", "mostrar/ocultar de qualquer lugar"],
  ]],
];

export function openHelp(pop: HTMLElement, anchor: HTMLElement, apply: (q: string) => void): void {
  if (!pop.classList.contains("hidden") && pop.classList.contains("help")) {
    pop.classList.add("hidden");
    return;
  }
  pop.className = "popover help";
  pop.replaceChildren(
    ...SECTIONS.flatMap(([title, rows]) => [
      el("h4", {}, title),
      el("div", { class: "ex" }, ...rows.flatMap(([code, desc]) => {
        const c = el("code", {}, code);
        if (title !== "Atalhos") c.onclick = () => {
          apply(code.split("  ")[0]);
          pop.classList.add("hidden");
        };
        return [c, el("span", {}, desc)];
      })),
    ]),
  );
  const r = anchor.getBoundingClientRect();
  pop.style.top = `${r.bottom + 6}px`;
  pop.style.left = `${Math.max(8, r.right - 560)}px`;
}
