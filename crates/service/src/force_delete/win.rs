//! Chamadas ao Windows da exclusão forçada: privilégios, apagar com semântica POSIX, posse,
//! agendamento para o reinício e o helper que fecha os handles (`buscaultra-handles --fechar`).

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use buscaultra_sys::actions;
use buscaultra_sys::filelock::{self, Holder};
use windows_sys::Win32::Foundation::{
    CloseHandle, LocalFree, LUID, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, CreateWellKnownSid, GetSecurityDescriptorDacl, LookupPrivilegeValueW,
    WinBuiltinAdministratorsSid, ACL, DACL_SECURITY_INFORMATION, LUID_AND_ATTRIBUTES,
    OWNER_SECURITY_INFORMATION, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
    TOKEN_QUERY,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, MoveFileExW, SetFileInformationByHandle, DELETE, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO_EX, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FileDispositionInfoEx, MOVEFILE_DELAY_UNTIL_REBOOT, OPEN_EXISTING,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use super::{DeleteError, Hold, Steps};

/// `ERROR_ACCESS_DENIED`: a única falha que vale tomar posse e tentar de novo.
const ERROR_ACCESS_DENIED: i32 = 5;
/// Tamanho máximo de um SID (MS docs: SECURITY_MAX_SID_SIZE).
const MAX_SID_BYTES: usize = 68;
/// SDDL_REVISION_1.
const SDDL_REVISION: u32 = 1;
/// Dono Administradores e DACL com controle total para Administradores e SYSTEM.
const ADMIN_OWNER_DACL: &str = "D:(A;;FA;;;BA)(A;;FA;;;SY)";
const PRIVILEGES: [&str; 3] = ["SeBackupPrivilege", "SeRestorePrivilege", "SeTakeOwnershipPrivilege"];
/// Prazo do helper que fecha os handles. Passou, é morto e o resto segue pela escada.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(25);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Passos reais da escada. Cria-se uma vez por pedido (ativa os privilégios do processo).
pub struct WinSteps;

impl WinSteps {
    pub fn new() -> Self {
        enable_privileges();
        Self
    }
}

impl Steps for WinSteps {
    fn resolve(&self, path: &str) -> Result<Option<(String, Hold)>, String> {
        let Some(real) = real_path(path)? else {
            return Ok(None);
        };
        let parent = Path::new(&real).parent().ok_or("caminho sem pasta")?;
        let hold = hold_dir(parent).map_err(|e| e.to_string())?;
        // Com a pasta presa, o caminho tem de continuar o mesmo; se mudou, foi trocado no meio.
        if real_path(path)?.as_ref() != Some(&real) {
            return Err("o caminho mudou durante a exclusão".into());
        }
        Ok(Some((real, Some(hold))))
    }

    fn is_dir(&self, path: &str) -> bool {
        // Junction e link simbólico não são seguidos: ficam como entrada única.
        std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !is_reparse(&m))
    }

    fn children(&self, path: &str) -> Result<(Vec<String>, Hold), String> {
        let hold = hold_dir(Path::new(path)).map_err(|e| e.to_string())?;
        let children = std::fs::read_dir(path)
            .map_err(|e| e.to_string())?
            .map(|entry| {
                entry
                    .map(|e| e.path().display().to_string())
                    .map_err(|e| e.to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok((children, Some(hold)))
    }

    fn release_holders(&self, path: &str, kill: bool) {
        // Link ou junction: só a entrada sai. Procurar donos seguiria o link e encerraria
        // programas que usam o destino, que fica intacto.
        if is_link(path) {
            return;
        }
        let Ok(report) = filelock::who_uses(Path::new(path)) else {
            return;
        };
        let holders: Vec<Holder> = report.holders.into_iter().filter(|h| !is_protected(h)).collect();
        if kill {
            for holder in &holders {
                // Recusas (crítico, o próprio serviço) e processos já idos não param a escada.
                let _ = actions::terminate(holder.key());
            }
        }
        if !holders.is_empty() {
            let _ = close_handles(path, &holders);
        }
    }

    fn delete_now(&self, path: &str) -> Result<(), DeleteError> {
        delete_posix(path)
    }

    fn take_ownership(&self, path: &str) -> Result<(), String> {
        // SetNamedSecurityInfoW segue o link: mudaria as permissões do destino.
        if is_link(path) {
            return Err("link: a posse não é alterada".into());
        }
        take_ownership(path)
    }

    fn schedule_reboot(&self, path: &str) -> Result<(), String> {
        let wide = wide(path);
        // SAFETY: caminho terminado em NUL que vive durante a chamada; destino nulo = apagar no reinício.
        let ok = unsafe { MoveFileExW(wide.as_ptr(), null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
        if ok == 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        Ok(())
    }
}

/// Caminho real de `path`, no formato `C:\...`. O último componente não é seguido se for link.
/// `None`: o item não existe. Erro: unidade que o serviço não enxerga, rede ou nome que o
/// Windows interpretaria como outro (ponto ou espaço no fim).
fn real_path(path: &str) -> Result<Option<String>, String> {
    let given = Path::new(path);
    let meta = match std::fs::symlink_metadata(given) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // Unidade mapeada ou `subst` do usuário não existe para o SYSTEM: não é "já excluído".
            let root = given.ancestors().last().unwrap_or(given);
            return if std::fs::symlink_metadata(root).is_ok() {
                Ok(None)
            } else {
                Err("o serviço não tem acesso a esta unidade".into())
            };
        }
        Err(e) => return Err(e.to_string()),
    };
    let real = if is_reparse(&meta) {
        let (parent, name) = given.parent().zip(given.file_name()).ok_or("caminho inválido")?;
        std::fs::canonicalize(parent).map_err(|e| e.to_string())?.join(name)
    } else {
        std::fs::canonicalize(given).map_err(|e| e.to_string())?
    };
    let text = real.to_str().ok_or("nome com caracteres inválidos")?;
    let plain = text.strip_prefix(r"\\?\").unwrap_or(text);
    let is_drive = plain.as_bytes().get(1..3) == Some(br":\".as_slice());
    if !is_drive {
        return Err("só unidades locais aceitam a exclusão forçada".into());
    }
    if plain.split('\\').any(|part| part.ends_with(['.', ' '])) {
        return Err("nome terminado em ponto ou espaço".into());
    }
    Ok(Some(plain.to_owned()))
}

/// Abre a pasta sem compartilhar a exclusão (ver `Hold`). Recusa link e junction.
fn hold_dir(path: &Path) -> io::Result<std::fs::File> {
    let dir = std::fs::OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = dir.metadata()?;
    if !meta.is_dir() || is_reparse(&meta) {
        return Err(io::Error::other("a pasta foi trocada por um link"));
    }
    Ok(dir)
}

fn is_link(path: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| is_reparse(&m))
}

/// Processos que nunca têm handles fechados nem são encerrados: sistema, o próprio serviço e
/// as imagens críticas (lsass, csrss...). O helper confere a mesma lista de novo.
fn is_protected(holder: &Holder) -> bool {
    let image = holder
        .image_path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| holder.name.clone());
    holder.pid <= 4 || holder.pid == std::process::id() || actions::image_refusal(&image).is_some()
}

/// Roda `buscaultra-handles --fechar <caminho> pid:horário...` ao lado do serviço.
fn close_handles(path: &str, holders: &[Holder]) -> io::Result<()> {
    let helper = filelock::helper_beside_exe()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "helper de handles ausente"))?;
    let mut cmd = Command::new(helper);
    cmd.arg("--fechar").arg(path);
    cmd.args(holders.iter().map(|h| format!("{}:{}", h.pid, h.birth)));
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    wait_or_kill(&mut child, CLOSE_TIMEOUT)
}

fn wait_or_kill(child: &mut Child, timeout: Duration) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        if child.try_wait()?.is_some() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(io::ErrorKind::TimedOut, "helper de handles demorou demais"));
        }
        std::thread::sleep(POLL);
    }
}

/// Apaga o arquivo ou pasta vazia com semântica POSIX (sai do diretório na hora, mesmo com
/// outros handles abertos) e ignorando o atributo somente-leitura.
fn delete_posix(path: &str) -> Result<(), DeleteError> {
    let wide = wide(path);
    // SAFETY: caminho terminado em NUL que vive durante a chamada; sem descritor de segurança.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            DELETE | FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(classify(io::Error::last_os_error()));
    }
    let _close = Handle(handle);
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE
            | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
            | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    };
    // SAFETY: `info` é do tipo que a classe pede e tem o tamanho informado; o handle está aberto.
    let ok = unsafe {
        SetFileInformationByHandle(
            handle,
            FileDispositionInfoEx,
            (&info as *const FILE_DISPOSITION_INFO_EX).cast(),
            size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    };
    if ok == 0 {
        return Err(classify(io::Error::last_os_error()));
    }
    Ok(())
}

fn classify(error: io::Error) -> DeleteError {
    if error.raw_os_error() == Some(ERROR_ACCESS_DENIED) {
        DeleteError::Denied
    } else {
        DeleteError::Other(error.to_string())
    }
}

/// Dono passa a Administradores e a DACL dá controle total a Administradores e SYSTEM.
fn take_ownership(path: &str) -> Result<(), String> {
    let mut sid = [0u8; MAX_SID_BYTES];
    let mut sid_len = sid.len() as u32;
    // SAFETY: `sid` tem `sid_len` bytes; o Windows escreve o SID de Administradores nele.
    let ok = unsafe {
        CreateWellKnownSid(WinBuiltinAdministratorsSid, null_mut(), sid.as_mut_ptr().cast(), &mut sid_len)
    };
    if ok == 0 {
        return Err(io::Error::last_os_error().to_string());
    }
    let sddl = wide(ADMIN_OWNER_DACL);
    let mut descriptor = null_mut();
    // SAFETY: `sddl` é terminado em NUL; o descritor devolvido é liberado por `Local` abaixo.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION, &mut descriptor, null_mut())
    };
    if ok == 0 {
        return Err(io::Error::last_os_error().to_string());
    }
    let _descriptor = Local(descriptor);
    let (mut present, mut dacl, mut defaulted) = (0, null_mut::<ACL>(), 0);
    // SAFETY: o descritor vive até o fim da função; ponteiros de saída válidos.
    if unsafe { GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted) } == 0 {
        return Err(io::Error::last_os_error().to_string());
    }
    let mut target = wide(path);
    // SAFETY: `target` é terminado em NUL; `sid` e a DACL vivem durante a chamada.
    let code = unsafe {
        SetNamedSecurityInfoW(
            target.as_mut_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            sid.as_mut_ptr().cast(),
            null_mut(),
            dacl,
            null_mut(),
        )
    };
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code as i32).to_string());
    }
    Ok(())
}

/// Liga os privilégios de backup, restauração e posse no token do serviço (SYSTEM os tem, mas
/// desligados por padrão). Falha silenciosa: sem eles, a escada só cai no reinício.
fn enable_privileges() {
    let mut token: HANDLE = null_mut();
    // SAFETY: pseudo-handle do processo atual e ponteiro de saída válido.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) } == 0 {
        return;
    }
    let token = Handle(token);
    for name in PRIVILEGES {
        enable_privilege(&token, name);
    }
}

fn enable_privilege(token: &Handle, name: &str) {
    let wide = wide(name);
    let mut luid = LUID { LowPart: 0, HighPart: 0 };
    // SAFETY: nome terminado em NUL; `luid` é de saída.
    if unsafe { LookupPrivilegeValueW(null(), wide.as_ptr(), &mut luid) } == 0 {
        return;
    }
    let state = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }],
    };
    // SAFETY: `state` vive durante a chamada; sem estado anterior.
    unsafe { AdjustTokenPrivileges(token.0, 0, &state, 0, null_mut(), null_mut()) };
}

fn is_reparse(meta: &std::fs::Metadata) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// Texto para a API wide, terminado em NUL.
fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(std::iter::once(0)).collect()
}

/// Handle fechado ao sair de escopo.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: handle obtido de uma chamada bem-sucedida e fechado uma única vez, aqui.
        unsafe { CloseHandle(self.0) };
    }
}

/// Memória do Windows (descritor de segurança) liberada ao sair de escopo.
struct Local(*mut std::ffi::c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: ponteiro devolvido por ConvertStringSecurityDescriptor..., liberado uma vez.
        unsafe { LocalFree(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_delete_removes_a_file_held_open_without_delete_sharing() {
        let path = std::env::temp_dir().join(format!("buscaultra-fdel-{}.tmp", std::process::id()));
        std::fs::write(&path, b"x").expect("cria o arquivo de teste");
        let held = std::fs::File::open(&path).expect("abre sem compartilhar a exclusão");
        let text = path.display().to_string();
        let result = delete_posix(&text);
        drop(held);
        let _ = std::fs::remove_file(&path);
        assert!(result.is_ok(), "{result:?}");
        assert!(!path.exists());
    }

    /// Pasta temporária do teste, apagada no fim (a junction sai sem levar o destino).
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("buscaultra-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("alvo")).expect("cria a pasta de teste");
        std::fs::write(dir.join("alvo").join("dado.txt"), b"x").expect("cria o arquivo de teste");
        std::fs::canonicalize(&dir).expect("caminho real").to_str().unwrap().trim_start_matches(r"\\?\").into()
    }

    fn junction(link: &Path, target: &Path) {
        let status = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([link, target])
            .stdout(Stdio::null())
            .status()
            .expect("mklink");
        assert!(status.success());
    }

    #[test]
    fn real_path_undoes_dotdot_slashes_and_junctions_in_the_middle() {
        let dir = scratch("real");
        junction(&dir.join("atalho"), &dir.join("alvo"));
        let expected = Some(dir.join("alvo").join("dado.txt").display().to_string());
        let base = dir.display().to_string();
        for path in [
            format!(r"{base}\atalho\dado.txt"),
            format!(r"{base}\alvo\..\alvo\dado.txt"),
            format!("{}/alvo/dado.txt", base.replace('\\', "/")),
            format!(r"\\?\{base}\alvo\dado.txt"),
        ] {
            assert_eq!(real_path(&path), Ok(expected.clone()), "{path}");
        }
        assert_eq!(real_path(&format!(r"{base}\nada")), Ok(None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_a_junction_keeps_its_target() {
        let dir = scratch("junction");
        let link = dir.join("atalho");
        junction(&link, &dir.join("alvo"));
        let link = link.display().to_string();
        assert_eq!(real_path(&link), Ok(Some(link.clone())), "o link do fim não é seguido");
        assert!(!WinSteps.is_dir(&link));
        assert!(WinSteps.take_ownership(&link).is_err());
        assert_eq!(delete_posix(&link), Ok(()));
        assert!(!is_link(&link) && dir.join("alvo").join("dado.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_held_folder_cannot_be_swapped_until_released() {
        let dir = scratch("presa");
        let (from, to) = (dir.join("alvo"), dir.join("outra"));
        let (children, hold) = WinSteps.children(&from.display().to_string()).expect("lista");
        assert_eq!(children.len(), 1);
        assert!(std::fs::rename(&from, &to).is_err(), "presa: não pode ser trocada");
        drop(hold);
        assert!(std::fs::rename(&from, &to).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_is_not_retried_with_ownership() {
        let missing = std::env::temp_dir().join("buscaultra-fdel-nao-existe");
        let result = delete_posix(&missing.display().to_string());
        assert!(matches!(result, Err(DeleteError::Other(_))));
    }
}
