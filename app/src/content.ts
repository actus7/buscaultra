// Modo "buscar dentro dos arquivos": o texto digitado vira content:"…" e os
// termos que parecem filtros (ext:txt, C:\pasta, *.log) continuam filtrando por nome.

const FILTER = /^!?(?:ext|extensao|size|tamanho|dm|datemodified|modificado|dc|datecreated|criado|parent|infolder|nasubpasta|pai|path|caminho|depth|profundidade|len|attrib|attributes|atributos):.+$/i;
const TYPE_FILTER = /^!?(?:files?|folders?|arquivos?|pastas?|audio|musica|video|pic|imagem|doc|documento|zip|exe):$/i;
const ABSOLUTE_PATH = /^!?"?(?:[a-z]:[\\/]|[\\/]{2})/i;
const WILDCARD = /^(?=[^\s"]*[?*])(?=[^\s"]*[\p{L}\p{N}])[^\s"]+$/u;

export interface ContentQuery {
  /** Consulta para o serviço, ou "" se não houver texto para procurar. */
  query: string;
  /** Há algum filtro digitado que restringe os arquivos lidos. */
  hasFilter: boolean;
}

export function toContentQuery(text: string): ContentQuery {
  const tokens = text.match(/(?:[^\s"]|"(?:[^"]|"")*")+/g) ?? [];
  const filters: string[] = [];
  const terms: string[] = [];
  for (const token of tokens) {
    if (FILTER.test(token) || TYPE_FILTER.test(token) || ABSOLUTE_PATH.test(token) || WILDCARD.test(token)) filters.push(token);
    else terms.push(token.replace(/"((?:[^"]|"")*)"/g, (_, phrase: string) => phrase.replace(/""/g, '"')));
  }
  const phrase = terms.join(" ").trim();
  return {
    query: phrase ? [`content:"${phrase.replace(/"/g, '""')}"`, ...filters].join(" ") : "",
    hasFilter: filters.length > 0,
  };
}
