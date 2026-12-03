//! Símbolos (definições) e referências de um arquivo, via tree-sitter.
//!
//! As definições vêm do `tags.scm` da gramática (o mesmo da navegação de código
//! do GitHub). As referências são todas as ocorrências da palavra inteira que a
//! árvore diz serem código (fora de comentários e textos); o `tags.scm` só dá o
//! tipo (`call`, `implementation`...) quando reconhece a construção.

use std::collections::HashMap;
use std::ops::Range;

use tree_sitter::{Node, Parser, StreamingIterator, Tree};

use crate::lang::Lang;

/// Uma definição: função, método, classe, interface, módulo...
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    /// `function`, `method`, `class`, `interface`, `module`, `macro`, `constant`...
    pub kind: String,
    /// Bytes do nó inteiro (corpo incluído).
    pub range: Range<usize>,
    /// Byte onde começa o nome.
    pub name_at: usize,
    /// Linhas (1-based) do nome, do início e do fim do nó.
    pub line: usize,
    pub start_line: usize,
    pub end_line: usize,
    /// Primeira linha do nó, aparada.
    pub signature: String,
}

/// Uma ocorrência de um nome no código.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub line: usize,
    pub column: usize,
    /// `call`, `implementation`, `class`... (do `tags.scm`) ou `use`.
    pub kind: String,
    /// Definição mais interna que contém a ocorrência (índice em `symbols`).
    pub enclosing: Option<usize>,
    /// A linha inteira, aparada.
    pub text: String,
}

pub struct Parsed {
    pub lang: Lang,
    pub text: String,
    tree: Tree,
    line_starts: Vec<usize>,
    pub symbols: Vec<Symbol>,
    /// Início do nome -> tipo de referência reconhecido pelo `tags.scm`.
    tagged_refs: HashMap<usize, String>,
}

const MAX_LINE: usize = 200;

/// Linha aparada e encurtada para caber na saída.
pub fn clip(line: &str) -> String {
    let t = line.trim();
    match t.char_indices().nth(MAX_LINE) {
        Some((i, _)) => format!("{}…", &t[..i]),
        None => t.to_owned(),
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// O nó (folha) nesta posição é código, não comentário nem texto?
fn in_code(root: Node, at: Range<usize>) -> bool {
    let Some(node) = root.descendant_for_byte_range(at.start, at.end) else { return true };
    let k = node.kind();
    !(k.contains("comment") || k.contains("string") || k.contains("char_literal"))
}

/// Nós que só qualificam um nome (`a::b`, `a.b`): sobe por eles até a construção de fora.
const QUALIFIERS: &[&str] = &[
    "scoped_identifier", "field_expression", "member_expression", "attribute", "selector_expression",
    "member_access_expression", "qualified_name", "generic_function", "generic_name", "field_access",
];

/// O nome nesta posição é o alvo de uma chamada (`f()`, `a::f()`, `obj.f()`, `new F()`)?
fn is_call(root: Node, at: Range<usize>) -> bool {
    let Some(mut node) = root.descendant_for_byte_range(at.start, at.end) else { return false };
    let is_field = |parent: Node, node: Node, fields: &[&str]| {
        fields.iter().any(|f| parent.child_by_field_name(f).is_some_and(|c| c.id() == node.id()))
    };
    while let Some(parent) = node.parent() {
        if QUALIFIERS.contains(&parent.kind()) {
            // Só o último segmento (`b` em `a::b`/`a.b`) é chamado; `a` é caminho ou objeto.
            if !is_field(parent, node, &["name", "field", "property", "attribute", "function"]) {
                return false;
            }
            node = parent;
            continue;
        }
        let k = parent.kind();
        if !(k.contains("call") || k.contains("invocation") || k == "new_expression" || k == "object_creation_expression") {
            return false;
        }
        return is_field(parent, node, &["function", "name", "constructor", "type"]);
    }
    false
}

pub fn parse(lang: Lang, text: String) -> Option<Parsed> {
    let mut parser = Parser::new();
    parser.set_language(&lang.language()).ok()?;
    let tree = parser.parse(&text, None)?;
    let line_starts: Vec<usize> =
        std::iter::once(0).chain(memchr::memchr_iter(b'\n', text.as_bytes()).map(|i| i + 1)).collect();
    let mut p = Parsed { lang, text, tree, line_starts, symbols: Vec::new(), tagged_refs: HashMap::new() };
    p.collect_tags();
    Some(p)
}

impl Parsed {
    /// Linha 1-based do byte.
    pub fn line_of(&self, byte: usize) -> usize {
        self.line_starts.partition_point(|&s| s <= byte)
    }

    /// Texto da linha (1-based), sem a quebra.
    pub fn line_text(&self, line: usize) -> &str {
        let start = self.line_starts.get(line.wrapping_sub(1)).copied().unwrap_or(self.text.len());
        let end = self.line_starts.get(line).map_or(self.text.len(), |&e| e);
        self.text[start..end].trim_end_matches(['\n', '\r'])
    }

    fn collect_tags(&mut self) {
        let Some(query) = self.lang.tags_query() else { return };
        let names = query.capture_names();
        let mut cursor = tree_sitter::QueryCursor::new();
        let mut seen: HashMap<(usize, usize), ()> = HashMap::new();
        let mut found = Vec::new();
        let mut refs = HashMap::new();
        let mut matches = cursor.matches(query, self.tree.root_node(), self.text.as_bytes());
        while let Some(m) = matches.next() {
            let mut name = None;
            let mut tag = None;
            for c in m.captures() {
                let cap = names[c.index as usize];
                if cap == "name" {
                    name = Some(c.node);
                } else if let Some(kind) = cap.strip_prefix("definition.") {
                    tag = Some((true, kind, c.node));
                } else if let Some(kind) = cap.strip_prefix("reference.") {
                    tag = Some((false, kind, c.node));
                }
            }
            let (Some(name), Some((is_def, kind, node))) = (name, tag) else { continue };
            if !is_def {
                refs.insert(name.start_byte(), kind.to_owned());
                continue;
            }
            // O mesmo nó casa com mais de um padrão (ex.: método e função em Rust): vale o primeiro.
            if seen.insert((node.start_byte(), name.start_byte()), ()).is_some() {
                continue;
            }
            // Em Rust, `fn` dentro de `mod x { }` também cai no padrão de método (corpo é `declaration_list`).
            let in_mod = node.parent().and_then(|p| p.parent()).is_some_and(|g| g.kind() == "mod_item");
            // Em Python, `def` dentro de classe também é só `function` no tags.scm.
            let in_class = node.parent().and_then(|p| p.parent()).is_some_and(|g| g.kind().contains("class"));
            let kind = match kind {
                "method" if in_mod => "function",
                "function" if in_class => "method",
                k => k,
            };
            found.push((kind.to_owned(), node.byte_range(), name.byte_range()));
        }
        drop(matches);
        self.tagged_refs = refs;
        self.symbols = found
            .into_iter()
            .map(|(kind, range, name)| {
                let start_line = self.line_of(range.start);
                Symbol {
                    name: self.text[name.clone()].to_owned(),
                    kind,
                    line: self.line_of(name.start),
                    start_line,
                    end_line: self.line_of(range.end.saturating_sub(1).max(range.start)),
                    signature: clip(self.line_text(start_line)),
                    name_at: name.start,
                    range,
                }
            })
            .collect();
        self.symbols.sort_by_key(|s| (s.range.start, std::cmp::Reverse(s.range.end)));
    }

    /// Definição mais interna que contém o byte.
    pub fn enclosing(&self, byte: usize) -> Option<usize> {
        self.symbols
            .iter()
            .enumerate()
            .filter(|(_, s)| s.range.contains(&byte))
            .min_by_key(|(_, s)| s.range.len())
            .map(|(i, _)| i)
    }

    /// Classe/interface que contém a definição `i` (o "dono" de um método).
    pub fn owner(&self, i: usize) -> Option<&Symbol> {
        let s = &self.symbols[i];
        self.symbols
            .iter()
            .filter(|o| o.range != s.range && o.range.start <= s.range.start && s.range.end <= o.range.end)
            .filter(|o| matches!(o.kind.as_str(), "class" | "interface"))
            .min_by_key(|o| o.range.len())
    }

    /// Ocorrências de `name` (palavra inteira) no código, sem as definições.
    pub fn references(&self, name: &str) -> Vec<Reference> {
        if name.is_empty() {
            return Vec::new();
        }
        let root = self.tree.root_node();
        let defs: Vec<usize> = self.symbols.iter().filter(|s| s.name == name).map(|s| s.name_at).collect();
        self.text
            .match_indices(name)
            .filter(|(at, _)| {
                let before = self.text[..*at].chars().next_back();
                let after = self.text[at + name.len()..].chars().next();
                !before.is_some_and(is_word) && !after.is_some_and(is_word)
            })
            .map(|(at, _)| at)
            .filter(|at| !defs.contains(at) && in_code(root, *at..at + name.len()))
            .map(|at| {
                let line = self.line_of(at);
                Reference {
                    line,
                    column: at - self.line_starts[line - 1] + 1,
                    kind: self.tagged_refs.get(&at).cloned().unwrap_or_else(|| {
                        if is_call(root, at..at + name.len()) { "call" } else { "use" }.into()
                    }),
                    enclosing: self.enclosing(at),
                    text: clip(self.line_text(line)),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(p: &Parsed) -> Vec<(String, String, usize)> {
        p.symbols.iter().map(|s| (s.name.clone(), s.kind.clone(), s.line)).collect()
    }

    #[test]
    fn rust_definitions_references_and_enclosing() {
        let src = "struct Slot;\n\nimpl Slot {\n    fn acquire() -> Option<Self> {\n        helper(); // helper here is a comment\n        None\n    }\n}\n\nfn helper() {\n    let s = \"helper\";\n    Slot::acquire();\n}\n";
        let p = parse(Lang::Rust, src.into()).unwrap();
        let k = kinds(&p);
        assert!(k.contains(&("Slot".into(), "class".into(), 1)));
        assert!(k.contains(&("acquire".into(), "method".into(), 4)));
        assert!(k.contains(&("helper".into(), "function".into(), 10)));
        assert!(!k.iter().any(|(n, kind, _)| n == "acquire" && kind == "function"), "método não duplica como função");

        let refs = p.references("helper");
        assert_eq!(refs.len(), 1, "comentário, texto e a própria definição ficam de fora: {refs:?}");
        assert_eq!((refs[0].line, refs[0].kind.as_str()), (5, "call"));
        assert_eq!(p.symbols[refs[0].enclosing.unwrap()].name, "acquire");

        let acq = p.references("acquire");
        assert_eq!(acq.len(), 1);
        assert_eq!(p.symbols[acq[0].enclosing.unwrap()].name, "helper");
        assert_eq!(p.symbols.iter().find(|s| s.name == "acquire").unwrap().end_line, 7);
        assert_eq!(acq[0].kind, "call", "Slot::acquire() é chamada mesmo sem o tags.scm cobrir");
        let m = parse(Lang::Rust, "mod tests {
    fn t() {}
}
".into()).unwrap();
        assert_eq!(kinds(&m)[1], ("t".into(), "function".into(), 2));
        let slot = p.references("Slot");
        assert!(slot.iter().all(|r| r.kind != "call"), "{slot:?}");
    }

    #[test]
    fn other_languages_find_definitions() {
        let cases: [(Lang, &str, &str); 7] = [
            (Lang::TypeScript, "export class Repo {\n  find(id: number) { return load(id); }\n}\ninterface Item { id: number }\n", "Repo"),
            (Lang::Tsx, "export function App() { return <div/>; }\n", "App"),
            (Lang::JavaScript, "function load(id) { return id; }\nconst x = load(1);\n", "load"),
            (Lang::Python, "class Repo:\n    def find(self, id):\n        return load(id)\n", "find"),
            (Lang::CSharp, "namespace A { public class Repo { public int Find(int id) { return id; } } }\n", "Find"),
            (Lang::Go, "package main\nfunc Load(id int) int { return id }\n", "Load"),
            (Lang::Java, "class Repo { int find(int id) { return id; } }\n", "find"),
        ];
        for (lang, src, name) in cases {
            let p = parse(lang, src.into()).unwrap();
            assert!(p.symbols.iter().any(|s| s.name == name), "{}: {:?}", lang.name(), kinds(&p));
        }
        let java = parse(Lang::Java, "class A { void f() { repo.find(1); new Repo(); } }
".into()).unwrap();
        assert_eq!(java.references("find")[0].kind, "call");
        let cls = parse(Lang::Python, "class Repo:\n    def find(self):\n        pass\n".into()).unwrap();
        assert_eq!(cls.symbols[1].kind, "method");
        assert_eq!(cls.owner(1).map(|o| o.name.as_str()), Some("Repo"));
        assert_eq!(cls.owner(0), None);
        let py = parse(Lang::Python, "import m
m.load(1)
x = m.load
".into()).unwrap();
        let kinds: Vec<_> = py.references("load").into_iter().map(|r| r.kind).collect();
        assert_eq!(kinds, ["call", "use"]);
        let js = parse(Lang::JavaScript, "function load(id) { return id; }\nconst x = load(1);\n".into()).unwrap();
        let r = js.references("load");
        assert_eq!((r.len(), r[0].line, r[0].kind.as_str()), (1, 2, "call"));
    }

    #[test]
    fn clips_long_lines() {
        assert_eq!(clip("  a  "), "a");
        assert_eq!(clip(&"x".repeat(500)).chars().count(), MAX_LINE + 1);
    }
}
