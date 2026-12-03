//! Modo "buscar dentro dos arquivos": o texto digitado vira `content:"…"` e os
//! termos que parecem filtros (`ext:txt`, `C:\pasta`, `*.log`) continuam
//! filtrando por nome.

use std::sync::OnceLock;

use regex::Regex;

pub struct ContentQuery {
    /// Consulta para o serviço, ou `""` se não houver texto para procurar.
    pub query: String,
    /// Há algum filtro digitado que restringe os arquivos lidos.
    pub has_filter: bool,
    /// Texto procurado dentro dos arquivos (sem os filtros), para destacar na prévia.
    pub phrase: String,
}

struct Patterns {
    token: Regex,
    filter: Regex,
    type_filter: Regex,
    absolute: Regex,
    phrase: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| Patterns {
        token: Regex::new(r#"(?:[^\s"]|"(?:[^"]|"")*")+"#).expect("regex"),
        filter: Regex::new(r"(?i)^!?(?:ext|extensao|size|tamanho|dm|datemodified|modificado|dc|datecreated|criado|parent|infolder|nasubpasta|pai|path|caminho|depth|profundidade|len|attrib|attributes|atributos):.+$").expect("regex"),
        type_filter: Regex::new(r"(?i)^!?(?:files?|folders?|arquivos?|pastas?|audio|musica|video|pic|imagem|doc|documento|zip|exe):$").expect("regex"),
        absolute: Regex::new(r#"(?i)^!?"?(?:[a-z]:[\\/]|[\\/]{2})"#).expect("regex"),
        phrase: Regex::new(r#""((?:[^"]|"")*)""#).expect("regex"),
    })
}

/// Curinga com ao menos uma letra/dígito e sem aspas nem espaços (`*.log`, `relat??`).
fn is_wildcard(token: &str) -> bool {
    !token.contains('"') && token.contains(['*', '?']) && token.chars().any(char::is_alphanumeric)
}

pub fn to_content_query(text: &str) -> ContentQuery {
    let p = patterns();
    let mut filters = Vec::new();
    let mut terms = Vec::new();
    for m in p.token.find_iter(text) {
        let token = m.as_str();
        if p.filter.is_match(token) || p.type_filter.is_match(token) || p.absolute.is_match(token) || is_wildcard(token) {
            filters.push(token.to_string());
        } else {
            terms.push(p.phrase.replace_all(token, |c: &regex::Captures| c[1].replace("\"\"", "\"")).into_owned());
        }
    }
    let phrase = terms.join(" ");
    let phrase = phrase.trim();
    let query = if phrase.is_empty() {
        String::new()
    } else {
        std::iter::once(format!("content:\"{}\"", phrase.replace('"', "\"\""))).chain(filters.iter().cloned()).collect::<Vec<_>>().join(" ")
    };
    ContentQuery { query, has_filter: !filters.is_empty(), phrase: phrase.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_becomes_content_phrase() {
        let q = to_content_query("nota fiscal");
        assert_eq!(q.query, r#"content:"nota fiscal""#);
        assert!(!q.has_filter);
    }

    #[test]
    fn filters_stay_as_name_filters() {
        let q = to_content_query(r"senha ext:txt C:\projetos *.log doc:");
        assert_eq!(q.query, r#"content:"senha" ext:txt C:\projetos *.log doc:"#);
        assert!(q.has_filter);
    }

    #[test]
    fn quoted_phrases_are_unwrapped_and_quotes_escaped() {
        let q = to_content_query(r#""diz ""oi""" fim"#);
        assert_eq!(q.query, r#"content:"diz ""oi"" fim""#);
    }

    #[test]
    fn only_filters_means_nothing_to_search() {
        let q = to_content_query("ext:txt");
        assert_eq!(q.query, "");
        assert!(q.has_filter);
    }

    #[test]
    fn lone_wildcard_without_letters_is_text() {
        assert_eq!(to_content_query("*").query, r#"content:"*""#);
    }
}
