//! Registro do dono autorizado: `%ProgramData%\BuscaUltra\owner.sid`. Gravado
//! pela instalação (`install`), lido pelo serviço a cada pedido privilegiado.
//! A pasta de dados é protegida (SYSTEM/Administradores, herdado pelo arquivo),
//! então o arquivo não pode ser trocado por um usuário comum.

use std::io;
use std::path::PathBuf;

use buscaultra_core::config::ServiceConfig;

const OWNER_FILE: &str = "owner.sid";
/// Tamanho máximo de um SID em texto (SDDL); acima disso o arquivo é inválido.
const MAX_SID_TEXT: usize = 184;

fn path() -> PathBuf {
    ServiceConfig::dir().join(OWNER_FILE)
}

/// Formato "S-1-..." com dígitos e hífens. Não confere a conta: o SID só é comparado.
pub fn is_valid_sid(text: &str) -> bool {
    text.len() <= MAX_SID_TEXT
        && text.starts_with("S-1-")
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'-' || b == b'S')
}

/// SID do dono, ou `None` se o registro não existe ou é inválido (aí só admin elevado é autorizado).
pub fn read() -> Option<String> {
    let text = std::fs::read_to_string(path()).ok()?;
    let text = text.trim();
    is_valid_sid(text).then(|| text.to_string())
}

/// Grava o dono. Apaga o arquivo antes: assim ele herda o ACL da pasta protegida
/// em vez de manter um ACL antigo. Quem chama deve ter protegido a pasta antes.
pub fn write(sid: &str) -> io::Result<()> {
    if !is_valid_sid(sid) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "SID do dono inválido",
        ));
    }
    remove()?;
    std::fs::write(path(), sid)
}

/// Remove o registro (desinstalação). Ausente não é erro.
pub fn remove() -> io::Result<()> {
    match std::fs::remove_file(path()) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_well_formed_sids_only() {
        assert!(is_valid_sid("S-1-5-21-1-2-3-1001"));
        assert!(!is_valid_sid(""));
        assert!(!is_valid_sid("S-1-5-21-1-2-3-1001\r\nX"));
        assert!(!is_valid_sid("administrator"));
        assert!(
            !is_valid_sid(&format!("S-1-{}", "5-".repeat(100))),
            "passa do limite"
        );
    }
}
