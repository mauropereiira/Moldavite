//! Lowercase hex for SHA-256 digests.

/// Two lowercase digits per byte: the text `{:x}` gave sha2 0.10 digests.
/// Note and plugin hashes, search database folders and semantic index
/// entries are stored in this form, so it must not change.
pub(crate) fn lower_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SHA-256 of "abc" (FIPS 180-2), which has a byte below 0x10.
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn lower_hex_pads_every_byte() {
        assert_eq!(lower_hex(&[0x00, 0x0f, 0xa0, 0xff]), "000fa0ff");
        assert_eq!(lower_hex(&[]), "");
    }

    #[test]
    fn stored_sha256_hex_values_keep_their_text() {
        assert_eq!(crate::semantic::content_hash("abc"), ABC);
        assert_eq!(crate::commands::notes::sha256_hex("abc"), ABC);
        assert_eq!(crate::commands::plugins::sha256_hex(b"abc"), ABC);
        assert_eq!(
            crate::search_index::forge_id(std::path::Path::new("/nonexistent/moldavite-forge")),
            "7064b5fd630036a12f5a3d3815b9fb42d80864ec7f6457e2e9a7f91d4c0a2a44"
        );
    }
}
