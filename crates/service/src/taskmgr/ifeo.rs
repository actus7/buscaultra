//! Adaptador do registro: valores `Debugger`, `UseFilter` e subchaves da chave
//! IFEO do taskmgr.exe. A chave é parametrizada para que os testes usem HKCU.
//!
//! Este arquivo não usa `crate::`: o bin `buscaultra-taskmgr-recover` o inclui
//! por `#[path]`.

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryInfoKeyW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, KEY_WRITE, REG_OPTION_NON_VOLATILE,
    REG_SZ,
};

use super::state::{Debugger, Error, Observation, Result};

pub const TASKMGR_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";

/// Uma chave IFEO sob `root`. Em produção: HKLM + `TASKMGR_KEY`.
pub struct Ifeo {
    root: HKEY,
    subkey: String,
}

/// Fecha a chave ao sair de escopo.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: `self.0` veio de RegOpenKeyExW/RegCreateKeyExW com sucesso e
        // não é fechado em nenhum outro lugar.
        unsafe { RegCloseKey(self.0) };
    }
}

impl Ifeo {
    pub fn new(root: HKEY, subkey: &str) -> Self {
        Self { root, subkey: subkey.to_owned() }
    }

    pub fn taskmgr() -> Self {
        Self::new(HKEY_LOCAL_MACHINE, TASKMGR_KEY)
    }

    pub fn observe(&self) -> Result<Observation> {
        let Some(key) = self.open(KEY_READ)? else {
            return Ok(Observation::default());
        };
        let debugger = match query(&key, "Debugger")? {
            None => Debugger::Absent,
            Some((REG_SZ, data)) => Debugger::Text(decode(&data)),
            Some(_) => Debugger::Other,
        };
        Ok(Observation {
            debugger,
            filtered: query(&key, "UseFilter")?.is_some(),
            has_subkeys: subkey_count(&key)? > 0,
        })
    }

    /// `Some` grava o texto como REG_SZ (criando a chave se preciso); `None` remove o valor.
    pub fn write_debugger(&self, value: Option<&str>) -> Result<()> {
        match value {
            Some(text) => {
                let key = self.create()?;
                set_sz(&key, "Debugger", text)
            }
            None => match self.open(KEY_SET_VALUE)? {
                Some(key) => delete_value(&key, "Debugger"),
                None => Ok(()),
            },
        }
    }

    fn open(&self, access: u32) -> Result<Option<Key>> {
        let mut handle: HKEY = null_mut();
        let path = wide(&self.subkey);
        // SAFETY: `path` é UTF-16 terminado em NUL e vive durante a chamada;
        // `handle` recebe o resultado.
        let code = unsafe { RegOpenKeyExW(self.root, path.as_ptr(), 0, access, &mut handle) };
        match code {
            ERROR_FILE_NOT_FOUND => Ok(None),
            ERROR_SUCCESS => Ok(Some(Key(handle))),
            code => Err(win32(code)),
        }
    }

    fn create(&self) -> Result<Key> {
        let mut handle: HKEY = null_mut();
        let path = wide(&self.subkey);
        // SAFETY: mesmas garantias de `open`; os ponteiros opcionais são nulos.
        let code = unsafe {
            RegCreateKeyExW(
                self.root,
                path.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_READ | KEY_WRITE,
                std::ptr::null(),
                &mut handle,
                null_mut(),
            )
        };
        if code != ERROR_SUCCESS {
            return Err(win32(code));
        }
        Ok(Key(handle))
    }
}

fn query(key: &Key, name: &str) -> Result<Option<(u32, Vec<u8>)>> {
    let name = wide(name);
    let mut kind = 0u32;
    let mut len = 0u32;
    // SAFETY: primeira chamada só consulta o tamanho (lpData nulo).
    let code = unsafe { RegQueryValueExW(key.0, name.as_ptr(), std::ptr::null(), &mut kind, null_mut(), &mut len) };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if code != ERROR_SUCCESS {
        return Err(win32(code));
    }
    let mut data = vec![0u8; len as usize];
    // SAFETY: `data` tem `len` bytes e o Windows não grava além de `len`.
    let code = unsafe { RegQueryValueExW(key.0, name.as_ptr(), std::ptr::null(), &mut kind, data.as_mut_ptr(), &mut len) };
    if code != ERROR_SUCCESS {
        return Err(win32(code));
    }
    data.truncate(len as usize);
    Ok(Some((kind, data)))
}

fn subkey_count(key: &Key) -> Result<u32> {
    let mut count = 0u32;
    // SAFETY: só `lpcSubKeys` é preenchido; os demais campos opcionais são nulos.
    let code = unsafe {
        RegQueryInfoKeyW(
            key.0,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut count,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        )
    };
    if code != ERROR_SUCCESS {
        return Err(win32(code));
    }
    Ok(count)
}

fn set_sz(key: &Key, name: &str, text: &str) -> Result<()> {
    let name = wide(name);
    let data: Vec<u8> = wide(text).iter().flat_map(|unit| unit.to_le_bytes()).collect();
    // SAFETY: `data` é UTF-16 terminado em NUL com `data.len()` bytes.
    let code = unsafe { RegSetValueExW(key.0, name.as_ptr(), 0, REG_SZ, data.as_ptr(), data.len() as u32) };
    if code != ERROR_SUCCESS {
        return Err(win32(code));
    }
    Ok(())
}

fn delete_value(key: &Key, name: &str) -> Result<()> {
    let name = wide(name);
    // SAFETY: nome UTF-16 terminado em NUL, vivo durante a chamada.
    let code = unsafe { RegDeleteValueW(key.0, name.as_ptr()) };
    if code != ERROR_SUCCESS && code != ERROR_FILE_NOT_FOUND {
        return Err(win32(code));
    }
    Ok(())
}

fn decode(data: &[u8]) -> String {
    let (pairs, _odd) = data.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|&pair| u16::from_le_bytes(pair)).collect();
    String::from_utf16_lossy(&units).trim_end_matches('\0').to_owned()
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn win32(code: u32) -> Error {
    Error::Io {
        denied: code == ERROR_ACCESS_DENIED,
        message: format!("registro do Windows, código {code}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chave temporária em HKCU, removida ao sair de escopo.
    struct Scratch(String);

    impl Scratch {
        fn new() -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            Self(format!(r"Software\BuscaUltraTest\{}-{nanos}", std::process::id()))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let path = wide(&self.0);
            // SAFETY: caminho UTF-16 terminado em NUL; falha ignorada na limpeza de teste.
            unsafe { windows_sys::Win32::System::Registry::RegDeleteTreeW(
                windows_sys::Win32::System::Registry::HKEY_CURRENT_USER, path.as_ptr()) };
        }
    }

    #[test]
    fn missing_key_observes_as_clean_and_debugger_round_trips() {
        let scratch = Scratch::new();
        let ifeo = Ifeo::new(windows_sys::Win32::System::Registry::HKEY_CURRENT_USER, &scratch.0);
        assert!(ifeo.observe().unwrap().is_clean());
        ifeo.write_debugger(Some("\"C:\\x\\launcher.exe\"")).unwrap();
        assert_eq!(ifeo.observe().unwrap().debugger, Debugger::Text("\"C:\\x\\launcher.exe\"".into()));
        ifeo.write_debugger(None).unwrap();
        assert!(ifeo.observe().unwrap().is_clean());
    }

    #[test]
    fn use_filter_and_subkeys_make_the_key_foreign() {
        let scratch = Scratch::new();
        let root = windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;
        let ifeo = Ifeo::new(root, &scratch.0);
        ifeo.write_debugger(Some("x")).unwrap();
        let key = ifeo.create().unwrap();
        let name = wide("UseFilter");
        let one = 1u32.to_le_bytes();
        // SAFETY: valor DWORD de 4 bytes, nome UTF-16 terminado em NUL.
        unsafe { RegSetValueExW(key.0, name.as_ptr(), 0, 4, one.as_ptr(), 4) };
        assert!(ifeo.observe().unwrap().filtered);
    }
}
