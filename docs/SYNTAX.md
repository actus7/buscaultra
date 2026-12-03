🇧🇷 [Leia em português](pt-BR/SINTAXE.md)

# Search syntax

Search runs as you type. By default, every word must appear in the **name** of the file or folder, case-insensitive.

The English keywords below are the main names. Portuguese aliases (`tamanho:`, `pasta:`, `imagem:`, ...) are accepted too and are listed next to each one.

## Operators

| Example | Meaning |
|---|---|
| `final report` | AND: both words |
| `jpg \| png` or `jpg OR png` | OR |
| `!temp` or `NOT temp` | NOT |
| `<jpg \| png> beach` | grouping (use `< >`, because `( )` often appears in file names) |
| `"final report"` | literal text with spaces |

## Wildcards and paths

| Example | Meaning |
|---|---|
| `*.pdf` | wildcards match the **whole name** |
| `photo??.jpg` | `?` matches one character |
| `C:\Users\ project` | text containing `\` is searched in the **full path** (`/` is accepted too) |
| `path:backup` (alias `caminho:`) | searches the term in the full path |
| `parent:C:\Downloads` | only items directly inside that folder (aliases `infolder:`, `nasubpasta:`, `pai:`) |

## Modifiers

Modifiers can be combined: `case:ww:Minutes`.

| Modifier | Effect |
|---|---|
| `case:` / `nocase:` | match case / ignore case (default) |
| `ww:` (alias `palavra:`, `wholeword:`) | whole word only. `noww:` turns it off |
| `path:` (alias `caminho:`) / `nopath:` | match the full path / match the name only |
| `regex:` | regular expression (Rust `regex` syntax, similar to PCRE). Use quotes if the pattern has `\|` or a space: `regex:"a\|b"`. `noregex:` turns it off |
| `file:` (aliases `files:`, `arquivo:`, `arquivos:`) | files only. `file:` alone filters out everything else |
| `folder:` (aliases `folders:`, `pasta:`, `pastas:`) | folders only |

## Functions

| Function | Examples |
|---|---|
| `ext:` (alias `extensao:`) | `ext:pdf`, `ext:jpg;png;webp` |
| `size:` (alias `tamanho:`) | `size:>100mb`, `size:<=10kb`, `size:1mb..2gb`, `size:empty` (alias `vazio`) |
| `dm:` (modified, alias `modificado:`) / `dc:` (created, alias `criado:`) | see [Dates](#dates) |
| `attrib:` (alias `atributos:`) | `attrib:H` (hidden). Letters: see [Attributes](#attributes) |
| `depth:` (alias `profundidade:`) | `depth:1` (items at the root), `depth:>5` |
| `len:` | `len:>100` (length of the name, in characters) |
| `startwith:` (alias `comecacom:`) / `endwith:` (alias `terminacom:`) | `startwith:IMG_`, `endwith:_final` |
| `content:` (alias `conteudo:`) | `content:"password" ext:txt`. Reads the files. Combine it with other filters to keep it fast |
| `dupe:` (aliases `duplicado:`, `duplicados:`) | `dupe: ext:mp3`. Names that appear more than once |

Use `content:` and `dupe:` as filters combined with AND. They cannot appear inside OR or NOT.

Inside a quoted term, type two quotes to match a literal quote. For example, `content:"key = ""value"""` matches `key = "value"`.

### Sizes

Units: `b`, `kb`, `mb`, `gb`, `tb`. They are binary (1 KB = 1024 bytes). Decimals work with a dot or a comma (`1.5gb` or `1,5gb`).

Size words:

| Word | Range |
|---|---|
| `empty` (`vazio`) | 0 bytes |
| `tiny` (`minusculo`) | up to 10 KB |
| `small` (`pequeno`) | over 10 KB, up to 100 KB |
| `medium` (`medio`) | over 100 KB, up to 1 MB |
| `large` (`grande`) | over 1 MB, up to 16 MB |
| `huge` (`enorme`) | over 16 MB, up to 128 MB |
| `gigantic` (`gigante`) | over 128 MB |

### Dates

`dm:` and `dc:` accept:

| Keyword | Meaning |
|---|---|
| `today` (`hoje`) | today |
| `yesterday` (`ontem`) | yesterday |
| `thisweek` (`estasemana`) | from Monday of this week until today |
| `lastweek` (`semanapassada`) | the previous Monday-to-Sunday week |
| `thismonth` (`estemes`) | from the 1st of this month until today |
| `lastmonth` (`mespassado`) | the previous calendar month |
| `thisyear` (`esteano`) | from January 1st until today |
| `lastyear` (`anopassado`) | the previous calendar year |
| `last<N><unit>` / `past<N><unit>` (alias `ultimos<N><unit>`, `ultimas<N><unit>`) | the last N units, counted from now |

Units for relative dates: `min`, `mins`, `minutes` (`minutos`); `hour`, `hours`, `h` (`horas`); `day`, `days`, `d` (`dias`); `week`, `weeks` (`semanas`); `month`, `months` (`meses`); `year`, `years` (`anos`). A month counts as 30 days and a year as 365 days. If N is omitted, it is 1.

Absolute dates:

| Example | Meaning |
|---|---|
| `dm:2024` | all of 2024 |
| `dm:2024-05` or `dm:05/2024` | all of May 2024 |
| `dm:2024-05-31` or `dm:31/05/2024` | that day (day first is accepted) |
| `dm:>=2024-01-01` | that day or later |
| `dm:2023..2024` | from the start of 2023 to the end of 2024 |

Examples: `dm:today`, `dm:last7days`, `dm:past3hours`, `dm:last2weeks`, `dm:lastmonth`, `dm:ultimos7dias` (alias).

### Attributes

Letters for `attrib:`. Combine them to require all of them: `attrib:HS` (hidden and system).

| Letter | Attribute |
|---|---|
| `R` | read-only |
| `H` | hidden |
| `S` | system |
| `D` | directory |
| `A` | archive |
| `N` | normal |
| `T` | temporary |
| `P` | sparse file |
| `L` | reparse point (link or junction) |
| `C` | compressed |
| `O` | offline |
| `I` | not content-indexed |
| `E` | encrypted |

## Content search

`content:` reads the text inside files. Candidates come from the content index on NTFS volumes. The file is then read to confirm the match.

- Each file is read up to 64 MiB.
- Recognized encodings: UTF-8 (with or without BOM), UTF-16 with BOM, and Windows-1252 for other text. Binary files are skipped.
- Only files up to 1 MiB are indexed.

`dupe:` and `content:` must be combined with AND.

## Types (macros)

| Macro | Aliases |
|---|---|
| `audio:` | `musica:` |
| `video:` | `videos:` |
| `pic:` | `imagem:`, `imagens:`, `foto:` |
| `doc:` | `documento:`, `documentos:` |
| `zip:` | `compactado:`, `compactados:` |
| `exe:` | `executavel:`, `executaveis:`, `programa:` |

Each macro expands to a fixed list of extensions. See `macro_exts` in `crates/core/src/query.rs`.

## Sorting

Click a column header. Names use natural order (`file2` before `file10`).

## Useful examples

```
*.iso size:>1gb                     large disk images
dm:today !ext:tmp;log               what changed today, without temp files
folder: node_modules depth:<4       node_modules folders near the root
ext:txt content:"contract"          text files that mention "contract"
dupe: pic:                          photos with a repeated name
regex:"^IMG_\d{8}"                  phone photos
"C:\Users\" ext:pst                 Outlook data files
```
