//! Módulos PawnIO embutidos no serviço. Nenhum módulo é carregado sem antes
//! bater o SHA-256 registrado em `vendor/pawnio/manifest.json` (lido em build).

use std::collections::HashMap;

use serde::Deserialize;
use sha2::{Digest, Sha256};

const MANIFEST: &str = include_str!("../../vendor/pawnio/manifest.json");

const BLOBS: [(&str, &[u8]); 6] = [
    ("AMDFamily10.bin", include_bytes!("../../vendor/pawnio/AMDFamily10.bin")),
    ("AMDFamily17.bin", include_bytes!("../../vendor/pawnio/AMDFamily17.bin")),
    ("IntelMCHBAR.bin", include_bytes!("../../vendor/pawnio/IntelMCHBAR.bin")),
    ("IntelMSR.bin", include_bytes!("../../vendor/pawnio/IntelMSR.bin")),
    ("LpcIO.bin", include_bytes!("../../vendor/pawnio/LpcIO.bin")),
    ("RyzenSMU.bin", include_bytes!("../../vendor/pawnio/RyzenSMU.bin")),
];

/// Motivo pelo qual um módulo não pode ser carregado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleError {
    /// O manifesto não lista o módulo pedido.
    Unlisted,
    /// O conteúdo embutido não bate o SHA-256 do manifesto.
    Mismatch,
}

#[derive(Deserialize)]
struct Manifest {
    sha256: HashMap<String, String>,
}

/// Módulos embutidos, pelo nome do arquivo em `vendor/pawnio`.
// ponytail: AmdFamily10 e IntelMchbar (iGPU) estão embutidos e verificados; leitura ainda não portada.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Module {
    AmdFamily10,
    AmdFamily17,
    IntelMchbar,
    IntelMsr,
    LpcIo,
    RyzenSmu,
}

impl Module {
    pub fn file_name(self) -> &'static str {
        match self {
            Self::AmdFamily10 => "AMDFamily10.bin",
            Self::AmdFamily17 => "AMDFamily17.bin",
            Self::IntelMchbar => "IntelMCHBAR.bin",
            Self::IntelMsr => "IntelMSR.bin",
            Self::LpcIo => "LpcIO.bin",
            Self::RyzenSmu => "RyzenSMU.bin",
        }
    }

    /// Bytes do módulo, só se o SHA-256 bater o do manifesto.
    pub fn verified_bytes(self) -> Result<&'static [u8], ModuleError> {
        let name = self.file_name();
        let (_, bytes) = BLOBS
            .iter()
            .find(|(file, _)| *file == name)
            .ok_or(ModuleError::Unlisted)?;
        let expected = expected_hash(name).ok_or(ModuleError::Unlisted)?;
        if hash_matches(bytes, &expected) {
            Ok(bytes)
        } else {
            Err(ModuleError::Mismatch)
        }
    }
}

/// SHA-256 (hex minúsculo) que o manifesto registra para `file`.
fn expected_hash(file: &str) -> Option<String> {
    let manifest: Manifest = serde_json::from_str(MANIFEST).ok()?;
    manifest.sha256.get(file).map(|hash| hash.to_ascii_lowercase())
}

fn hash_matches(bytes: &[u8], expected_hex: &str) -> bool {
    hex_sha256(bytes) == expected_hex
}

/// SHA-256 em hex minúsculo; compartilhado com o instalador do driver.
pub(super) fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Module; 6] = [
        Module::AmdFamily10,
        Module::AmdFamily17,
        Module::IntelMchbar,
        Module::IntelMsr,
        Module::LpcIo,
        Module::RyzenSmu,
    ];

    #[test]
    fn every_embedded_module_matches_the_manifest_hash() {
        for module in ALL {
            assert!(
                module.verified_bytes().is_ok(),
                "{} deveria bater o manifesto",
                module.file_name()
            );
        }
    }

    #[test]
    fn every_embedded_blob_is_listed_in_the_manifest() {
        for (file, _) in BLOBS {
            assert!(expected_hash(file).is_some(), "{file} fora do manifesto");
        }
    }

    #[test]
    fn a_single_changed_byte_is_refused() {
        let original = Module::IntelMsr.verified_bytes().expect("módulo íntegro");
        let expected = expected_hash(Module::IntelMsr.file_name()).expect("no manifesto");
        let mut tampered = original.to_vec();
        tampered[0] ^= 1;
        assert!(hash_matches(original, &expected));
        assert!(!hash_matches(&tampered, &expected));
    }

    #[test]
    fn hash_of_known_input_is_the_standard_sha256() {
        assert_eq!(
            hex_sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
