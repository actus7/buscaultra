//! Linguagem de busca (compatível com a sintaxe do Everything 1.4, com apelidos em português).
//!
//! Resumo:
//! - espaço = E, `|` ou `OR` = OU, `!` ou `NOT` = NÃO, `< >` = agrupamento, `"..."` = texto literal
//! - curingas `*` e `?` casam o nome inteiro; texto com `\` casa o caminho completo
//! - modificadores: `case:` `nocase:` `ww:` `path:` `nopath:` `regex:` `file:` `folder:`
//! - funções: `ext:` `size:` `dm:` `dc:` `attrib:` `parent:` `depth:` `len:` `content:`
//!   `dupe:` `startwith:` `endwith:` e macros `audio:` `zip:` `doc:` `exe:` `pic:` `video:`
//!
//! Veja `docs/SINTAXE.md` para a referência completa.

use jiff::{civil::Date, tz::TimeZone, Span, Zoned};
use serde::{Deserialize, Serialize};

use crate::index::unix_secs_to_filetime;

/// Opções globais vindas dos botões da interface.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchOptions {
    pub match_case: bool,
    pub whole_word: bool,
    pub match_path: bool,
    pub regex: bool,
}

/// Intervalo inclusivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub min: u64,
    pub max: u64,
}

impl Range {
    const NONE: Range = Range { min: 1, max: 0 };
    #[inline]
    pub fn contains(&self, v: u64) -> bool {
        v >= self.min && v <= self.max
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextTerm {
    pub text: String,
    pub case: bool,
    pub whole_word: bool,
    pub path: bool,
    pub regex: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Leaf {
    Text(TextTerm),
    /// true = só pastas, false = só arquivos
    Folder(bool),
    Ext(Vec<String>),
    Size(Range),
    Modified(Range),
    Created(Range),
    Attrib(u32),
    /// Caminho (minúsculo, sem barra final) da pasta-pai direta.
    Parent(String),
    Depth(Range),
    Len(Range),
    StartWith { text: String, case: bool },
    EndWith { text: String, case: bool },
    /// Busca no conteúdo do arquivo (aplicada depois do filtro por nome).
    Content { text: String, case: bool },
    /// Mostra só nomes duplicados.
    Dupe,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    And(Vec<Node>),
    Or(Vec<Node>),
    Not(Box<Node>),
    Leaf(Leaf),
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word { text: String, quoted: bool },
    Or,
    Not,
    Open,
    Close,
}

fn tokenize(q: &str) -> Result<Vec<Tok>, ParseError> {
    let chars: Vec<char> = q.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '|' => {
                toks.push(Tok::Or);
                i += 1;
                continue;
            }
            '<' => {
                toks.push(Tok::Open);
                i += 1;
                continue;
            }
            '>' => {
                toks.push(Tok::Close);
                i += 1;
                continue;
            }
            '!' => {
                toks.push(Tok::Not);
                i += 1;
                continue;
            }
            _ => {}
        }
        let quoted = c == '"';
        let mut buf = String::new();
        let mut in_quote = false;
        while i < chars.len() {
            let ch = chars[i];
            if ch == '"' {
                if in_quote && chars.get(i + 1) == Some(&'"') {
                    buf.push('"');
                    i += 2;
                    continue;
                }
                in_quote = !in_quote;
                i += 1;
                continue;
            }
            if !in_quote {
                if ch.is_whitespace() || ch == '|' {
                    break;
                }
                // `>` fecha grupo, exceto logo após `func:` (ex.: size:>1mb, dm:>=2024).
                if ch == '>' {
                    let in_cmp = buf.ends_with(':') || buf.ends_with(":<") || buf.ends_with("..");
                    if !in_cmp {
                        break;
                    }
                }
            }
            buf.push(ch);
            i += 1;
        }
        if in_quote {
            return Err(ParseError("Faltam aspas de fechamento".into()));
        }
        if !quoted {
            match buf.as_str() {
                "OR" => {
                    toks.push(Tok::Or);
                    continue;
                }
                "AND" => continue,
                "NOT" => {
                    toks.push(Tok::Not);
                    continue;
                }
                _ => {}
            }
        }
        toks.push(Tok::Word { text: buf, quoted });
    }
    Ok(toks)
}

/// Erro de sintaxe com mensagem amigável.
#[derive(Debug, Clone, PartialEq)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

struct Parser<'a> {
    toks: Vec<Tok>,
    pos: usize,
    opts: &'a SearchOptions,
    depth: usize,
}

/// Converte a consulta em árvore. Consulta vazia = `None` (tudo).
pub fn parse(query: &str, opts: &SearchOptions) -> Result<Option<Node>, ParseError> {
    if query.len() > 16 * 1024 {
        return Err(ParseError("Consulta longa demais (limite de 16 KiB)".into()));
    }
    if opts.regex {
        let q = query.trim();
        if q.is_empty() {
            return Ok(None);
        }
        return Ok(Some(Node::Leaf(Leaf::Text(TextTerm {
            text: q.to_string(),
            case: opts.match_case,
            whole_word: false,
            path: opts.match_path || q.contains("\\\\"),
            regex: true,
        }))));
    }
    let mut p = Parser { toks: tokenize(query)?, pos: 0, opts, depth: 0 };
    let node = p.parse_or()?;
    if p.peek().is_some() {
        return Err(ParseError("Grupo fechado sem '<' correspondente".into()));
    }
    Ok(node)
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn parse_or(&mut self) -> Result<Option<Node>, ParseError> {
        let mut alts = Vec::new();
        loop {
            if let Some(n) = self.parse_and()? {
                alts.push(n);
            } else if !alts.is_empty() || matches!(self.peek(), Some(Tok::Or)) {
                return Err(ParseError("Falta um termo ao lado de OU".into()));
            }
            match self.peek() {
                Some(Tok::Or) => self.pos += 1,
                _ => break,
            }
        }
        Ok(match alts.len() {
            0 => None,
            1 => alts.pop(),
            _ => Some(Node::Or(alts)),
        })
    }

    fn parse_and(&mut self) -> Result<Option<Node>, ParseError> {
        let mut items = Vec::new();
        while let Some(t) = self.peek() {
            if matches!(t, Tok::Or | Tok::Close) {
                break;
            }
            if let Some(n) = self.parse_unary()? {
                items.push(n);
            }
        }
        Ok(match items.len() {
            0 => None,
            1 => items.pop(),
            _ => Some(Node::And(items)),
        })
    }

    fn parse_unary(&mut self) -> Result<Option<Node>, ParseError> {
        let mut negate = false;
        let start = self.pos;
        while let Some(Tok::Not) = self.peek() {
            negate = !negate;
            self.pos += 1;
        }
        let node = match self.toks.get(self.pos).cloned() {
            Some(Tok::Open) => {
                if self.depth >= 64 {
                    return Err(ParseError("Grupos aninhados demais (limite de 64)".into()));
                }
                self.pos += 1;
                self.depth += 1;
                let inner = self.parse_or()?.ok_or_else(|| ParseError("O grupo está vazio".into()))?;
                self.depth -= 1;
                if !matches!(self.peek(), Some(Tok::Close)) {
                    return Err(ParseError("Falta '>' para fechar o grupo".into()));
                }
                self.pos += 1;
                Some(inner)
            }
            Some(Tok::Word { text, quoted }) => {
                self.pos += 1;
                word_to_node(&text, quoted, self.opts)?
            }
            _ if self.pos != start => return Err(ParseError("Falta um termo depois de NÃO".into())),
            _ => None,
        };
        Ok(match (node, negate) {
            (Some(n), true) => Some(Node::Not(Box::new(n))),
            (n, _) => n,
        })
    }
}

#[derive(Clone)]
struct Mods {
    case: bool,
    whole_word: bool,
    path: bool,
    regex: bool,
    folder: Option<bool>,
}

fn split_func(word: &str) -> Option<(String, &str)> {
    let (name, rest) = word.split_once(':')?;
    if name.len() < 2 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some((name.to_ascii_lowercase(), rest))
}

fn word_to_node(word: &str, quoted: bool, opts: &SearchOptions) -> Result<Option<Node>, ParseError> {
    let mut m = Mods {
        case: opts.match_case,
        whole_word: opts.whole_word,
        path: opts.match_path,
        regex: false,
        folder: None,
    };
    let mut rest = word;
    let mut func: Option<Leaf> = None;
    if !quoted {
        while let Some((name, value)) = split_func(rest) {
            match name.as_str() {
                "case" => m.case = true,
                "nocase" => m.case = false,
                "ww" | "wholeword" | "palavra" => m.whole_word = true,
                "noww" | "nowholeword" => m.whole_word = false,
                "path" | "caminho" => m.path = true,
                "nopath" => m.path = false,
                "regex" => m.regex = true,
                "noregex" => m.regex = false,
                "file" | "files" | "arquivo" | "arquivos" => m.folder = Some(false),
                "folder" | "folders" | "pasta" | "pastas" => m.folder = Some(true),
                _ => {
                    // Nome desconhecido (ex.: `http://x`) vira texto literal, como no Everything.
                    if let Some(f) = function_leaf(&name, value, &m)? {
                        func = Some(f);
                        rest = "";
                    }
                    break;
                }
            }
            rest = value;
        }
    }
    let mut parts = Vec::new();
    if let Some(f) = m.folder {
        parts.push(Node::Leaf(Leaf::Folder(f)));
    }
    if let Some(f) = func {
        parts.push(Node::Leaf(f));
    } else if !rest.is_empty() {
        let text = if m.regex { rest.to_string() } else { rest.replace('/', "\\") };
        let path = m.path || (!m.regex && text.contains('\\'));
        parts.push(Node::Leaf(Leaf::Text(TextTerm {
            text,
            case: m.case,
            whole_word: m.whole_word,
            path,
            regex: m.regex,
        })));
    }
    Ok(match parts.len() {
        0 => None,
        1 => parts.pop(),
        _ => Some(Node::And(parts)),
    })
}

fn bad(name: &str, value: &str) -> ParseError {
    ParseError(format!("Valor inválido em {name}:{value}"))
}

fn function_leaf(name: &str, value: &str, m: &Mods) -> Result<Option<Leaf>, ParseError> {
    let leaf = match name {
        "ext" | "extensao" => Leaf::Ext(
            value
                .split([';', ','])
                .map(|s| s.trim().trim_start_matches('.').to_lowercase())
                .filter(|s| !s.is_empty())
                .collect(),
        ),
        "size" | "tamanho" => Leaf::Size(parse_range(value, parse_size).ok_or_else(|| bad(name, value))?),
        "dm" | "datemodified" | "modificado" => {
            Leaf::Modified(parse_range(value, parse_date).ok_or_else(|| bad(name, value))?)
        }
        "dc" | "datecreated" | "criado" => {
            Leaf::Created(parse_range(value, parse_date).ok_or_else(|| bad(name, value))?)
        }
        "attrib" | "attributes" | "atributos" => Leaf::Attrib(parse_attrib(value).ok_or_else(|| bad(name, value))?),
        "parent" | "infolder" | "nasubpasta" | "pai" => {
            Leaf::Parent(value.replace('/', "\\").trim_end_matches('\\').to_lowercase())
        }
        "depth" | "profundidade" => Leaf::Depth(parse_range(value, parse_num).ok_or_else(|| bad(name, value))?),
        "len" => Leaf::Len(parse_range(value, parse_num).ok_or_else(|| bad(name, value))?),
        "startwith" | "comecacom" => Leaf::StartWith { text: value.to_string(), case: m.case },
        "endwith" | "terminacom" => Leaf::EndWith { text: value.to_string(), case: m.case },
        "content" | "conteudo" => {
            if value.is_empty() {
                return Err(bad(name, value));
            }
            Leaf::Content { text: value.to_string(), case: m.case }
        }
        "dupe" | "duplicado" | "duplicados" => Leaf::Dupe,
        _ => match macro_exts(name) {
            Some(list) => Leaf::Ext(list.split(';').map(str::to_string).collect()),
            None => return Ok(None),
        },
    };
    Ok(Some(leaf))
}

/// Extensões dos filtros rápidos (iguais aos do Everything + algumas modernas).
pub fn macro_exts(name: &str) -> Option<&'static str> {
    Some(match name {
        "audio" | "musica" => "aac;ac3;aif;aifc;aiff;amr;ape;au;cda;dts;fla;flac;it;m1a;m2a;m3u;m4a;mid;midi;mka;mod;mp2;mp3;mpa;ogg;opus;ra;rmi;spc;snd;umx;voc;wav;wma;wv;xm",
        "zip" | "compactado" | "compactados" => "7z;ace;arj;br;bz2;cab;gz;gzip;iso;jar;lz;lz4;lzma;r00;r01;rar;tar;tbz2;tgz;txz;xz;z;zip;zst",
        "doc" | "documento" | "documentos" => "c;chm;cpp;cs;csv;cxx;doc;docm;docx;dot;dotm;dotx;epub;go;h;hpp;htm;html;hxx;ini;java;js;json;log;lua;md;mht;mhtml;odp;ods;odt;pdf;php;potm;potx;ppam;pps;ppsm;ppsx;ppt;pptm;pptx;py;rb;rs;rtf;sql;toml;ts;tsx;txt;vsd;vsdx;wpd;wps;wri;xlam;xls;xlsb;xlsm;xlsx;xltm;xltx;xml;yaml;yml",
        "exe" | "executavel" | "executaveis" | "programa" => "appx;appxbundle;bat;cmd;com;exe;msi;msix;msixbundle;msp;msu;ps1;scr;vbs",
        "pic" | "imagem" | "imagens" | "foto" => "ani;avif;bmp;cr2;cr3;dng;gif;heic;heif;ico;jfif;jpe;jpeg;jpg;nef;pcx;png;psd;raw;svg;tga;tif;tiff;webp;wmf",
        "video" | "videos" => "3g2;3gp;3gp2;3gpp;amv;asf;avi;bik;divx;drc;dv;evo;f4v;flv;h264;hevc;ifo;m1v;m2p;m2t;m2ts;m2v;m4v;mkv;mov;mp2v;mp4;mp4v;mpe;mpeg;mpg;mpv2;mts;mxf;ogm;ogv;qt;rm;rmvb;swf;vob;webm;wmv",
        _ => return None,
    })
}

fn parse_attrib(v: &str) -> Option<u32> {
    let mut mask = 0;
    for c in v.chars() {
        mask |= match c.to_ascii_uppercase() {
            'R' => 0x1,
            'H' => 0x2,
            'S' => 0x4,
            'D' => 0x10,
            'A' => 0x20,
            'N' => 0x80,
            'T' => 0x100,
            'P' => 0x200,
            'L' => 0x400,
            'C' => 0x800,
            'O' => 0x1000,
            'I' => 0x2000,
            'E' => 0x4000,
            _ => return None,
        };
    }
    (mask != 0).then_some(mask)
}

/// Lê um intervalo: `x`, `>x`, `>=x`, `<x`, `<=x`, `=x`, `a..b`.
/// `unit` devolve o intervalo coberto por um valor (ex.: "2024" = o ano inteiro).
pub fn parse_range(v: &str, unit: fn(&str) -> Option<(u64, u64)>) -> Option<Range> {
    let v = v.trim();
    if let Some((a, b)) = v.split_once("..") {
        let min = if a.is_empty() { 0 } else { unit(a)?.0 };
        let max = if b.is_empty() { u64::MAX } else { unit(b)?.1 };
        return Some(Range { min, max });
    }
    let (op, val) = [">=", "<=", ">", "<", "="]
        .iter()
        .find_map(|op| v.strip_prefix(op).map(|r| (*op, r)))
        .unwrap_or(("", v));
    let (lo, hi) = unit(val.trim())?;
    Some(match op {
        ">=" => Range { min: lo, max: u64::MAX },
        ">" => hi.checked_add(1).map_or(Range::NONE, |min| Range { min, max: u64::MAX }),
        "<=" => Range { min: 0, max: hi },
        "<" => lo.checked_sub(1).map_or(Range::NONE, |max| Range { min: 0, max }),
        _ => Range { min: lo, max: hi },
    })
}

fn parse_num(v: &str) -> Option<(u64, u64)> {
    let n: u64 = v.parse().ok()?;
    Some((n, n))
}

/// Tamanhos: `123`, `10kb`, `1.5mb`, `2g`, e palavras do Everything (`empty`, `tiny`, ...).
pub fn parse_size(v: &str) -> Option<(u64, u64)> {
    const K: u64 = 1024;
    let v = v.to_ascii_lowercase();
    let kw = match v.as_str() {
        "empty" | "vazio" => Some((0, 0)),
        "tiny" | "minusculo" => Some((0, 10 * K)),
        "small" | "pequeno" => Some((10 * K + 1, 100 * K)),
        "medium" | "medio" => Some((100 * K + 1, K * K)),
        "large" | "grande" => Some((K * K + 1, 16 * K * K)),
        "huge" | "enorme" => Some((16 * K * K + 1, 128 * K * K)),
        "gigantic" | "gigante" => Some((128 * K * K + 1, u64::MAX)),
        _ => None,
    };
    if kw.is_some() {
        return kw;
    }
    let split = v.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).unwrap_or(v.len());
    let (num, unit) = v.split_at(split);
    let n: f64 = num.replace(',', ".").parse().ok()?;
    let mul = match unit.trim() {
        "" | "b" | "bytes" => 1,
        "k" | "kb" | "kib" => K,
        "m" | "mb" | "mib" => K * K,
        "g" | "gb" | "gib" => K * K * K,
        "t" | "tb" | "tib" => K * K * K * K,
        _ => return None,
    };
    let b = if mul == 1 && num.bytes().all(|b| b.is_ascii_digit()) {
        num.parse().ok()?
    } else {
        let bytes = n * mul as f64;
        if bytes >= u64::MAX as f64 { return None; }
        bytes as u64
    };
    Some((b, b))
}

fn day_start(date: Date, timezone: &TimeZone) -> Option<u64> {
    let start = timezone.to_ambiguous_timestamp(date.at(0, 0, 0, 0)).compatible().ok()?;
    Some(unix_secs_to_filetime(start.as_second()))
}

fn days_range(from: Date, to_exclusive: Date, timezone: &TimeZone) -> Option<(u64, u64)> {
    let start = day_start(from, timezone)?;
    Some(day_start(to_exclusive, timezone)?.checked_sub(1).map_or((1, 0), |end| (start, end)))
}

/// Datas: `today`/`hoje`, `yesterday`/`ontem`, `thisweek`, `lastweek`, `thismonth`, `lastmonth`,
/// `thisyear`, `lastyear`, `last7days`/`ultimos7dias`, `2024`, `2024-05`, `2024-05-31`, `31/05/2024`, `05/2024`.
pub fn parse_date(v: &str) -> Option<(u64, u64)> {
    let v = v.trim().to_lowercase();
    let now = Zoned::now();
    let today = now.date();
    let week_start = today.checked_sub(Span::new().days(today.weekday().to_monday_zero_offset())).ok()?;
    let month_start = today.first_of_month();
    let year_start = today.first_of_year();
    let tomorrow = today.tomorrow().ok()?;
    let kw = match v.as_str() {
        "today" | "hoje" => Some((today, tomorrow)),
        "yesterday" | "ontem" => Some((today.yesterday().ok()?, today)),
        "thisweek" | "estasemana" => Some((week_start, tomorrow)),
        "lastweek" | "semanapassada" => Some((week_start.checked_sub(Span::new().weeks(1)).ok()?, week_start)),
        "thismonth" | "estemes" => Some((month_start, tomorrow)),
        "lastmonth" | "mespassado" => Some((month_start.checked_sub(Span::new().months(1)).ok()?, month_start)),
        "thisyear" | "esteano" => Some((year_start, tomorrow)),
        "lastyear" | "anopassado" => Some((year_start.checked_sub(Span::new().years(1)).ok()?, year_start)),
        _ => None,
    };
    if let Some((start, end)) = kw {
        return days_range(start, end, now.time_zone());
    }
    // last<N><unidade> / past<N><unidade> / ultimos<N><unidade>
    for prefix in ["last", "past", "ultimos", "ultimas"] {
        if let Some(rest) = v.strip_prefix(prefix) {
            let split = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            let (n, unit) = rest.split_at(split);
            let n: i64 = if n.is_empty() { 1 } else { n.parse().ok()? };
            let secs = match unit {
                "min" | "mins" | "minutes" | "minutos" => 60,
                "hour" | "hours" | "horas" | "h" => 3600,
                "day" | "days" | "dias" | "d" => 86_400,
                "week" | "weeks" | "semanas" => 7 * 86_400,
                "month" | "months" | "meses" => 30 * 86_400,
                "year" | "years" | "anos" => 365 * 86_400,
                _ => return None,
            };
            let now = now.timestamp().as_second();
            return Some((unix_secs_to_filetime(now.saturating_sub(n.saturating_mul(secs))), u64::MAX));
        }
    }
    let nums: Vec<&str> = v.split(['-', '/', '.']).collect();
    let (from, to) = match nums.as_slice() {
        [y] if y.len() == 4 => {
            let d = Date::new(y.parse().ok()?, 1, 1).ok()?;
            (d, d.checked_add(Span::new().years(1)).ok())
        }
        [a, b] => {
            // 2024-05 ou 05/2024
            let (y, mo) = if a.len() == 4 { (a, b) } else { (b, a) };
            let d = Date::new(y.parse().ok()?, mo.parse().ok()?, 1).ok()?;
            (d, d.checked_add(Span::new().months(1)).ok())
        }
        [a, b, c] => {
            // 2024-05-31 ou 31/05/2024 (padrão brasileiro)
            let (y, mo, day) = if a.len() == 4 { (a, b, c) } else { (c, b, a) };
            let d = Date::new(y.parse().ok()?, mo.parse().ok()?, day.parse().ok()?).ok()?;
            (d, d.tomorrow().ok())
        }
        _ => return None,
    };
    match to {
        Some(to) => days_range(from, to, now.time_zone()),
        None => Some((day_start(from, now.time_zone())?, u64::MAX)),
    }
}

/// Converte curinga (`*`, `?`) em regex ancorada.
pub fn wildcard_to_regex(pat: &str, case: bool) -> String {
    let mut re = String::with_capacity(pat.len() * 2 + 8);
    if !case {
        re.push_str("(?i)");
    }
    re.push('^');
    for c in pat.chars() {
        match c {
            '*' => re.push_str(".*"),
            '?' => re.push('.'),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
    }
    re.push('$');
    re
}

/// Trechos de texto para destacar na interface (termos positivos, sem regex).
pub fn highlights(node: &Option<Node>) -> Vec<String> {
    fn walk(n: &Node, neg: bool, out: &mut Vec<String>) {
        match n {
            Node::And(v) | Node::Or(v) => v.iter().for_each(|c| walk(c, neg, out)),
            Node::Not(c) => walk(c, !neg, out),
            Node::Leaf(Leaf::Text(t)) if !neg && !t.regex => {
                for frag in t.text.split(['*', '?', '\\']) {
                    if !frag.is_empty() {
                        out.push(frag.to_lowercase());
                    }
                }
            }
            Node::Leaf(Leaf::StartWith { text, .. } | Leaf::EndWith { text, .. }) if !neg => {
                out.push(text.to_lowercase())
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(n) = node {
        walk(n, false, &mut out);
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.len()));
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ts_is_typescript_not_video() {
        let has = |m: &str, ext: &str| macro_exts(m).is_some_and(|l| l.split(';').any(|e| e == ext));
        assert!(has("doc", "ts"));
        assert!(!has("video", "ts"));
        assert!(has("video", "m2ts") && has("video", "mts"));
    }

    fn p(q: &str) -> Option<Node> {
        parse(q, &SearchOptions::default()).unwrap()
    }
    fn text(s: &str, path: bool) -> Node {
        Node::Leaf(Leaf::Text(TextTerm { text: s.into(), case: false, whole_word: false, path, regex: false }))
    }

    #[test]
    fn and_or_not_groups() {
        assert_eq!(p("a b"), Some(Node::And(vec![text("a", false), text("b", false)])));
        assert_eq!(p("a | b"), Some(Node::Or(vec![text("a", false), text("b", false)])));
        assert_eq!(p("!a"), Some(Node::Not(Box::new(text("a", false)))));
        assert_eq!(
            p("<a | b> c"),
            Some(Node::And(vec![Node::Or(vec![text("a", false), text("b", false)]), text("c", false)]))
        );
        assert_eq!(p("a OR b NOT c"), p("a | b !c"));
    }

    #[test]
    fn quotes_paths_and_drive_letters() {
        assert_eq!(p("\"foo bar\""), Some(text("foo bar", false)));
        assert_eq!(p(r"c:\windows"), Some(text(r"c:\windows", true)));
        assert_eq!(p(r#"path:"Program Files""#), Some(text("Program Files", true)));
        assert_eq!(p(r#"content:"chave = ""valor""""#), Some(Node::Leaf(Leaf::Content {
            text: "chave = \"valor\"".into(), case: false,
        })));
    }

    #[test]
    fn functions() {
        assert_eq!(p("size:>1kb"), Some(Node::Leaf(Leaf::Size(Range { min: 1025, max: u64::MAX }))));
        assert_eq!(p("size:1mb..2mb"), Some(Node::Leaf(Leaf::Size(Range { min: 1 << 20, max: 2 << 20 }))));
        assert_eq!(p("ext:MP3;.flac"), Some(Node::Leaf(Leaf::Ext(vec!["mp3".into(), "flac".into()]))));
        assert!(matches!(p("dm:today"), Some(Node::Leaf(Leaf::Modified(_)))));
        assert!(matches!(p("dm:31/12/2023"), Some(Node::Leaf(Leaf::Modified(_)))));
        assert!(matches!(p("<size:>1mb> x"), Some(Node::And(_))));
        assert_eq!(
            p("folder:node"),
            Some(Node::And(vec![Node::Leaf(Leaf::Folder(true)), text("node", false)]))
        );
        assert_eq!(p("bogus:1"), Some(text("bogus:1", false)));
        assert!(parse("size:abc", &SearchOptions::default()).is_err());
    }

    #[test]
    fn dates_and_sizes() {
        let (a, b) = parse_date("2024").unwrap();
        assert!(a < b);
        let (c, d) = parse_date("2024-02").unwrap();
        assert!(c >= a && d <= b);
        assert_eq!(parse_size("1.5kb"), Some((1536, 1536)));
        assert!(parse_date("ultimos7dias").is_some());
        assert!(parse_date("xyz").is_none());
        assert_eq!(parse_date("0001"), Some((1, 0)));
        assert_eq!(parse_date("last9223372036854775807years"), Some((0, u64::MAX)));
        assert!(!parse_range("<0", parse_size).unwrap().contains(0));
        assert!(!parse_range(">18446744073709551615", parse_size).unwrap().contains(u64::MAX));
    }

    #[test]
    fn malformed_or_deep_groups_are_rejected() {
        let opts = SearchOptions::default();
        for query in ["a> b", "<a", "\"a", "<>", "a |", "| a", "!!", &"<".repeat(65)] {
            assert!(parse(query, &opts).is_err());
        }
    }

    #[test]
    fn date_range_handles_daylight_saving_at_midnight() {
        let timezone = TimeZone::get("America/Sao_Paulo").unwrap();
        let date = Date::new(2018, 11, 4).unwrap();
        let (start, end) = days_range(date, date.tomorrow().unwrap(), &timezone).unwrap();
        assert_eq!(end - start + 1, 23 * 3600 * 10_000_000);
    }

    #[test]
    fn wildcard() {
        let re = regex::Regex::new(&wildcard_to_regex("*.mp3", false)).unwrap();
        assert!(re.is_match("Song.MP3"));
        assert!(!re.is_match("a.mp3x"));
    }
}
