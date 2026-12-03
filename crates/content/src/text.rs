//! Decodificação e normalização de texto.
//!
//! O índice guarda trigramas do texto *normalizado* (minúsculas, sem acentos).
//! Assim ele é um superconjunto para buscas com ou sem acento e com ou sem
//! maiúsculas: a confirmação final é que decide a forma exata.

use std::borrow::Cow;

/// Bytes iniciais examinados para decidir se o arquivo é binário.
pub const SNIFF: usize = 4096;

/// Decodifica o conteúdo de um arquivo de texto; `None` se parecer binário.
///
/// UTF-16 (com BOM), UTF-8 (com ou sem BOM) e, se não for UTF-8 válido,
/// Windows-1252 (comum em arquivos antigos em português).
pub fn decode(bytes: &[u8]) -> Option<Cow<'_, str>> {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return Some(Cow::Owned(utf16(rest, u16::from_le_bytes)));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return Some(Cow::Owned(utf16(rest, u16::from_be_bytes)));
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if bytes[..bytes.len().min(SNIFF)].contains(&0) {
        return None;
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => Some(Cow::Borrowed(s)),
        Err(_) => Some(Cow::Owned(bytes.iter().map(|&b| cp1252(b)).collect())),
    }
}

fn utf16(bytes: &[u8], conv: fn([u8; 2]) -> u16) -> String {
    let units = bytes.as_chunks::<2>().0.iter().map(|c| conv(*c));
    char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
}

/// Windows-1252 → char (0x80–0x9F têm símbolos próprios; o resto é Latin-1).
fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}',
        '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9F => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

/// Letra-base de U+00C0..U+00FF ('.' = sem equivalente, só minúscula).
const LATIN1: &[u8; 64] = b"aaaaaa.ceeeeiiiidnooooo.ouuuuy..aaaaaa.ceeeeiiiidnooooo.ouuuuy.y";
/// Letra-base de U+0100..U+017F.
const LATIN_EXT_A: &[u8; 128] =
    b"aaaaaaccccccccddddeeeeeeeeeegggggggghhhhiiiiiiiiii..jjkk.llllllllllnnnnnn...oooooo..rrrrrrssssssssttttttuuuuuuuuuuuuwwyyyzzzzzzs";

/// Acrescenta a `out` o texto em minúsculas e sem diacríticos (UTF-8).
pub fn fold_into(text: &str, out: &mut Vec<u8>) {
    out.reserve(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c.to_ascii_lowercase() as u8);
            continue;
        }
        let base = match c as u32 {
            0xC0..=0xFF => LATIN1[(c as u32 - 0xC0) as usize],
            0x100..=0x17F => LATIN_EXT_A[(c as u32 - 0x100) as usize],
            _ => b'.',
        };
        if base != b'.' {
            out.push(base);
        } else {
            let mut buf = [0u8; 4];
            for l in c.to_lowercase() {
                out.extend_from_slice(l.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
}

pub fn fold(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    fold_into(text, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_case_and_portuguese_accents() {
        assert_eq!(fold("Função ÇÃO São Paulo ÁÉÍÓÚ àèìòù âêô ü"), b"funcao cao sao paulo aeiou aeiou aeo u");
        assert_eq!(fold("Œuvre ß Ω"), "œuvre ß ω".as_bytes());
        assert_eq!(fold("Ąčęłńśžż"), b"acelnszz");
    }

    #[test]
    fn decodes_encodings_and_rejects_binary() {
        assert_eq!(decode(b"ola").unwrap(), "ola");
        assert_eq!(decode(b"\xEF\xBB\xBFola").unwrap(), "ola");
        assert_eq!(decode(b"fun\xE7\xE3o \x80").unwrap(), "função €"); // Windows-1252
        assert_eq!(decode(b"\xFF\xFEo\0i\0").unwrap(), "oi");
        assert_eq!(decode(b"\xFE\xFF\0o\0i").unwrap(), "oi");
        assert!(decode(b"MZ\x90\0\x03").is_none());
    }
}
