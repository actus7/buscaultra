//! Linguagens com análise sintática (tree-sitter) e suas consultas de tags.

use std::path::Path;
use std::sync::OnceLock;

use tree_sitter::{Language, Query};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    Rust,
    TypeScript,
    Tsx,
    JavaScript,
    Python,
    CSharp,
    Go,
    Java,
}

const COUNT: usize = 8;

impl Lang {
    /// Pela extensão do arquivo.
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "rs" => Self::Rust,
            "ts" | "mts" | "cts" => Self::TypeScript,
            "tsx" => Self::Tsx,
            "js" | "mjs" | "cjs" | "jsx" => Self::JavaScript,
            "py" | "pyi" => Self::Python,
            "cs" => Self::CSharp,
            "go" => Self::Go,
            "java" => Self::Java,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::TypeScript => "TypeScript",
            Self::Tsx => "TSX",
            Self::JavaScript => "JavaScript",
            Self::Python => "Python",
            Self::CSharp => "C#",
            Self::Go => "Go",
            Self::Java => "Java",
        }
    }

    pub fn language(self) -> Language {
        match self {
            Self::Rust => tree_sitter_rust::LANGUAGE.into(),
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Self::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Self::Python => tree_sitter_python::LANGUAGE.into(),
            Self::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
            Self::Go => tree_sitter_go::LANGUAGE.into(),
            Self::Java => tree_sitter_java::LANGUAGE.into(),
        }
    }

    /// O `tags.scm` do TypeScript só cobre o que o JavaScript não tem (o
    /// tree-sitter CLI também junta os dois).
    fn tags_source(self) -> String {
        match self {
            Self::Rust => tree_sitter_rust::TAGS_QUERY.into(),
            Self::TypeScript | Self::Tsx => {
                format!("{}\n{}", tree_sitter_javascript::TAGS_QUERY, tree_sitter_typescript::TAGS_QUERY)
            }
            Self::JavaScript => tree_sitter_javascript::TAGS_QUERY.into(),
            Self::Python => tree_sitter_python::TAGS_QUERY.into(),
            Self::CSharp => tree_sitter_c_sharp::TAGS_QUERY.into(),
            Self::Go => tree_sitter_go::TAGS_QUERY.into(),
            Self::Java => tree_sitter_java::TAGS_QUERY.into(),
        }
    }

    /// Consulta de tags compilada uma vez por processo.
    pub fn tags_query(self) -> Option<&'static Query> {
        static QUERIES: [OnceLock<Option<Query>>; COUNT] = [const { OnceLock::new() }; COUNT];
        QUERIES[self as usize].get_or_init(|| Query::new(&self.language(), &self.tags_source()).ok()).as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_compiles_its_tags_query() {
        for lang in [Lang::Rust, Lang::TypeScript, Lang::Tsx, Lang::JavaScript, Lang::Python, Lang::CSharp, Lang::Go, Lang::Java] {
            assert!(lang.tags_query().is_some(), "{}", lang.name());
        }
        assert_eq!(Lang::from_path(Path::new(r"C:\a\B.TSX")), Some(Lang::Tsx));
        assert_eq!(Lang::from_path(Path::new("x.txt")), None);
    }
}
