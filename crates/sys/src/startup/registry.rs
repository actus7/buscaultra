//! Chaves Run/RunOnce e o estado habilitado de StartupApproved (o mesmo que o Gerenciador de
//! Tarefas grava: 12 bytes, primeiro byte par = habilitado, ímpar = desabilitado).

use std::time::{SystemTime, UNIX_EPOCH};

use windows::core::{Owned, PCWSTR};
use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    RegCreateKeyExW, RegEnumValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WRITE, REG_BINARY,
    REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_SZ,
};

use super::{wide, StartupEntry, StartupSource};
use crate::error::SysError;

const RUN_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_ONCE_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
const APPROVED_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
/// Subchave de StartupApproved para entradas da pasta Inicializar.
pub(super) const FOLDER_SUBKEY: &str = "StartupFolder";
/// Tamanho do registro de estado de StartupApproved.
const APPROVED_LEN: usize = 12;
/// Buffers de leitura: nome e dados de um valor (dados maiores são pulados).
const NAME_CHARS: usize = 16_384;
const DATA_BYTES: usize = 8_192;
/// Dias de 1601 a 1970 em unidades de 100 ns (FILETIME).
const FILETIME_EPOCH_OFFSET: u64 = 116_444_736_000_000_000;
const ENABLED_FLAG: u8 = 0x02;
const DISABLED_FLAG: u8 = 0x03;

/// Subchave de StartupApproved para Run: `Run32` para o caminho de 32 bits.
pub(super) fn run_subkey(wow64: bool) -> &'static str {
    if wow64 {
        "Run32"
    } else {
        "Run"
    }
}

/// Todas as entradas das chaves Run e RunOnce (HKCU e HKLM, 64 e 32 bits).
pub(super) fn entries() -> Vec<StartupEntry> {
    let sources = [
        (false, false, false),
        (false, true, false),
        (true, false, false),
        (true, true, false),
        (true, false, true),
        (true, true, true),
    ];
    sources
        .into_iter()
        .flat_map(|(machine, once, wow64)| {
            let source = StartupSource::Registry {
                machine,
                once,
                wow64,
            };
            let subkey = if once { RUN_ONCE_PATH } else { RUN_PATH };
            let sam = if wow64 {
                KEY_READ | KEY_WOW64_32KEY
            } else {
                KEY_READ
            };
            values(hive(machine), subkey, sam)
                .into_iter()
                .map(move |(name, command)| {
                    let enabled = once || is_enabled(machine, run_subkey(wow64), &name);
                    StartupEntry {
                        name,
                        command,
                        source,
                        enabled,
                    }
                })
        })
        .collect()
}

fn hive(machine: bool) -> HKEY {
    if machine {
        HKEY_LOCAL_MACHINE
    } else {
        HKEY_CURRENT_USER
    }
}

/// Abre uma chave; `None` quando ela não existe ou não pode ser lida.
fn open(
    root: HKEY,
    path: &str,
    sam: windows::Win32::System::Registry::REG_SAM_FLAGS,
) -> Option<Owned<HKEY>> {
    let mut key = HKEY::default();
    let text = wide(path);
    // SAFETY: `text` é terminado em nulo e vive na chamada; `key` recebe um handle que `Owned` fecha.
    let status = unsafe { RegOpenKeyExW(root, PCWSTR(text.as_ptr()), None, sam, &mut key) };
    if status.0 != 0 {
        return None;
    }
    // SAFETY: handle recém-aberto, que ninguém mais usa.
    Some(unsafe { Owned::new(key) })
}

/// Pares (nome, dados) de todos os valores de texto de uma chave.
fn values(
    root: HKEY,
    path: &str,
    sam: windows::Win32::System::Registry::REG_SAM_FLAGS,
) -> Vec<(String, String)> {
    let Some(key) = open(root, path, sam) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for index in 0.. {
        let mut name = vec![0u16; NAME_CHARS];
        let mut name_len = NAME_CHARS as u32;
        let mut kind = 0u32;
        let mut data = vec![0u8; DATA_BYTES];
        let mut data_len = DATA_BYTES as u32;
        // SAFETY: buffers e tamanhos correspondem aos ponteiros; `key` é válido.
        let status = unsafe {
            RegEnumValueW(
                *key,
                index,
                Some(windows::core::PWSTR(name.as_mut_ptr())),
                &mut name_len,
                None,
                Some(&mut kind),
                Some(data.as_mut_ptr()),
                Some(&mut data_len),
            )
        };
        match status {
            WIN32_ERROR(0) => {}
            ERROR_NO_MORE_ITEMS => break,
            // Valor grande demais para o buffer: pula este e segue.
            ERROR_MORE_DATA => continue,
            status => {
                eprintln!("falha ao listar valores de {path}: código {}", status.0);
                break;
            }
        }
        let is_text = kind == REG_SZ.0 || kind == REG_EXPAND_SZ.0;
        if is_text {
            let name = String::from_utf16_lossy(&name[..name_len as usize]);
            let command = decode_text(&data[..data_len as usize]);
            out.push((name, command));
        }
    }
    out
}

/// Texto UTF-16 little-endian, sem os nulos finais.
fn decode_text(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// Lê o estado de StartupApproved de um valor. Sem registro, habilitado.
pub(super) fn is_enabled(machine: bool, subkey: &str, name: &str) -> bool {
    let Some(key) = open(
        hive(machine),
        &format!(r"{APPROVED_PATH}\{subkey}"),
        KEY_READ,
    ) else {
        return true;
    };
    let text = wide(name);
    let mut buf = [0u8; APPROVED_LEN];
    let mut len = APPROVED_LEN as u32;
    // SAFETY: `buf` e `len` descrevem o mesmo espaço; `text` é terminado em nulo.
    let status = unsafe {
        RegQueryValueExW(
            *key,
            PCWSTR(text.as_ptr()),
            None,
            None,
            Some(buf.as_mut_ptr()),
            Some(&mut len),
        )
    };
    if status.0 != 0 || len as usize != APPROVED_LEN {
        return true;
    }
    buf[0] & 1 == 0
}

/// Grava o estado habilitado/desabilitado de um item em StartupApproved (cria a chave se preciso).
pub(super) fn write_approval(
    machine: bool,
    subkey: &str,
    name: &str,
    enabled: bool,
) -> Result<(), SysError> {
    let path = format!(r"{APPROVED_PATH}\{subkey}");
    let text = wide(&path);
    let mut key = HKEY::default();
    // SAFETY: caminho terminado em nulo; `key` recebe um handle que `Owned` fecha.
    let status = unsafe {
        RegCreateKeyExW(
            hive(machine),
            PCWSTR(text.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        )
    };
    check("RegCreateKeyExW", status)?;
    // SAFETY: handle recém-criado, que ninguém mais usa.
    let key = unsafe { Owned::new(key) };
    let data = approval_bytes(enabled, filetime_now());
    let value = wide(name);
    // SAFETY: `value` é terminado em nulo; `data` vive na chamada.
    let status =
        unsafe { RegSetValueExW(*key, PCWSTR(value.as_ptr()), None, REG_BINARY, Some(&data)) };
    check("RegSetValueExW", status)
}

/// Registro de 12 bytes: flag, três zeros e, ao desabilitar, o FILETIME da mudança.
fn approval_bytes(enabled: bool, filetime: u64) -> [u8; APPROVED_LEN] {
    let mut data = [0u8; APPROVED_LEN];
    if enabled {
        data[0] = ENABLED_FLAG;
    } else {
        data[0] = DISABLED_FLAG;
        data[4..].copy_from_slice(&filetime.to_le_bytes());
    }
    data
}

/// Agora em FILETIME (100 ns desde 1601).
fn filetime_now() -> u64 {
    let since_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    FILETIME_EPOCH_OFFSET + u64::try_from(since_unix.as_nanos() / 100).unwrap_or(0)
}

fn check(call: &'static str, status: WIN32_ERROR) -> Result<(), SysError> {
    if status.0 == 0 {
        Ok(())
    } else {
        Err(SysError::from_win32(call, status.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::{RegCreateKeyW, RegDeleteKeyW};

    const APPROVED_RUN_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

    /// Valor de Run criado pelo teste (nome único) e removido ao sair, mesmo com panic.
    struct TempRunValue {
        name: String,
        /// A chave StartupApproved\Run existia antes? Se não, o teste a remove ao sair.
        approved_key_existed: bool,
    }

    impl TempRunValue {
        fn new(name: &str) -> Self {
            Self {
                name: name.to_owned(),
                approved_key_existed: open(HKEY_CURRENT_USER, APPROVED_RUN_PATH, KEY_READ).is_some(),
            }
        }
    }

    impl Drop for TempRunValue {
        fn drop(&mut self) {
            let _ = remove_hkcu_value(RUN_PATH, &self.name);
            let _ = remove_hkcu_value(APPROVED_RUN_PATH, &self.name);
            if !self.approved_key_existed {
                let text = wide(APPROVED_RUN_PATH);
                // SAFETY: caminho terminado em nulo; a chave já está sem valores de teste.
                let _ = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(text.as_ptr())) };
            }
        }
    }

    fn remove_hkcu_value(path: &str, name: &str) -> Option<()> {
        let key = open(HKEY_CURRENT_USER, path, KEY_WRITE)?;
        let text = wide(name);
        // SAFETY: caminho e nome terminados em nulo; `key` é válido até o fim da função.
        let _ = unsafe {
            windows::Win32::System::Registry::RegDeleteValueW(*key, PCWSTR(text.as_ptr()))
        };
        Some(())
    }

    fn create_hkcu_run_value(name: &str, command: &str) {
        // Perfil novo (como o do CI) ainda não tem a chave Run: abre ou cria.
        let mut key = HKEY::default();
        let path = wide(RUN_PATH);
        // SAFETY: caminho terminado em nulo; `key` recebe um handle que `Owned` fecha.
        let status = unsafe { RegCreateKeyW(HKEY_CURRENT_USER, PCWSTR(path.as_ptr()), &mut key) };
        assert_eq!(status.0, 0, "abre ou cria HKCU Run");
        // SAFETY: handle recém-aberto, que ninguém mais usa.
        let key = unsafe { Owned::new(key) };
        let value = wide(name);
        let data: Vec<u8> = wide(command).iter().flat_map(|u| u.to_le_bytes()).collect();
        // SAFETY: nome e dados em REG_SZ terminados em nulo, vivos na chamada.
        let status =
            unsafe { RegSetValueExW(*key, PCWSTR(value.as_ptr()), None, REG_SZ, Some(&data)) };
        assert_eq!(status.0, 0, "cria o valor de teste");
    }

    fn unique_name() -> String {
        format!(
            "BuscaUltraTeste{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )
    }

    #[test]
    fn approval_bytes_mark_enabled_and_disabled() {
        let on = approval_bytes(true, 42);
        assert_eq!(on[0] & 1, 0);
        assert_eq!(&on[4..], &[0u8; 8]);
        let off = approval_bytes(false, 42);
        assert_eq!(off[0] & 1, 1);
        assert_eq!(&off[4..], &42u64.to_le_bytes());
    }

    #[test]
    fn decode_text_stops_at_the_terminator() {
        let bytes: Vec<u8> = "abc\0lixo"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(decode_text(&bytes), "abc");
    }

    #[test]
    fn temp_run_value_is_listed_toggled_and_removed() {
        let name = unique_name();
        let _guard = TempRunValue::new(&name);
        create_hkcu_run_value(&name, r"C:\BuscaUltraTeste\nada.exe");

        let found = entries()
            .into_iter()
            .find(|e| e.name == name)
            .expect("o valor de teste aparece");
        assert!(found.enabled);
        assert_eq!(found.command, r"C:\BuscaUltraTeste\nada.exe");

        write_approval(false, run_subkey(false), &name, false)
            .expect("desabilita o valor de teste");
        assert!(!is_enabled(false, run_subkey(false), &name));
        write_approval(false, run_subkey(false), &name, true).expect("habilita o valor de teste");
        assert!(is_enabled(false, run_subkey(false), &name));
    }
}
