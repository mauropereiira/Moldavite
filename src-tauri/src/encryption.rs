//! Password-based encryption and decryption for locked note bodies.
//!
//! New note locks use Argon2id (64 MiB, three iterations, one lane) to derive
//! an AES-256 key and AES-GCM for authenticated encryption — format V3,
//! `v3$`-prefixed. Each encryption gets a fresh random salt and 96-bit nonce.
//! The KDF parameters are never recorded in the ciphertext, so they cannot
//! change for anything already on disk: the legacy `salt$nonce$ciphertext`
//! format (also used by encrypted exports) and V2 (`v2$` prefix) both keep
//! decrypting at the original 19 MiB parameters. V2 and V3 note ciphertexts
//! bind the stable note identity as AES-GCM AAD; the legacy/export format
//! does not. Temporary key material is zeroized as soon as the cipher exists.

use aes_gcm::{
    aead::{Aead, AeadInOut, KeyInit, Payload},
    Aes256Gcm,
};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{
    engine::general_purpose::{STANDARD as BASE64, STANDARD_NO_PAD as SALT_BASE64},
    Engine,
};
use rand::rand_core::UnwrapErr;
use rand::rngs::SysRng;
use rand::Rng;
use std::ops::Range;
use zeroize::{Zeroize, Zeroizing};

type GcmNonce = aes_gcm::aead::Nonce<Aes256Gcm>;
type GcmTag = aes_gcm::aead::Tag<Aes256Gcm>;

/// Salts are 16 random bytes, stored as unpadded standard base64 (22
/// characters): the PHC "B64" encoding argon2 0.5's `SaltString` wrote, and
/// the bytes it fed to Argon2 are the decoded ones.
const SALT_LENGTH: usize = 16;
const NONCE_LENGTH: usize = 12;
const TAG_LENGTH: usize = 16;
const NOTE_FORMAT_V2: &str = "v2";
const NOTE_FORMAT_V3: &str = "v3";
const NOTE_AAD_DOMAIN: &[u8] = b"moldavite-note-v2\0";

/// Argon2id parameters for the legacy `salt$nonce$ciphertext` format and V2
/// note locks. The KDF parameters are not recorded in the ciphertext, so
/// these must never change — doing so would silently break every ciphertext
/// written before V3.
///
/// Parameters chosen based on OWASP recommendations:
/// - Algorithm: Argon2id (resistant to side-channel and GPU attacks)
/// - Memory: 19456 KiB (~19 MiB) - balances security and performance
/// - Iterations: 3 - increases computational cost
/// - Parallelism: 1 - single thread for consistent timing
fn legacy_argon2() -> Argon2<'static> {
    let params = Params::new(
        19456,    // m_cost: 19 MiB memory
        3,        // t_cost: 3 iterations
        1,        // p_cost: 1 parallel lane
        Some(32), // output length: 32 bytes for AES-256
    )
    .expect("Invalid Argon2 parameters");

    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// Argon2id parameters for V3 note locks — the same iteration/parallelism
/// as the legacy parameters, with memory cost raised to 64 MiB. All new note
/// locks use these.
fn hardened_argon2_v3() -> Argon2<'static> {
    let params = Params::new(
        65536,    // m_cost: 64 MiB memory
        3,        // t_cost: 3 iterations
        1,        // p_cost: 1 parallel lane
        Some(32), // output length: 32 bytes for AES-256
    )
    .expect("Invalid Argon2 parameters");

    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

// Legacy format: salt$nonce$ciphertext (19 MiB Argon2 parameters).
// V2 note format: v2$salt$nonce$ciphertext, with note identity as AAD (19 MiB parameters).
// V3 note format: v3$salt$nonce$ciphertext, with note identity as AAD (64 MiB parameters).

fn generate_salt() -> String {
    let mut salt = [0u8; SALT_LENGTH];
    UnwrapErr(SysRng).fill_bytes(&mut salt);
    SALT_BASE64.encode(salt)
}

/// Decodes a stored salt, accepting what argon2 0.5's `SaltString` did: at
/// most 64 characters of unpadded base64. Argon2 rejects one under 8 bytes.
fn decode_salt(salt: &str) -> Result<Vec<u8>, String> {
    if salt.len() > 64 {
        return Err("Failed to parse salt: too long".to_string());
    }
    SALT_BASE64
        .decode(salt)
        .map_err(|e| format!("Failed to parse salt: {}", e))
}

fn gcm_nonce(bytes: &[u8]) -> Result<&GcmNonce, String> {
    <&GcmNonce>::try_from(bytes).map_err(|_| "Invalid nonce length".to_string())
}

/// Derives the 32-byte AES-256 key straight into a buffer that is zeroized
/// when it drops, the same bytes argon2 0.5's `hash_password` produced.
fn cipher_from_password(password: &str, salt: &[u8], argon2: &Argon2) -> Result<Aes256Gcm, String> {
    let mut key = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(password.as_bytes(), salt, &mut key[..])
        .map_err(|e| format!("Failed to hash password: {}", e))?;
    Aes256Gcm::new_from_slice(&key[..]).map_err(|e| format!("Failed to create cipher: {}", e))
}

fn encrypt_payload(
    content: &str,
    password: &str,
    aad: &[u8],
    version: Option<&str>,
    argon2: &Argon2,
) -> Result<String, String> {
    let salt = generate_salt();
    let cipher = cipher_from_password(password, &decode_salt(&salt)?, argon2)?;

    let mut nonce_bytes = [0u8; NONCE_LENGTH];
    UnwrapErr(SysRng).fill_bytes(&mut nonce_bytes);
    let nonce = gcm_nonce(&nonce_bytes)?;
    let ciphertext = cipher
        .encrypt(
            nonce,
            Payload {
                msg: content.as_bytes(),
                aad,
            },
        )
        .map_err(|e| {
            nonce_bytes.zeroize();
            format!("Encryption failed: {}", e)
        })?;
    let nonce_b64 = BASE64.encode(nonce_bytes);
    let ciphertext_b64 = BASE64.encode(ciphertext);
    nonce_bytes.zeroize();

    match version {
        Some(version) => Ok(format!("{version}${salt}${nonce_b64}${ciphertext_b64}")),
        None => Ok(format!("{salt}${nonce_b64}${ciphertext_b64}")),
    }
}

fn decrypt_payload(
    salt_str: &str,
    nonce_b64: &str,
    ciphertext_b64: &str,
    password: &str,
    aads: &[&[u8]],
    argon2: &Argon2,
) -> Result<String, String> {
    let mut nonce_bytes = BASE64
        .decode(nonce_b64)
        .map_err(|e| format!("Failed to decode nonce: {}", e))?;
    let mut ciphertext = BASE64
        .decode(ciphertext_b64)
        .map_err(|e| format!("Failed to decode ciphertext: {}", e))?;

    let salt = decode_salt(salt_str).inspect_err(|_| {
        nonce_bytes.zeroize();
        ciphertext.zeroize();
    })?;

    let cipher = cipher_from_password(password, &salt, argon2).inspect_err(|_| {
        nonce_bytes.zeroize();
        ciphertext.zeroize();
    })?;

    let Ok(nonce) = gcm_nonce(&nonce_bytes) else {
        nonce_bytes.zeroize();
        ciphertext.zeroize();
        return Err("Invalid nonce length".to_string());
    };
    let mut plaintext = aads
        .iter()
        .find_map(|aad| {
            cipher
                .decrypt(
                    nonce,
                    Payload {
                        msg: ciphertext.as_ref(),
                        aad,
                    },
                )
                .ok()
        })
        .ok_or_else(|| {
            nonce_bytes.zeroize();
            ciphertext.zeroize();
            "Decryption failed - wrong password or corrupted data".to_string()
        })?;
    nonce_bytes.zeroize();
    ciphertext.zeroize();
    let result = String::from_utf8(plaintext.clone()).map_err(|e| {
        plaintext.zeroize();
        format!("Failed to convert decrypted content to string: {}", e)
    });
    plaintext.zeroize();
    result
}

/// Encrypt content into the legacy `salt$nonce$ciphertext` storage format
/// (19 MiB Argon2 parameters).
///
/// Encrypted backups depend on this stable format. New note locks use
/// [`encrypt_note_content`], which writes the hardened V3 format instead —
/// this format is not self-describing (no version prefix), so it is kept on
/// its original parameters rather than risking collision with the V2/V3
/// prefix namespace used by note locks (see `decrypt_note_content`'s legacy
/// fallback, which calls this function directly).
///
/// Backups are now written by [`encrypt_content_in_place`]; this stays as
/// the reference the tests hold that format to.
#[cfg(test)]
pub fn encrypt_content(content: &str, password: &str) -> Result<String, String> {
    encrypt_payload(content, password, &[], None, &legacy_argon2())
}

/// Decrypt the legacy `salt$nonce$ciphertext` storage format (19 MiB Argon2
/// parameters, matching how it was written).
pub fn decrypt_content(encrypted: &str, password: &str) -> Result<String, String> {
    let parts: Vec<&str> = encrypted.split('$').collect();
    if parts.len() != 3 {
        return Err("Invalid encrypted format".to_string());
    }
    decrypt_payload(
        parts[0],
        parts[1],
        parts[2],
        password,
        &[&[]],
        &legacy_argon2(),
    )
}

/// Length of the `salt$nonce$` prefix [`encrypt_content_in_place`] writes:
/// a 16-byte salt and a 12-byte nonce, both base64.
pub const SEALED_PREFIX_LEN: usize = SALT_TEXT_LEN + 1 + 16 + 1;
const SALT_TEXT_LEN: usize = 22;

/// Total length of the legacy format for a plaintext of `len` bytes.
pub fn sealed_len(len: usize) -> usize {
    SEALED_PREFIX_LEN + base64::encoded_len(len + TAG_LENGTH, true).expect("backup length overflow")
}

const BASE64_CHUNK: usize = 3 * 1024;
const BASE64_TEXT_CHUNK: usize = 4 * 1024;

/// Base64-encodes `buf[..len]` over itself, returning the encoded length.
/// `buf` must hold the encoded length. Chunks run from the end so each one
/// only overwrites input that has already been encoded.
pub fn encode_base64_in_place(buf: &mut [u8], len: usize) -> usize {
    let encoded = base64::encoded_len(len, true).expect("backup length overflow");
    assert!(buf.len() >= encoded, "base64 buffer too small");
    let mut input = Zeroizing::new([0u8; BASE64_CHUNK]);
    for index in (0..len.div_ceil(BASE64_CHUNK)).rev() {
        let start = index * BASE64_CHUNK;
        let end = (start + BASE64_CHUNK).min(len);
        input[..end - start].copy_from_slice(&buf[start..end]);
        BASE64
            .encode_slice(&input[..end - start], &mut buf[index * BASE64_TEXT_CHUNK..])
            .expect("base64 buffer too small");
    }
    encoded
}

/// Decodes the padded base64 in `buf[source]` to `buf[destination..]`,
/// returning the decoded length. `destination` must not be after
/// `source.start`, so every write lands on text that was already read.
pub fn decode_base64_in_place(
    buf: &mut [u8],
    source: Range<usize>,
    destination: usize,
) -> Result<usize, base64::DecodeSliceError> {
    assert!(destination <= source.start);
    let mut output = Zeroizing::new([0u8; BASE64_CHUNK]);
    let mut written = destination;
    let mut read = source.start;
    while read < source.end {
        let end = (read + BASE64_TEXT_CHUNK).min(source.end);
        let decoded = BASE64.decode_slice(&buf[read..end], &mut output[..])?;
        if end < source.end && decoded != BASE64_CHUNK {
            return Err(base64::DecodeError::InvalidPadding.into());
        }
        buf[written..written + decoded].copy_from_slice(&output[..decoded]);
        written += decoded;
        read = end;
    }
    Ok(written - destination)
}

/// Encrypts `buf[SEALED_PREFIX_LEN..][..len]` into the legacy
/// `salt$nonce$ciphertext` format over the same buffer, byte for byte what
/// [`encrypt_content`] returns for that plaintext, without a second copy.
/// `buf` must hold [`sealed_len`]`(len)` bytes; returns that length.
pub fn encrypt_content_in_place(
    buf: &mut [u8],
    len: usize,
    password: &str,
) -> Result<usize, String> {
    let total = sealed_len(len);
    if buf.len() < total {
        return Err("Encryption buffer too small".to_string());
    }
    let salt = generate_salt();
    let cipher = cipher_from_password(password, &decode_salt(&salt)?, &legacy_argon2())?;
    let mut nonce_bytes = [0u8; NONCE_LENGTH];
    UnwrapErr(SysRng).fill_bytes(&mut nonce_bytes);
    let body = &mut buf[SEALED_PREFIX_LEN..total];
    let tag = cipher
        .encrypt_inout_detached(gcm_nonce(&nonce_bytes)?, &[], (&mut body[..len]).into())
        .map_err(|e| format!("Encryption failed: {}", e))?;
    body[len..len + TAG_LENGTH].copy_from_slice(&tag);
    encode_base64_in_place(body, len + TAG_LENGTH);
    let prefix = format!("{salt}${}$", BASE64.encode(nonce_bytes));
    nonce_bytes.zeroize();
    if prefix.len() != SEALED_PREFIX_LEN {
        return Err("Unexpected salt length".to_string());
    }
    buf[..SEALED_PREFIX_LEN].copy_from_slice(prefix.as_bytes());
    Ok(total)
}

/// Decrypts the backup in place, leaving plaintext in `buf[..returned length]`.
pub fn decrypt_content_in_place(buf: &mut [u8], password: &str) -> Result<usize, String> {
    let invalid = || "Invalid encrypted format".to_string();
    let prefix = buf.get(..SEALED_PREFIX_LEN).ok_or_else(invalid)?;
    if prefix[SALT_TEXT_LEN] != b'$' || prefix[SEALED_PREFIX_LEN - 1] != b'$' {
        return Err(invalid());
    }
    let mut salt = [0; SALT_LENGTH];
    if SALT_BASE64.decode_slice(&prefix[..SALT_TEXT_LEN], &mut salt) != Ok(SALT_LENGTH) {
        return Err(invalid());
    }
    let mut nonce_bytes = [0; NONCE_LENGTH];
    let nonce = &prefix[SALT_TEXT_LEN + 1..SEALED_PREFIX_LEN - 1];
    if BASE64.decode_slice(nonce, &mut nonce_bytes) != Ok(NONCE_LENGTH) {
        return Err(invalid());
    }
    let ciphertext_len = decode_base64_in_place(buf, SEALED_PREFIX_LEN..buf.len(), 0)
        .map_err(|e| format!("Failed to decode ciphertext: {}", e))?;
    let cipher = cipher_from_password(password, &salt, &legacy_argon2())?;
    let failed = || "Decryption failed - wrong password or corrupted data".to_string();
    let plaintext_len = ciphertext_len.checked_sub(TAG_LENGTH).ok_or_else(failed)?;
    let (body, tag) = buf[..ciphertext_len].split_at_mut(plaintext_len);
    let tag = <&GcmTag>::try_from(&*tag).map_err(|_| failed())?;
    let result = cipher
        .decrypt_inout_detached(gcm_nonce(&nonce_bytes)?, &[], body.into(), tag)
        .map_err(|_| failed());
    nonce_bytes.zeroize();
    result.map(|()| plaintext_len)
}

fn note_aad(note_id: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(NOTE_AAD_DOMAIN.len() + note_id.len());
    aad.extend_from_slice(NOTE_AAD_DOMAIN);
    aad.extend_from_slice(note_id.as_bytes());
    aad
}

/// Encrypt a note into the versioned V3 format (64 MiB Argon2 parameters)
/// with its stable identity as AAD.
pub fn encrypt_note_content(
    content: &str,
    password: &str,
    note_id: &str,
) -> Result<String, String> {
    encrypt_payload(
        content,
        password,
        &note_aad(note_id),
        Some(NOTE_FORMAT_V3),
        &hardened_argon2_v3(),
    )
}

/// Decrypt V3 or V2 note ciphertext with identity AAD (64 MiB and 19 MiB
/// Argon2 parameters respectively, matching how each was written), or fall
/// back to the pre-versioned legacy format.
///
/// Each of `note_ids` is tried as the identity under one key derivation, so
/// the spellings one note may have been locked under cost no extra Argon2.
pub fn decrypt_note_content(
    encrypted: &str,
    password: &str,
    note_ids: &[&str],
) -> Result<String, String> {
    let aads: Vec<Vec<u8>> = note_ids.iter().map(|id| note_aad(id)).collect();
    let aads: Vec<&[u8]> = aads.iter().map(Vec::as_slice).collect();
    if let Some(versioned) = encrypted.strip_prefix(&format!("{NOTE_FORMAT_V3}$")) {
        let parts: Vec<&str> = versioned.split('$').collect();
        if parts.len() != 3 {
            return Err("Invalid encrypted format".to_string());
        }
        return decrypt_payload(
            parts[0],
            parts[1],
            parts[2],
            password,
            &aads,
            &hardened_argon2_v3(),
        );
    }
    let Some(versioned) = encrypted.strip_prefix(&format!("{NOTE_FORMAT_V2}$")) else {
        return decrypt_content(encrypted, password);
    };
    let parts: Vec<&str> = versioned.split('$').collect();
    if parts.len() != 3 {
        return Err("Invalid encrypted format".to_string());
    }
    decrypt_payload(
        parts[0],
        parts[1],
        parts[2],
        password,
        &aads,
        &legacy_argon2(),
    )
}

/// Writes a V2 note lock the way builds before V3 did, for fixtures and tests.
#[cfg(test)]
pub(crate) fn encrypt_note_content_v2(
    content: &str,
    password: &str,
    note_id: &str,
) -> Result<String, String> {
    encrypt_payload(
        content,
        password,
        &note_aad(note_id),
        Some(NOTE_FORMAT_V2),
        &legacy_argon2(),
    )
}

/// Locked notes and a backup written before the move to aes-gcm 0.11 and
/// argon2 0.6, in `src/commands/testdata/at-rest`. They must keep opening
/// byte for byte. `MOLDAVITE_AT_REST_FIXTURES` points the tests at another
/// copy, which is how files written by a newer build are checked against an
/// older one.
#[cfg(test)]
pub(crate) mod at_rest_fixtures {
    use std::path::PathBuf;

    pub(crate) const PASSWORD: &str = "fixture pässword 🔒";

    pub(crate) enum Format {
        V3,
        V2,
        /// V2 under the decomposed spelling of the name, as builds before
        /// note identities were normalized wrote it.
        V2Nfd,
        Legacy,
    }

    pub(crate) struct LockedNote {
        pub(crate) file: &'static str,
        pub(crate) filename: &'static str,
        pub(crate) is_daily: bool,
        pub(crate) is_weekly: bool,
        pub(crate) format: Format,
        pub(crate) plaintext: &'static str,
    }

    pub(crate) const LOCKED_NOTES: &[LockedNote] = &[
        LockedNote {
            file: "v3-standalone.locked",
            filename: "Projects/Plan \u{e9}.md",
            is_daily: false,
            is_weekly: false,
            format: Format::V3,
            plaintext: "# Plan \u{e9}\r\n\r\nNon-ASCII: \u{65e5}\u{672c}\u{8a9e}, \u{1f980}\ttab\n",
        },
        LockedNote {
            file: "v3-daily.locked",
            filename: "2026-01-02.md",
            is_daily: true,
            is_weekly: false,
            format: Format::V3,
            plaintext: "- [ ] daily task\n- [x] done\n",
        },
        LockedNote {
            file: "v3-weekly.locked",
            filename: "2026-W01.md",
            is_daily: false,
            is_weekly: true,
            format: Format::V3,
            plaintext: "Week one",
        },
        LockedNote {
            file: "v2.locked",
            filename: "Older.md",
            is_daily: false,
            is_weekly: false,
            format: Format::V2,
            plaintext: "Locked before V3\n",
        },
        LockedNote {
            file: "v2-nfd.locked",
            filename: "Caf\u{e9}.md",
            is_daily: false,
            is_weekly: false,
            format: Format::V2Nfd,
            plaintext: "Locked under the decomposed name",
        },
        LockedNote {
            file: "legacy.locked",
            filename: "legacy.md",
            is_daily: false,
            is_weekly: false,
            format: Format::Legacy,
            plaintext: "Locked before note identities\n",
        },
    ];

    pub(crate) const BACKUP: &str = "v1.moldavite-backup";

    /// Files in the backup's Forge, including a locked note.
    pub(crate) const BACKUP_FILES: &[(&str, &[u8])] = &[
        ("notes/hello.md", b"Hello from the backup fixture\n"),
        (
            "notes/Projects/Caf\u{e9} \u{1f980}.md",
            "Nested, non-ASCII".as_bytes(),
        ),
        ("daily/2026-03-04.md", b"- [ ] call\n"),
        ("weekly/2026-W10.md", b"Week ten"),
        ("templates/meeting.md", b"## Attendees\n"),
        ("images/dot.png", &[0x89, b'P', b'N', b'G', 0, 1, 2, 255]),
    ];

    /// The locked note in the backup, by its file in this directory.
    pub(crate) const BACKUP_LOCKED_NOTE: &str = "v3-standalone.locked";

    pub(crate) fn dir() -> PathBuf {
        std::env::var_os("MOLDAVITE_AT_REST_FIXTURES")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/commands/testdata/at-rest")
            })
    }

    pub(crate) fn note_id(note: &LockedNote) -> String {
        use unicode_normalization::UnicodeNormalization;
        let kind = if note.is_weekly {
            "weekly"
        } else if note.is_daily {
            "daily"
        } else {
            "standalone"
        };
        match note.format {
            Format::V2Nfd => format!("{kind}:{}:", note.filename.nfd()),
            _ => format!("{kind}:{}:", note.filename.nfc()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Re-encrypts every fixture from its own salt and nonce and expects the
    /// stored bytes, so a change in key derivation parameters, AAD or layout
    /// fails here even when decryption would still find some way through.
    #[test]
    fn at_rest_fixtures_reencrypt_to_the_same_bytes() {
        use at_rest_fixtures::{Format, LOCKED_NOTES, PASSWORD};
        for note in LOCKED_NOTES {
            let stored = std::fs::read_to_string(at_rest_fixtures::dir().join(note.file)).unwrap();
            let (prefix, argon2, aad) = match note.format {
                Format::V3 => (
                    "v3$",
                    hardened_argon2_v3(),
                    note_aad(&at_rest_fixtures::note_id(note)),
                ),
                Format::V2 | Format::V2Nfd => (
                    "v2$",
                    legacy_argon2(),
                    note_aad(&at_rest_fixtures::note_id(note)),
                ),
                Format::Legacy => ("", legacy_argon2(), Vec::new()),
            };
            let body = stored.strip_prefix(prefix).unwrap();
            let parts: Vec<&str> = body.split('$').collect();
            assert_eq!(parts.len(), 3, "{}", note.file);
            assert_eq!(parts[0].len(), SALT_TEXT_LEN, "{}", note.file);
            let salt = decode_salt(parts[0]).unwrap();
            let nonce = BASE64.decode(parts[1]).unwrap();
            let cipher = cipher_from_password(PASSWORD, &salt, &argon2).unwrap();
            let ciphertext = cipher
                .encrypt(
                    gcm_nonce(&nonce).unwrap(),
                    Payload {
                        msg: note.plaintext.as_bytes(),
                        aad: &aad,
                    },
                )
                .unwrap();
            assert_eq!(BASE64.encode(ciphertext), parts[2], "{}", note.file);
        }
    }

    #[test]
    fn test_encrypt_decrypt() {
        let content = "Hello, this is a secret note!";
        let password = "my_secure_password";

        let encrypted = encrypt_content(content, password).unwrap();
        let decrypted = decrypt_content(&encrypted, password).unwrap();

        assert_eq!(content, decrypted);
    }

    #[test]
    fn test_wrong_password() {
        let content = "Secret content";
        let password = "correct_password";
        let wrong_password = "wrong_password";

        let encrypted = encrypt_content(content, password).unwrap();
        let result = decrypt_content(&encrypted, wrong_password);

        assert!(result.is_err());
    }

    #[test]
    fn security_regression_note_ciphertext_is_bound_to_note_identity() {
        let password = "shared password";
        let encrypted =
            encrypt_note_content("alpha secret", password, "standalone:alpha.md").unwrap();

        assert_eq!(
            decrypt_note_content(&encrypted, password, &["standalone:alpha.md"]).unwrap(),
            "alpha secret"
        );
        assert!(decrypt_note_content(&encrypted, password, &["standalone:beta.md"]).is_err());

        let legacy = encrypt_content("legacy secret", password).unwrap();
        assert_eq!(
            decrypt_note_content(&legacy, password, &["standalone:any-name.md"]).unwrap(),
            "legacy secret"
        );
    }

    #[test]
    fn test_v3_round_trip() {
        let content = "V3 hardened note body";
        let password = "hardened password";
        let note_id = "standalone:v3-test.md";

        let encrypted = encrypt_note_content(content, password, note_id).unwrap();
        assert!(encrypted.starts_with("v3$"));

        let decrypted = decrypt_note_content(&encrypted, password, &[note_id]).unwrap();
        assert_eq!(decrypted, content);
    }

    #[test]
    fn test_old_parameters_still_decrypt_through_the_public_entry_point() {
        // Simulate a note locked before the V3 upgrade: encrypt directly
        // through the pre-V3 (19 MiB) code path that V2 used, not through
        // the current (V3) `encrypt_note_content`.
        let content = "Pre-V3 note body";
        let password = "old password";
        let note_id = "standalone:legacy-v2.md";

        let old_encrypted = encrypt_payload(
            content,
            password,
            &note_aad(note_id),
            Some(NOTE_FORMAT_V2),
            &legacy_argon2(),
        )
        .unwrap();
        assert!(old_encrypted.starts_with("v2$"));

        let decrypted = decrypt_note_content(&old_encrypted, password, &[note_id]).unwrap();
        assert_eq!(decrypted, content);
    }

    #[test]
    fn test_wrong_password_fails_for_both_v2_and_v3() {
        let content = "secret body";
        let note_id = "standalone:wrong-password.md";

        let v3 = encrypt_note_content(content, "right password", note_id).unwrap();
        assert!(decrypt_note_content(&v3, "wrong password", &[note_id]).is_err());

        let v2 = encrypt_payload(
            content,
            "right password",
            &note_aad(note_id),
            Some(NOTE_FORMAT_V2),
            &legacy_argon2(),
        )
        .unwrap();
        assert!(decrypt_note_content(&v2, "wrong password", &[note_id]).is_err());
    }

    #[test]
    fn test_relock_after_unlock_produces_v3() {
        // Start from a legacy (pre-V2, unversioned) locked note, "unlock" it
        // through the public entry point, then lock it again — the fresh
        // ciphertext must be V3, not the format it started as.
        let content = "will be relocked";
        let password = "relock password";
        let note_id = "standalone:relock.md";

        let legacy = encrypt_content(content, password).unwrap();
        let unlocked = decrypt_note_content(&legacy, password, &[note_id]).unwrap();
        assert_eq!(unlocked, content);

        let relocked = encrypt_note_content(&unlocked, password, note_id).unwrap();
        assert!(relocked.starts_with("v3$"));
        assert_eq!(
            decrypt_note_content(&relocked, password, &[note_id]).unwrap(),
            content
        );
    }

    #[test]
    fn base64_in_place_matches_the_standard_engine_across_chunks() {
        for len in [0, 1, 2, 3, 3071, 3072, 3073, 6144, 9217, 20_000] {
            let input: Vec<u8> = (0..len).map(|i| (i * 7 + 3) as u8).collect();
            let expected = BASE64.encode(&input);
            let mut buf = input.clone();
            buf.resize(expected.len(), 0);
            assert_eq!(encode_base64_in_place(&mut buf, len), expected.len());
            assert_eq!(buf, expected.as_bytes());

            let mut shifted = vec![b'#'; 5];
            shifted.extend_from_slice(expected.as_bytes());
            let decoded = decode_base64_in_place(&mut shifted, 5..5 + expected.len(), 0).unwrap();
            assert_eq!(&shifted[..decoded], input.as_slice());
        }
    }

    #[test]
    fn base64_in_place_rejects_what_the_standard_engine_rejects() {
        let mut padded_mid_stream = b"QQ==".to_vec();
        padded_mid_stream.extend(std::iter::repeat_n(b'Q', BASE64_TEXT_CHUNK));
        let mut cases = vec![padded_mid_stream, b"QQ".to_vec(), b"QQ=Q".to_vec()];
        let mut chunk_ends_padded = vec![b'Q'; BASE64_TEXT_CHUNK - 4];
        chunk_ends_padded.extend_from_slice(b"QQ==QUFB");
        cases.push(chunk_ends_padded);
        for mut case in cases {
            assert!(BASE64.decode(&case).is_err());
            let len = case.len();
            assert!(decode_base64_in_place(&mut case, 0..len, 0).is_err());
        }
    }

    #[test]
    fn in_place_backup_encryption_is_the_legacy_format() {
        for len in [0, 1, 5000] {
            let content: String = (0..len).map(|i| (b'a' + (i % 26) as u8) as char).collect();
            let mut buf = vec![0u8; sealed_len(len)];
            buf[SEALED_PREFIX_LEN..SEALED_PREFIX_LEN + len].copy_from_slice(content.as_bytes());
            assert_eq!(
                encrypt_content_in_place(&mut buf, len, "pw").unwrap(),
                buf.len()
            );
            let sealed = String::from_utf8(buf.clone()).unwrap();
            assert_eq!(decrypt_content(&sealed, "pw").unwrap(), content);

            let mut old = encrypt_content(&content, "pw").unwrap().into_bytes();
            assert_eq!(old.len(), sealed_len(len));
            let plain = decrypt_content_in_place(&mut old, "pw").unwrap();
            assert_eq!(&old[..plain], content.as_bytes());

            assert!(decrypt_content_in_place(&mut buf, "wrong").is_err());
        }
    }

    #[test]
    fn in_place_backup_decryption_rejects_malformed_input() {
        let sealed = encrypt_content("body", "pw").unwrap();
        for bad in [
            sealed.replacen('$', "", 1),
            format!("{sealed}$"),
            format!("{sealed}\n"),
            sealed[..sealed.len() - 4].to_string(),
            String::new(),
        ] {
            assert!(decrypt_content(&bad, "pw").is_err());
            assert!(decrypt_content_in_place(&mut bad.into_bytes(), "pw").is_err());
        }
    }
}
