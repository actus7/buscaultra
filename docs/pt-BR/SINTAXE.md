🇺🇸 [Read in English](../SYNTAX.md)

# Sintaxe de busca

A busca é feita enquanto você digita. Por padrão, cada palavra precisa aparecer no **nome** do arquivo ou pasta, sem diferenciar maiúsculas/minúsculas.

As palavras-chave em inglês (`ext:`, `size:`, `dm:`...) são os nomes principais. Os apelidos em português (`tamanho:`, `pasta:`, `imagem:`...) também funcionam e aparecem ao lado de cada um.

## Operadores

| Exemplo | Significado |
|---|---|
| `relatorio final` | E: as duas palavras |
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
| `parent:C:\Downloads` | somente itens diretamente nessa pasta (`infolder:`, `nasubpasta:`, `pai:`) |

## Modificadores

Podem ser combinados: `case:ww:Ata`.

| Modificador | Efeito |
|---|---|
| `case:` / `nocase:` | diferencia (ou não) maiúsculas |
| `ww:` / `palavra:` (`wholeword:`) | palavra inteira. `noww:` desliga |
| `path:` / `nopath:` | casa com o caminho completo |
| `regex:` | expressão regular (sintaxe do crate `regex` do Rust, parecida com PCRE). Use aspas se tiver `\|` ou espaço: `regex:"a\|b"`. `noregex:` desliga |
| `file:` / `arquivo:` (`files:`, `arquivos:`) | somente arquivos (`file:` sozinho filtra tudo) |
| `folder:` / `pasta:` (`folders:`, `pastas:`) | somente pastas |

## Funções

| Função | Exemplos |
|---|---|
| `ext:` (`extensao:`) | `ext:pdf`, `ext:jpg;png;webp` |
| `size:` / `tamanho:` | `size:>100mb`, `size:<=10kb`, `size:1mb..2gb`, `size:empty` / `size:vazio` |
| `dm:` (modificado) / `dc:` (criado) | veja [Datas](#datas) |
| `attrib:` (`atributos:`) | `attrib:H` (oculto). Letras na seção [Atributos](#atributos) |
| `depth:` (`profundidade:`) | `depth:1` (itens na raiz), `depth:>5` |
| `len:` | `len:>100` (tamanho do nome, em caracteres) |
| `startwith:` (`comecacom:`) / `endwith:` (`terminacom:`) | `startwith:IMG_`, `endwith:_final` |
| `content:` / `conteudo:` | `content:"senha" ext:txt`. Lê os arquivos; combine com outros filtros para ser rápido |
| `dupe:` / `duplicado:` / `duplicados:` | `dupe: ext:mp3`. Nomes que aparecem mais de uma vez |

Use `content:` e `dupe:` como filtros combinados com E, fora de alternativas (OU) ou negações (NÃO).

Dentro de um termo entre aspas, digite duas aspas para procurar uma aspa literal. Por exemplo, `content:"chave = ""valor"""` procura `chave = "valor"`.

### Tamanhos

Unidades: `b`, `kb`, `mb`, `gb`, `tb` (base 1024). Aceitam decimais com ponto ou vírgula (`1.5gb` ou `1,5gb`).

Palavras de tamanho:

| Palavra | Faixa |
|---|---|
| `empty` (`vazio`) | 0 bytes |
| `tiny` (`minusculo`) | até 10 KB |
| `small` (`pequeno`) | acima de 10 KB, até 100 KB |
| `medium` (`medio`) | acima de 100 KB, até 1 MB |
| `large` (`grande`) | acima de 1 MB, até 16 MB |
| `huge` (`enorme`) | acima de 16 MB, até 128 MB |
| `gigantic` (`gigante`) | acima de 128 MB |

### Datas

`dm:` e `dc:` aceitam:

| Palavra-chave | Significado |
|---|---|
| `today` (`hoje`) | hoje |
| `yesterday` (`ontem`) | ontem |
| `thisweek` (`estasemana`) | da segunda-feira desta semana até hoje |
| `lastweek` (`semanapassada`) | a semana anterior, de segunda a domingo |
| `thismonth` (`estemes`) | do dia 1 deste mês até hoje |
| `lastmonth` (`mespassado`) | o mês civil anterior |
| `thisyear` (`esteano`) | de 1º de janeiro até hoje |
| `lastyear` (`anopassado`) | o ano civil anterior |
| `last<N><unidade>` / `past<N><unidade>` (`ultimos<N><unidade>`, `ultimas<N><unidade>`) | as últimas N unidades, contadas a partir de agora |

Unidades para datas relativas: `min`, `mins`, `minutes` (`minutos`); `hour`, `hours`, `h` (`horas`); `day`, `days`, `d` (`dias`); `week`, `weeks` (`semanas`); `month`, `months` (`meses`); `year`, `years` (`anos`). Um mês conta como 30 dias e um ano como 365. Se N for omitido, vale 1.

Datas absolutas:

| Exemplo | Significado |
|---|---|
| `dm:2024` | todo o ano de 2024 |
| `dm:2024-05` ou `dm:05/2024` | todo o mês de maio de 2024 |
| `dm:2024-05-31` ou `dm:31/05/2024` | aquele dia (dia primeiro, padrão brasileiro) |
| `dm:>=2024-01-01` | aquele dia em diante |
| `dm:2023..2024` | do início de 2023 ao fim de 2024 |

Exemplos: `dm:today`, `dm:hoje`, `dm:last7days`, `dm:ultimos7dias`, `dm:ultimas3horas`, `dm:last2weeks`, `dm:past6months`.

### Atributos

Letras de `attrib:`. Combine-as para exigir todas: `attrib:HS` (oculto e sistema).

| Letra | Atributo |
|---|---|
| `R` | somente leitura |
| `H` | oculto |
| `S` | sistema |
| `D` | pasta |
| `A` | arquivo (archive) |
| `N` | normal |
| `T` | temporário |
| `P` | arquivo esparso |
| `L` | link ou junção (reparse point) |
| `C` | compactado |
| `O` | offline |
| `I` | não indexado para conteúdo |
| `E` | criptografado |

## Busca por conteúdo

`content:` lê o texto dentro dos arquivos. Os candidatos vêm do índice de conteúdo, em volumes NTFS. Depois o arquivo é lido para confirmar o termo.

- Cada arquivo é lido até 64 MiB.
- Codificações reconhecidas: UTF-8 (com ou sem BOM) e UTF-16 com BOM. Outros textos são lidos como Windows-1252. Arquivos binários são ignorados.
- Só arquivos de até 1 MiB entram no índice de conteúdo.

## Tipos (macros)

| Macro | Apelidos |
|---|---|
| `audio:` | `musica:` |
| `video:` | `videos:` |
| `pic:` | `imagem:`, `imagens:`, `foto:` |
| `doc:` | `documento:`, `documentos:` |
| `zip:` | `compactado:`, `compactados:` |
| `exe:` | `executavel:`, `executaveis:`, `programa:` |

Cada macro expande para uma lista fixa de extensões. Veja `macro_exts` em `crates/core/src/query.rs`.

## Ordenação

Clique no cabeçalho da coluna. Nomes usam ordem natural (`arquivo2` antes de `arquivo10`).

## Exemplos úteis

```
*.iso size:>1gb                     imagens de disco grandes
dm:hoje !ext:tmp;log                o que mudou hoje, sem temporários
folder: node_modules depth:<4       pastas node_modules perto da raiz
ext:txt content:"contrato"          arquivos de texto que mencionam "contrato"
dupe: pic:                          fotos com nome repetido
regex:"^IMG_\d{8}"                  fotos de celular
"C:\Users\" ext:pst                 arquivos do Outlook
```
