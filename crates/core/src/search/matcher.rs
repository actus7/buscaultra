use std::cell::OnceCell;
use std::collections::HashSet;

use memchr::memmem::Finder;
use regex::Regex;

use crate::index::{DirCache, Entry, Volume};
use crate::query::{self, Leaf, Node, ParseError, Range};

use super::ContentTerm;

// ---------------------------------------------------------------- matcher

pub(super) enum M {
    And(Vec<M>),
    Or(Vec<M>),
    Not(Box<M>),
    True,
    Sub {
        finder: Box<Finder<'static>>,
        case: bool,
        path: bool,
    },
    Re {
        re: Regex,
        path: bool,
    },
    Folder(bool),
    Ext(HashSet<String>),
    Size(Range),
    Modified(Range),
    Created(Range),
    Attrib(u32),
    Parent(String),
    Depth(Range),
    Len(Range),
    Start {
        text: String,
        case: bool,
    },
    End {
        text: String,
        case: bool,
    },
}

#[derive(Default)]
pub(super) struct Needs {
    pub(super) dirs: bool,
    pub(super) content: Vec<ContentTerm>,
    pub(super) dupe: bool,
}

pub(super) fn compile(n: &Node, needs: &mut Needs, global_filters: bool) -> Result<M, ParseError> {
    Ok(match n {
        Node::And(v) => {
            let mut parts: Vec<M> = v
                .iter()
                .map(|c| compile(c, needs, global_filters))
                .collect::<Result<_, _>>()?;
            // Avalia primeiro os testes baratos (E é comutativo).
            parts.sort_by_key(M::cost);
            M::And(parts)
        }
        Node::Or(v) => M::Or(
            v.iter()
                .map(|c| compile(c, needs, false))
                .collect::<Result<_, _>>()?,
        ),
        Node::Not(c) => M::Not(Box::new(compile(c, needs, false)?)),
        Node::Leaf(l) => match l {
            Leaf::Text(t) => {
                if t.path {
                    needs.dirs = true;
                }
                let is_wild = !t.regex && (t.text.contains('*') || t.text.contains('?'));
                if is_wild && !t.whole_word && !t.path {
                    if let Some(m) = simple_wildcard(&t.text, t.case) {
                        return Ok(m);
                    }
                }
                if t.regex || is_wild || t.whole_word {
                    let pat = if t.regex {
                        if t.case {
                            t.text.clone()
                        } else {
                            format!("(?i){}", t.text)
                        }
                    } else if is_wild {
                        query::wildcard_to_regex(&t.text, t.case)
                    } else {
                        format!(
                            "{}\\b{}\\b",
                            if t.case { "" } else { "(?i)" },
                            regex::escape(&t.text)
                        )
                    };
                    let re = Regex::new(&pat)
                        .map_err(|e| ParseError(format!("Expressão regular inválida: {e}")))?;
                    M::Re { re, path: t.path }
                } else {
                    let needle = if t.case {
                        t.text.clone()
                    } else {
                        t.text.to_lowercase()
                    };
                    M::Sub {
                        finder: Box::new(Finder::new(needle.as_bytes()).into_owned()),
                        case: t.case,
                        path: t.path,
                    }
                }
            }
            Leaf::Folder(f) => M::Folder(*f),
            Leaf::Ext(v) => M::Ext(v.iter().cloned().collect()),
            Leaf::Size(r) => M::Size(*r),
            Leaf::Modified(r) => M::Modified(*r),
            Leaf::Created(r) => M::Created(*r),
            Leaf::Attrib(a) => M::Attrib(*a),
            Leaf::Parent(p) => {
                needs.dirs = true;
                M::Parent(p.clone())
            }
            Leaf::Depth(r) => {
                needs.dirs = true;
                M::Depth(*r)
            }
            Leaf::Len(r) => M::Len(*r),
            Leaf::StartWith { text, case } => M::Start {
                text: if *case {
                    text.clone()
                } else {
                    text.to_lowercase()
                },
                case: *case,
            },
            Leaf::EndWith { text, case } => M::End {
                text: if *case {
                    text.clone()
                } else {
                    text.to_lowercase()
                },
                case: *case,
            },
            Leaf::Content { text, case } => {
                if !global_filters {
                    return Err(ParseError(
                        "Use content: como filtro combinado com E, fora de OU ou NÃO".into(),
                    ));
                }
                needs.content.push(ContentTerm {
                    text: text.clone(),
                    case: *case,
                });
                M::True
            }
            Leaf::Dupe => {
                if !global_filters {
                    return Err(ParseError(
                        "Use dupe: como filtro combinado com E, fora de OU ou NÃO".into(),
                    ));
                }
                needs.dupe = true;
                M::True
            }
        },
    })
}

/// `*abc` / `abc*` / `*abc*` / `*` sem regex (o caso mais comum, ex.: `*.pdf`).
fn simple_wildcard(text: &str, case: bool) -> Option<M> {
    if text.contains('?') {
        return None;
    }
    let (starts, ends) = (text.starts_with('*'), text.ends_with('*'));
    let lit = text.trim_matches('*');
    if lit.contains('*') {
        return None;
    }
    let lit = if case {
        lit.to_string()
    } else {
        lit.to_lowercase()
    };
    Some(match (starts, ends) {
        _ if lit.is_empty() => M::True,
        (true, true) => M::Sub {
            finder: Box::new(Finder::new(lit.as_bytes()).into_owned()),
            case,
            path: false,
        },
        (true, false) => M::End { text: lit, case },
        (false, true) => M::Start { text: lit, case },
        (false, false) => return None,
    })
}

pub(super) struct Item<'a> {
    pub(super) vol: &'a Volume,
    pub(super) idx: u32,
    pub(super) e: &'a Entry,
    pub(super) dirs: Option<&'a DirCache>,
    pub(super) full_lower: OnceCell<String>,
    pub(super) full: OnceCell<String>,
}

impl Item<'_> {
    fn name(&self) -> &str {
        self.vol.name(self.e)
    }
    fn lower(&self) -> &str {
        self.vol.lower(self.e)
    }
    fn full_lower(&self) -> &str {
        self.full_lower.get_or_init(|| {
            let dir = self
                .dirs
                .and_then(|d| d.lower_path(self.e.parent))
                .unwrap_or("");
            let mut s = String::with_capacity(dir.len() + 1 + self.lower().len());
            s.push_str(dir);
            s.push('\\');
            s.push_str(self.lower());
            s
        })
    }
    fn full(&self) -> &str {
        self.full
            .get_or_init(|| self.vol.full_path(self.idx).unwrap_or_default())
    }
}

pub(super) fn ext_of(lower_name: &str) -> &str {
    match lower_name.rfind('.') {
        Some(p) if p > 0 => &lower_name[p + 1..],
        _ => "",
    }
}

impl M {
    /// Custo relativo de avaliação (para ordenar termos de um E).
    fn cost(&self) -> u8 {
        match self {
            M::True | M::Folder(_) | M::Size(_) | M::Modified(_) | M::Created(_) | M::Attrib(_) => {
                0
            }
            M::Ext(_) | M::Start { .. } | M::End { .. } | M::Len(_) => 1,
            M::Sub { path: false, .. } => 2,
            M::Depth(_) | M::Parent(_) => 3,
            M::Re { path: false, .. } => 4,
            M::Sub { path: true, .. } => 5,
            M::Not(m) => m.cost(),
            M::And(v) | M::Or(v) => v.iter().map(M::cost).max().unwrap_or(0) + 1,
            M::Re { path: true, .. } => 7,
        }
    }

    pub(super) fn eval(&self, it: &Item) -> bool {
        match self {
            M::And(v) => v.iter().all(|m| m.eval(it)),
            M::Or(v) => v.iter().any(|m| m.eval(it)),
            M::Not(m) => !m.eval(it),
            M::True => true,
            M::Sub { finder, case, path } => {
                let hay = match (path, case) {
                    (false, false) => it.lower(),
                    (false, true) => it.name(),
                    (true, false) => it.full_lower(),
                    (true, true) => it.full(),
                };
                finder.find(hay.as_bytes()).is_some()
            }
            M::Re { re, path } => re.is_match(if *path { it.full() } else { it.name() }),
            M::Folder(f) => it.e.is_dir() == *f,
            M::Ext(set) => !it.e.is_dir() && set.contains(ext_of(it.lower())),
            M::Size(r) => !it.e.is_dir() && r.contains(it.e.size),
            M::Modified(r) => r.contains(it.e.mtime),
            M::Created(r) => r.contains(it.e.ctime),
            M::Attrib(a) => it.e.attrs & a == *a,
            M::Parent(p) => it.dirs.and_then(|d| d.lower_path(it.e.parent)) == Some(p.as_str()),
            M::Depth(r) => r.contains(it.dirs.map_or(0, |d| d.depth(it.e.parent)) as u64 + 1),
            M::Len(r) => r.contains(it.name().chars().count() as u64),
            M::Start { text, case } => {
                if *case { it.name() } else { it.lower() }.starts_with(text.as_str())
            }
            M::End { text, case } => {
                if *case { it.name() } else { it.lower() }.ends_with(text.as_str())
            }
        }
    }
}
