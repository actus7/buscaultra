//! Protocolo do helper `buscaultra-handles`: uma linha JSON por evento na saída padrão.
//! Compartilhado pelos dois lados (o helper escreve, a GUI lê).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Line {
    /// Processo com handles para o alvo. `count` handles; `file` é um dos caminhos achados.
    Hit {
        pid: u32,
        birth: u64,
        image: String,
        file: String,
        count: usize,
    },
    /// Varredura concluída: handles conferidos e processos que não puderam ser abertos.
    Done { checked: usize, denied: usize },
}

/// Lê uma linha do helper. Linha que não é protocolo (ruído) vira `None`.
pub fn parse(line: &str) -> Option<Line> {
    serde_json::from_str(line.trim()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hit_and_done_lines() {
        let hit = r#"{"kind":"hit","pid":12,"birth":99,"image":"C:\\a.exe","file":"C:\\x.txt","count":3}"#;
        assert_eq!(
            parse(hit),
            Some(Line::Hit {
                pid: 12,
                birth: 99,
                image: r"C:\a.exe".into(),
                file: r"C:\x.txt".into(),
                count: 3
            })
        );
        assert_eq!(
            parse(r#"{"kind":"done","checked":5,"denied":1}"#),
            Some(Line::Done {
                checked: 5,
                denied: 1
            })
        );
    }

    #[test]
    fn ignores_noise() {
        assert_eq!(parse("erro qualquer do Windows"), None);
        assert_eq!(parse(""), None);
    }
}
