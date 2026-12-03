# Sintaxe de busca

A busca é feita enquanto você digita. Por padrão, cada palavra precisa aparecer no **nome** do arquivo ou pasta, sem diferenciar maiúsculas/minúsculas.

## Operadores

| Exemplo | Significado |
|---|---|
| `relatorio final` | E — as duas palavras |
| `jpg \| png` ou `jpg OR png` | OU |
| `!temp` ou `NOT temp` | NÃO |
| `<jpg \| png> praia` | agrupamento (use `< >`, já que `( )` aparecem em nomes) |
| `"nota fiscal"` | texto literal com espaços |

## Curingas e caminho

| Exemplo | Significado |
|---|---|
| `*.pdf` | curingas casam o **nome inteiro** |
| `foto??.jpg` | `?` = um caractere |
| `C:\Users\ projeto` | texto com `\` é procurado no **caminho completo** (`/` também é aceito) |
| `path:backup` / `caminho:backup` | procura o termo no caminho completo |
| `parent:C:\Downloads` | somente itens diretamente nessa pasta (`infolder:`, `pai:`) |

## Modificadores

Podem ser combinados: `case:ww:Ata`.

| Modificador | Efeito |
|---|---|
| `case:` / `nocase:` | diferencia (ou não) maiúsculas |
| `ww:` / `palavra:` | palavra inteira |
| `path:` / `nopath:` | casa com o caminho completo |
| `regex:` | expressão regular (sintaxe Rust/PCRE-like). Use aspas se tiver `\|` ou espaço: `regex:"a\|b"` |
| `file:` / `arquivo:` | somente arquivos (`file:` sozinho filtra tudo) |
| `folder:` / `pasta:` | somente pastas |

## Funções

| Função | Exemplos |
|---|---|
| `ext:` | `ext:pdf`, `ext:jpg;png;webp` |
| `size:` / `tamanho:` | `size:>100mb`, `size:<=10kb`, `size:1mb..2gb`, `size:vazio` |
| `dm:` (modificado) / `dc:` (criado) | `dm:hoje`, `dm:ontem`, `dm:estasemana`, `dm:semanapassada`, `dm:estemes`, `dm:mespassado`, `dm:esteano`, `dm:anopassado` |
| | `dm:ultimos7dias`, `dm:ultimas3horas`, `dm:last2weeks`, `dm:past6months` |
| | `dm:2024`, `dm:2024-05`, `dm:05/2024`, `dm:31/05/2024`, `dm:>=2024-01-01`, `dm:2023..2024` |
| `attrib:` | `attrib:H` (oculto), `R` somente leitura, `S` sistema, `A` arquivo, `C` compactado, `E` criptografado, `L` link/junção, `D` pasta |
| `depth:` | `depth:1` (itens na raiz), `depth:>5` |
| `len:` | `len:>100` (tamanho do nome) |
| `startwith:` / `endwith:` | `startwith:IMG_`, `endwith:_final` |
| `content:` / `conteudo:` | `content:"senha" ext:txt` — lê os arquivos; combine com outros filtros para ser rápido |
| `dupe:` / `duplicados:` | `dupe: ext:mp3` — nomes que aparecem mais de uma vez |

Use `content:` e `dupe:` como filtros combinados com E, fora de alternativas ou negações. A busca por conteúdo lê até 64 MiB por arquivo e reconhece texto UTF-8 e UTF-16 com marca de codificação.

Dentro de um termo entre aspas, digite duas aspas para procurar uma aspa literal. Por exemplo, `content:"chave = ""valor"""` procura `chave = "valor"`.

Tamanhos aceitam `b`, `kb`, `mb`, `gb`, `tb` (base 1024) e decimais (`1,5gb`). Palavras de tamanho do Everything: `empty`, `tiny` (≤10 KB), `small` (≤100 KB), `medium` (≤1 MB), `large` (≤16 MB), `huge` (≤128 MB), `gigantic`.

## Tipos (macros)

| Macro | Apelidos |
|---|---|
| `audio:` | `musica:` |
| `video:` | `videos:` |
| `pic:` | `imagem:`, `imagens:`, `foto:` |
| `doc:` | `documento:`, `documentos:` |
| `zip:` | `compactado:`, `compactados:` |
| `exe:` | `executavel:`, `programa:` |

## Ordenação

Clique no cabeçalho da coluna. Nomes usam ordem natural (`arquivo2` antes de `arquivo10`).

## Exemplos úteis

```
*.iso size:>1gb                     imagens de disco grandes
dm:hoje !ext:tmp;log                o que mudou hoje, sem temporários
pasta: node_modules depth:<4        pastas node_modules perto da raiz
ext:txt content:"contrato"          arquivos de texto que mencionam "contrato"
dupe: pic:                          fotos com nome repetido
regex:"^IMG_\d{8}"                  fotos de celular
"C:\Users\" ext:pst                 arquivos do Outlook
```
