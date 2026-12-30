//! Ações sobre arquivos pelo shell do Windows (Lixeira, mover, copiar, renomear), compartilhadas
//! pela interface e pelo MCP. Nenhuma sobrescreve um item existente.

use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS};
use windows::Win32::UI::Shell::{
    SHFileOperationW, FILEOPERATION_FLAGS, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOCONFIRMMKDIR, FOF_NOERRORUI, FOF_RENAMEONCOLLISION,
    FOF_SILENT, FOF_WANTNUKEWARNING, FO_COPY, FO_DELETE, FO_MOVE, SHFILEOPSTRUCTW,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Caminho absoluto de disco ou rede, sem curingas (o shell os expandiria).
pub fn literal_file_path(path: &str) -> bool {
    use std::path::{Component, Prefix};

    let rest = path.strip_prefix(r"\\?\").unwrap_or(path);
    let path = Path::new(path);
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(
            prefix.kind(), Prefix::Disk(_) | Prefix::UNC(_, _) | Prefix::VerbatimDisk(_) | Prefix::VerbatimUNC(_, _)
        ))
        && !rest.contains(['\0', '*', '?', '"'])
}

/// Lista de caminhos no formato "a\0b\0\0" exigido por SHFileOperation/CF_HDROP.
pub fn multi_sz(paths: &[String]) -> Vec<u16> {
    let mut v: Vec<u16> = Vec::new();
    for p in paths {
        v.extend(p.encode_utf16());
        v.push(0);
    }
    v.push(0);
    v
}

/// Falha de `delete`. `locked`: arquivo em uso ou sem permissão, então cabe a exclusão forçada.
#[derive(Debug, PartialEq, Eq)]
pub struct DeleteFailure {
    pub locked: bool,
    pub message: String,
}

/// Traduz o código de retorno de `SHFileOperationW` (`DE_*` do shellapi.h, ou um código do
/// Win32 quando o shell repassa um). Só o "acesso negado da origem" vira "em uso".
fn delete_failure(code: i32) -> DeleteFailure {
    const DE_ACCESSDENIEDSRC: i32 = 0x78;
    const DE_FILENAMETOOLONG: i32 = 0x81;
    const DE_INVALIDFILES: i32 = 0x7C;
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    let (locked, message) = match code {
        DE_ACCESSDENIEDSRC | ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION => {
            (true, "Arquivo em uso ou sem permissão para excluir.".to_string())
        }
        DE_FILENAMETOOLONG => (false, "Nome do caminho longo demais.".into()),
        DE_INVALIDFILES => (false, "Caminho inválido para excluir.".into()),
        other => (false, format!("O Windows não conseguiu excluir (código {other:#x}).")),
    };
    DeleteFailure { locked, message }
}

/// Uma operação do shell. `Ok(false)`: o usuário cancelou um aviso do Windows. `Err`: código do shell.
fn operate(func: u32, from: &[String], to: Option<&str>, flags: FILEOPERATION_FLAGS) -> Result<bool, i32> {
    let from = multi_sz(from);
    let to = to.map(|t| multi_sz(&[t.to_owned()]));
    let mut op = SHFILEOPSTRUCTW {
        wFunc: func,
        pFrom: PCWSTR(from.as_ptr()),
        pTo: to.as_ref().map_or(PCWSTR::null(), |t| PCWSTR(t.as_ptr())),
        fFlags: flags.0 as u16,
        ..Default::default()
    };
    // SAFETY: estrutura preenchida corretamente; `from` e `to` vivem durante a chamada.
    match unsafe { SHFileOperationW(&mut op) } {
        0 => Ok(!op.fAnyOperationsAborted.as_bool()),
        code => Err(code),
    }
}

fn valid_items(paths: &[String]) -> bool {
    !paths.is_empty() && paths.iter().all(|path| literal_file_path(path) && Path::new(path).file_name().is_some())
}

/// Exclui (para a Lixeira, salvo `permanent`). A confirmação é feita pela interface.
pub fn delete(paths: &[String], permanent: bool) -> Result<bool, DeleteFailure> {
    delete_with(paths, if permanent { FOF_NOCONFIRMATION } else { FOF_ALLOWUNDO | FOF_WANTNUKEWARNING })
}

/// Como [`delete`], sem janelas de andamento nem de erro. O único aviso que resta é o do Windows
/// quando o item não cabe na Lixeira e seria apagado de vez: quem decide é o usuário.
pub fn delete_quiet(paths: &[String], permanent: bool) -> Result<bool, DeleteFailure> {
    let quiet = FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT;
    delete_with(paths, if permanent { quiet } else { quiet | FOF_ALLOWUNDO | FOF_WANTNUKEWARNING })
}

fn delete_with(paths: &[String], flags: FILEOPERATION_FLAGS) -> Result<bool, DeleteFailure> {
    if !valid_items(paths) {
        return Err(DeleteFailure { locked: false, message: "Lista de caminhos inválida".into() });
    }
    operate(FO_DELETE, paths, None, flags).map_err(delete_failure)
}

/// Move (ou copia) os itens para dentro da pasta `dest`, que precisa existir. Recusa quando já há
/// um item com o mesmo nome lá: nada é sobrescrito nem mesclado.
pub fn transfer(paths: &[String], dest: &str, copy: bool) -> Result<bool, String> {
    if !valid_items(paths) || !literal_file_path(dest) {
        return Err("Lista de caminhos inválida".into());
    }
    if !Path::new(dest).is_dir() {
        return Err(format!("A pasta de destino não existe: {dest}"));
    }
    let mut names = std::collections::HashSet::new();
    for path in paths {
        let name = Path::new(path).file_name().unwrap_or_default();
        if std::fs::symlink_metadata(path).is_err() {
            return Err(format!("Item não encontrado: {path}"));
        }
        if std::fs::symlink_metadata(Path::new(dest).join(name)).is_ok() || !names.insert(name.to_string_lossy().to_lowercase()) {
            return Err(format!("Já existe um item com este nome no destino: {}", name.to_string_lossy()));
        }
    }
    // Se alguém criar o mesmo nome neste meio-tempo, o shell dá outro nome em vez de sobrescrever.
    let flags = FOF_NOCONFIRMATION | FOF_NOCONFIRMMKDIR | FOF_NOERRORUI | FOF_SILENT | FOF_RENAMEONCOLLISION | FOF_ALLOWUNDO;
    operate(if copy { FO_COPY } else { FO_MOVE }, paths, Some(dest), flags)
        .map_err(|code| format!("O Windows não conseguiu {} (código {code:#x}).", if copy { "copiar" } else { "mover" }))
}

/// Renomeia mantendo a pasta. Retorna o novo caminho completo.
pub fn rename(path: &str, new_name: &str) -> Result<String, String> {
    if new_name.is_empty() || new_name.ends_with(['.', ' ']) || new_name.chars().any(|c| c < ' ')
        || new_name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) || !literal_file_path(path)
        || Path::new(path).file_name().is_none() {
        return Err("Nome inválido. Não use \\ / : * ? \" < > |".into());
    }
    let src = Path::new(path);
    let dst = src.with_file_name(new_name);
    let src = wide(path);
    let dest = wide(&dst.to_string_lossy());
    // SAFETY: os dois caminhos estão terminados em zero. Sem REPLACE_EXISTING, o destino é preservado.
    unsafe { MoveFileExW(PCWSTR(src.as_ptr()), PCWSTR(dest.as_ptr()), MOVE_FILE_FLAGS(0)) }
        .map_err(|e| format!("Não foi possível renomear: {}", e.message()))?;
    Ok(dst.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pasta temporária apagada ao sair.
    struct Folder(std::path::PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("buscaultra-files-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self, name: &str) -> String {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, name).unwrap();
            path.to_str().unwrap().to_owned()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn shell_codes_for_locked_files_offer_force_and_others_do_not() {
        assert!(delete_failure(0x78).locked);
        assert!(delete_failure(32).locked);
        assert!(delete_failure(5).locked);
        assert!(!delete_failure(0x81).locked);
        assert!(delete_failure(0x9999).message.contains("0x9999"));
    }

    #[test]
    fn rename_does_not_replace_an_existing_file() {
        let folder = Folder::new("renomear");
        let source = folder.0.join("original.txt");
        let destination = folder.0.join("existente.txt");
        std::fs::write(&source, b"origem").unwrap();
        std::fs::write(&destination, b"destino").unwrap();
        assert!(rename(source.to_str().unwrap(), "existente.txt").is_err());
        assert_eq!(std::fs::read(&source).unwrap(), b"origem");
        assert_eq!(std::fs::read(&destination).unwrap(), b"destino");
        let new_path = rename(source.to_str().unwrap(), "Original.txt").unwrap();
        assert!(new_path.ends_with("Original.txt"));
    }

    #[test]
    fn transfer_moves_and_copies_but_never_overwrites() {
        let folder = Folder::new("transferir");
        let (a, b) = (folder.file("a.txt"), folder.file("b.txt"));
        let dest = folder.0.join("destino");
        let taken = folder.file(r"destino\b.txt");
        std::fs::write(&taken, "original").unwrap();
        let dest = dest.to_str().unwrap();
        assert!(transfer(&[a.clone(), b.clone()], dest, false).is_err(), "b.txt já existe no destino");
        assert!(Path::new(&a).exists(), "nada é movido pela metade");
        assert_eq!(std::fs::read_to_string(&taken).unwrap(), "original");
        assert_eq!(transfer(std::slice::from_ref(&a), dest, true), Ok(true));
        assert!(Path::new(&a).exists() && Path::new(dest).join("a.txt").exists());
        let c = folder.file("c.txt");
        assert_eq!(transfer(std::slice::from_ref(&c), dest, false), Ok(true));
        assert!(!Path::new(&c).exists() && Path::new(dest).join("c.txt").exists());
        assert!(transfer(&[c], dest, false).is_err(), "origem que sumiu");
    }

    #[test]
    fn quiet_permanent_delete_removes_the_item_and_refuses_wildcards() {
        let folder = Folder::new("excluir");
        let a = folder.file("a.txt");
        assert_eq!(delete_quiet(std::slice::from_ref(&a), true), Ok(true));
        assert!(!Path::new(&a).exists());
        assert!(delete_quiet(&[format!(r"{}\*", folder.0.display())], true).is_err());
        assert!(delete_quiet(&[], true).is_err());
    }
}
