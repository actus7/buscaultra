//! Descrição, empresa e versão do executável, lidas do recurso de versão do arquivo no disco.

use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};

const TRANSLATION_QUERY: &str = "\\VarFileInfo\\Translation";
const LANG_CODEPAGE_BYTES: usize = 4;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct VersionInfo {
    pub description: Option<String>,
    pub company: Option<String>,
    pub version: Option<String>,
}

/// Lê o recurso de versão de `path`. `None` quando o arquivo não tem recurso ou não pode ser lido.
pub(super) fn version_info(path: &str) -> Option<VersionInfo> {
    let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `wide` é uma string UTF-16 terminada em NUL, viva durante as chamadas.
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), None) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    // SAFETY: `data` tem `size` bytes, como a API pede.
    unsafe {
        GetFileVersionInfoW(PCWSTR(wide.as_ptr()), None, size, data.as_mut_ptr().cast())
    }
    .ok()?;
    let (lang, codepage) = translation(&data)?;
    let field = |name: &str| {
        string_field(&data, &format!("\\StringFileInfo\\{lang:04x}{codepage:04x}\\{name}"))
    };
    Some(VersionInfo {
        description: field("FileDescription"),
        company: field("CompanyName"),
        version: field("ProductVersion"),
    })
}

/// Primeiro par (idioma, página de código) da tabela de tradução.
fn translation(data: &[u8]) -> Option<(u16, u16)> {
    let bytes = block(data, TRANSLATION_QUERY, 1)?;
    let pair = bytes.get(..LANG_CODEPAGE_BYTES)?;
    Some((
        u16::from_le_bytes([pair[0], pair[1]]),
        u16::from_le_bytes([pair[2], pair[3]]),
    ))
}

fn string_field(data: &[u8], sub_block: &str) -> Option<String> {
    let units = block(data, sub_block, 2)?;
    let chars: Vec<u16> = units
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let text = String::from_utf16_lossy(&chars);
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Bytes do bloco `sub_block` dentro de `data`. `unit` = tamanho de cada unidade do `pulen` (1 byte ou 2 bytes).
fn block<'a>(data: &'a [u8], sub_block: &str, unit: usize) -> Option<&'a [u8]> {
    let wide: Vec<u16> = sub_block.encode_utf16().chain(Some(0)).collect();
    let mut pointer = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: `data` é o bloco lido por GetFileVersionInfoW e fica vivo durante a leitura.
    let found = unsafe {
        VerQueryValueW(
            data.as_ptr().cast(),
            PCWSTR(wide.as_ptr()),
            &mut pointer,
            &mut len,
        )
    };
    if !found.as_bool() || pointer.is_null() {
        return None;
    }
    let start = (pointer as usize).checked_sub(data.as_ptr() as usize)?;
    data.get(start..start.checked_add(len as usize * unit)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_executable_has_a_description() {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let info = version_info(&format!("{root}\\System32\\cmd.exe")).expect("cmd.exe tem recurso");
        assert!(info.description.is_some());
    }

    #[test]
    fn missing_file_has_no_version_info() {
        assert_eq!(version_info("Z:\\nao-existe\\x.exe"), None);
    }
}
