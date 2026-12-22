//! WTF-8: UTF-8 that allows unpaired surrogates. Windows stores file names in UTF-16, and they may
//! contain such surrogates, so the index keeps strings in WTF-8 and loses nothing.

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

/// Appends a UTF-16 string (possibly with unpaired surrogates) to `out` as WTF-8.
pub fn encode_wide(wide: &[u16], out: &mut Vec<u8>) {
    for unit in char::decode_utf16(wide.iter().copied()) {
        let cp = match unit {
            Ok(c) => c as u32,
            Err(e) => e.unpaired_surrogate() as u32,
        };
        push_code_point(cp, out);
    }
}

fn push_code_point(cp: u32, out: &mut Vec<u8>) {
    if cp < 0x80 {
        out.push(cp as u8);
    } else if cp < 0x800 {
        out.extend_from_slice(&[0xC0 | (cp >> 6) as u8, 0x80 | (cp & 0x3F) as u8]);
    } else if cp < 0x10000 {
        out.extend_from_slice(&[0xE0 | (cp >> 12) as u8, 0x80 | ((cp >> 6) & 0x3F) as u8, 0x80 | (cp & 0x3F) as u8]);
    } else {
        out.extend_from_slice(&[
            0xF0 | (cp >> 18) as u8,
            0x80 | ((cp >> 12) & 0x3F) as u8,
            0x80 | ((cp >> 6) & 0x3F) as u8,
            0x80 | (cp & 0x3F) as u8,
        ]);
    }
}

/// Appends a WTF-8 string to `out` as UTF-16.
pub fn decode_to_wide(bytes: &[u8], out: &mut Vec<u16>) {
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let (cp, len) = if b < 0x80 {
            (b as u32, 1)
        } else if b < 0xE0 && i + 1 < bytes.len() {
            (((b as u32 & 0x1F) << 6) | (bytes[i + 1] as u32 & 0x3F), 2)
        } else if b < 0xF0 && i + 2 < bytes.len() {
            (((b as u32 & 0x0F) << 12) | ((bytes[i + 1] as u32 & 0x3F) << 6) | (bytes[i + 2] as u32 & 0x3F), 3)
        } else if i + 3 < bytes.len() {
            (
                ((b as u32 & 0x07) << 18)
                    | ((bytes[i + 1] as u32 & 0x3F) << 12)
                    | ((bytes[i + 2] as u32 & 0x3F) << 6)
                    | (bytes[i + 3] as u32 & 0x3F),
                4,
            )
        } else {
            (0xFFFD, 1)
        };
        if cp >= 0x10000 {
            let c = cp - 0x10000;
            out.push(0xD800 | (c >> 10) as u16);
            out.push(0xDC00 | (c & 0x3FF) as u16);
        } else {
            out.push(cp as u16);
        }
        i += len;
    }
}

pub fn from_path(path: &Path) -> Vec<u8> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let mut out = Vec::with_capacity(wide.len());
    encode_wide(&wide, &mut out);
    out
}

pub fn to_os(bytes: &[u8]) -> OsString {
    let mut wide = Vec::with_capacity(bytes.len());
    decode_to_wide(bytes, &mut wide);
    OsString::from_wide(&wide)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_with_lone_surrogate() {
        let wide: Vec<u16> = vec![0x0041, 0xD800, 0x0436, 0xD83D, 0xDE00, 0xDC00];
        let mut bytes = Vec::new();
        encode_wide(&wide, &mut bytes);
        let mut back = Vec::new();
        decode_to_wide(&bytes, &mut back);
        assert_eq!(wide, back);
    }

    #[test]
    fn plain_text_is_utf8() {
        let mut bytes = Vec::new();
        encode_wide(&"Обои 🌄".encode_utf16().collect::<Vec<_>>(), &mut bytes);
        assert_eq!(std::str::from_utf8(&bytes).unwrap(), "Обои 🌄");
    }
}
