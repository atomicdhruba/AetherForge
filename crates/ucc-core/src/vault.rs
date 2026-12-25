//! Encrypted secret vault helpers compatible with FreeLLMAPI Desktop's
//! AES-256-GCM `.encryption-key` format (64-char hex = 32 bytes; supports both
//! 16-byte Node `crypto` IVs and standard 12-byte GCM IVs).

use std::path::{Path, PathBuf};

use aes_gcm::{
    aead::{Aead, KeyInit},
    aes::Aes256,
    Aes256Gcm, AesGcm, Nonce,
};
use rand::RngCore;
use typenum::{U12, U16};

use crate::error::{Result, UccError};

pub const ENCRYPTION_KEY_FILENAME: &str = ".encryption-key";

type Aes256Gcm16 = AesGcm<Aes256, U16>;

/// Returns the `.encryption-key` path within `data_dir`.
pub fn encryption_key_path(data_dir: &Path) -> PathBuf {
    data_dir.join(ENCRYPTION_KEY_FILENAME)
}

/// Loads an existing 32-byte hex key from `data_dir/.encryption-key`, or generates
/// and persists a new random key if missing.
pub fn load_or_create_master_key(data_dir: &Path) -> Result<[u8; 32]> {
    let key_path = encryption_key_path(data_dir);
    if key_path.exists() {
        let raw = std::fs::read_to_string(&key_path)?;
        return parse_hex_key(&raw);
    }
    if !data_dir.as_os_str().is_empty() {
        std::fs::create_dir_all(data_dir)?;
    }
    let key = generate_master_key();
    let hex_str = hex::encode(key);
    std::fs::write(&key_path, hex_str)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(key)
}

/// Generates a fresh 32-byte CSPRNG master key.
pub fn generate_master_key() -> [u8; 32] {
    let mut key = [0u8; 32];
    rand::rng().fill_bytes(&mut key);
    key
}

/// Parses a 64-character hex string (whitespace trimmed) into a 32-byte AES-256 key.
pub fn parse_hex_key(raw_hex: &str) -> Result<[u8; 32]> {
    let decoded = hex::decode(raw_hex.trim())
        .map_err(|e| UccError::Storage(format!("Invalid encryption key hex: {e}")))?;
    if decoded.len() != 32 {
        return Err(UccError::Storage(format!(
            "Invalid encryption key length: expected 32 bytes, got {}",
            decoded.len()
        )));
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&decoded);
    Ok(key)
}

/// Encrypts `plaintext` with AES-256-GCM using a random 16-byte IV (matching
/// FreeLLMAPI Desktop's Node `crypto.createCipheriv("aes-256-gcm", key, randomBytes(16))`).
/// Returns `(encrypted_hex, iv_hex, auth_tag_hex)`.
pub fn encrypt_secret_hex(key: &[u8; 32], plaintext: &str) -> Result<(String, String, String)> {
    let mut iv = [0u8; 16];
    rand::rng().fill_bytes(&mut iv);
    encrypt_secret_hex_with_iv16(key, &iv, plaintext)
}

/// Deterministic 16-byte-IV AES-256-GCM encryption helper (used by tests & internal callers).
pub fn encrypt_secret_hex_with_iv16(
    key: &[u8; 32],
    iv: &[u8; 16],
    plaintext: &str,
) -> Result<(String, String, String)> {
    let cipher = Aes256Gcm16::new_from_slice(key)
        .map_err(|e| UccError::Storage(format!("Failed to initialize AES-256-GCM cipher: {e}")))?;
    let nonce = Nonce::<U16>::from_slice(iv);
    let combined = cipher
        .encrypt(nonce, plaintext.as_bytes())
        .map_err(|e| UccError::Storage(format!("Secret encryption failed: {e}")))?;
    if combined.len() < 16 {
        return Err(UccError::Storage(
            "Encrypted payload shorter than GCM auth tag".to_string(),
        ));
    }
    let split = combined.len() - 16;
    let ciphertext = &combined[..split];
    let tag = &combined[split..];
    Ok((hex::encode(ciphertext), hex::encode(iv), hex::encode(tag)))
}

/// Decrypts an AES-256-GCM hex triple `(encrypted_hex, iv_hex, auth_tag_hex)`.
/// Supports BOTH 16-byte IVs (FreeLLMAPI Desktop / Node crypto) AND 12-byte standard GCM IVs.
pub fn decrypt_secret_hex(
    key: &[u8; 32],
    encrypted_hex: &str,
    iv_hex: &str,
    auth_tag_hex: &str,
) -> Result<String> {
    let ciphertext = hex::decode(encrypted_hex.trim())
        .map_err(|e| UccError::Storage(format!("Invalid ciphertext hex: {e}")))?;
    let iv = hex::decode(iv_hex.trim())
        .map_err(|e| UccError::Storage(format!("Invalid IV hex: {e}")))?;
    let tag = hex::decode(auth_tag_hex.trim())
        .map_err(|e| UccError::Storage(format!("Invalid auth tag hex: {e}")))?;

    if tag.len() != 16 {
        return Err(UccError::Storage(format!(
            "Invalid GCM auth tag length: expected 16 bytes, got {}",
            tag.len()
        )));
    }

    let mut combined = Vec::with_capacity(ciphertext.len() + tag.len());
    combined.extend_from_slice(&ciphertext);
    combined.extend_from_slice(&tag);

    let plaintext = match iv.len() {
        16 => {
            let cipher = Aes256Gcm16::new_from_slice(key).map_err(|e| {
                UccError::Storage(format!("Failed to initialize AES-256-GCM cipher: {e}"))
            })?;
            cipher
                .decrypt(Nonce::<U16>::from_slice(&iv), combined.as_ref())
                .map_err(|_| UccError::Storage("Failed to decrypt secret (16-byte IV)".into()))?
        }
        12 => {
            let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| {
                UccError::Storage(format!("Failed to initialize AES-256-GCM cipher: {e}"))
            })?;
            cipher
                .decrypt(Nonce::<U12>::from_slice(&iv), combined.as_ref())
                .map_err(|_| UccError::Storage("Failed to decrypt secret (12-byte IV)".into()))?
        }
        other => {
            return Err(UccError::Storage(format!(
                "Unsupported AES-GCM IV length: {other} bytes (expected 12 or 16)"
            )));
        }
    };

    String::from_utf8(plaintext)
        .map_err(|e| UccError::Storage(format!("Decrypted secret is not valid UTF-8: {e}")))
}

/// Masks a secret for safe UI display and logging (never exposes full value).
pub fn mask_secret(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() >= 10 {
        let prefix: String = chars[..4].iter().collect();
        let suffix: String = chars[chars.len() - 4..].iter().collect();
        format!("{prefix}••••{suffix}")
    } else {
        "••••".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn roundtrips_16_byte_iv_and_12_byte_iv() {
        let key = parse_hex_key(
            "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
        )
        .unwrap();
        let secret = "sk-test-aetherforge-secret-key-998877";

        // 16-byte random IV (default encrypt_secret_hex)
        let (enc, iv, tag) = encrypt_secret_hex(&key, secret).unwrap();
        assert_eq!(iv.len(), 32); // 16 bytes
        assert_eq!(tag.len(), 32); // 16 bytes
        let dec = decrypt_secret_hex(&key, &enc, &iv, &tag).unwrap();
        assert_eq!(dec, secret);

        // Wrong key fails authentication cleanly
        let bad_key = [0xAAu8; 32];
        assert!(decrypt_secret_hex(&bad_key, &enc, &iv, &tag).is_err());

        // 12-byte standard GCM IV decrypts cleanly
        let iv12 = [0x42u8; 12];
        let cipher12 = Aes256Gcm::new_from_slice(&key).unwrap();
        let combined12 = cipher12
            .encrypt(Nonce::<U12>::from_slice(&iv12), secret.as_bytes())
            .unwrap();
        let split12 = combined12.len() - 16;
        let dec12 = decrypt_secret_hex(
            &key,
            &hex::encode(&combined12[..split12]),
            &hex::encode(iv12),
            &hex::encode(&combined12[split12..]),
        )
        .unwrap();
        assert_eq!(dec12, secret);
    }

    #[test]
    fn decrypts_fixed_16_byte_iv_vector_and_optional_node_crosscheck() {
        let key_hex = "11223344556677889900aabbccddeeff00112233445566778899aabbccddeeff";
        let iv_hex = "a1a2a3a4a5a6a7a8b1b2b3b4b5b6b7b8";
        let key = parse_hex_key(key_hex).unwrap();
        let mut iv = [0u8; 16];
        hex::decode_to_slice(iv_hex, &mut iv).unwrap();
        let secret = "freellmapi-deadbeef0123456789";

        let (enc, out_iv, tag) = encrypt_secret_hex_with_iv16(&key, &iv, secret).unwrap();
        assert_eq!(out_iv, iv_hex);
        assert_eq!(decrypt_secret_hex(&key, &enc, &out_iv, &tag).unwrap(), secret);

        // Cross-verify against Node.js `crypto.createCipheriv('aes-256-gcm', key, iv16)` when present.
        let js = format!(
            "const c=require('crypto');const k=Buffer.from('{key_hex}','hex');const iv=Buffer.from('{iv_hex}','hex');const ci=c.createCipheriv('aes-256-gcm',k,iv);const e=Buffer.concat([ci.update('{secret}','utf8'),ci.final()]);console.log(e.toString('hex')+':'+ci.getAuthTag().toString('hex'));"
        );
        if let Ok(output) = std::process::Command::new("node").args(["-e", &js]).output() {
            if output.status.success() {
                let s = String::from_utf8_lossy(&output.stdout).trim().to_string();
                let (node_enc, node_tag) = s.split_once(':').expect("node output format");
                assert_eq!(node_enc, enc);
                assert_eq!(node_tag, tag);
                assert_eq!(
                    decrypt_secret_hex(&key, node_enc, iv_hex, node_tag).unwrap(),
                    secret
                );
            }
        }
    }

    #[test]
    fn master_key_file_persists_and_mask_secret_works() {
        let dir = std::env::temp_dir().join(format!("ucc_vault_test_{}", Uuid::new_v4()));
        let k1 = load_or_create_master_key(&dir).unwrap();
        let k2 = load_or_create_master_key(&dir).unwrap();
        assert_eq!(k1, k2);
        assert_eq!(
            std::fs::read_to_string(encryption_key_path(&dir))
                .unwrap()
                .trim()
                .len(),
            64
        );
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(mask_secret("sk-1234567890abcdef"), "sk-1••••cdef");
        assert_eq!(mask_secret("short"), "••••");
        assert_eq!(mask_secret(""), "");
    }
}
