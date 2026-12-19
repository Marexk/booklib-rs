use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::fs;
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Base64 decode error: {0}")]
    Base64(#[from] base64::DecodeError),
    #[error("Invalid vault key length")]
    InvalidKeyLength,
    #[error("AEAD encryption/decryption failed")]
    CryptoFailure,
}

#[derive(Debug, Serialize, Deserialize)]
struct EncryptedEnvelope {
    version: u8,
    nonce_b64: String,
    ciphertext_b64: String,
}

/// Strictly portable AES-256-GCM vault stored inside `data/profiles.enc`
/// using a 256-bit key stored in `data/vault.key` (zero Windows DPAPI / Registry dependency).
pub struct PortableVault {
    cipher: Aes256Gcm,
}

impl PortableVault {
    pub fn open_or_create(key_path: &Path) -> Result<Self, VaultError> {
        let key_bytes = if key_path.exists() {
            let encoded = fs::read_to_string(key_path)?;
            let raw = B64.decode(encoded.trim())?;
            if raw.len() != 32 {
                return Err(VaultError::InvalidKeyLength);
            }
            raw
        } else {
            let mut key = vec![0u8; 32];
            OsRng.fill_bytes(&mut key);
            fs::write(key_path, B64.encode(&key))?;
            key
        };

        let cipher = Aes256Gcm::new_from_slice(&key_bytes)
            .map_err(|_| VaultError::InvalidKeyLength)?;
        Ok(Self { cipher })
    }

    pub fn seal_to_file<T: Serialize>(&self, path: &Path, value: &T) -> Result<(), VaultError> {
        let plaintext = serde_json::to_vec(value)?;
        let mut nonce_bytes = [0u8; 12];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let ciphertext = self
            .cipher
            .encrypt(nonce, plaintext.as_ref())
            .map_err(|_| VaultError::CryptoFailure)?;

        let envelope = EncryptedEnvelope {
            version: 1,
            nonce_b64: B64.encode(nonce_bytes),
            ciphertext_b64: B64.encode(ciphertext),
        };
        let payload = serde_json::to_string_pretty(&envelope)?;
        fs::write(path, payload)?;
        Ok(())
    }

    pub fn unseal_from_file<T: DeserializeOwned>(&self, path: &Path) -> Result<Option<T>, VaultError> {
        if !path.exists() {
            return Ok(None);
        }
        let raw = fs::read_to_string(path)?;
        let envelope: EncryptedEnvelope = serde_json::from_str(&raw)?;
        let nonce_bytes = B64.decode(&envelope.nonce_b64)?;
        if nonce_bytes.len() != 12 {
            return Err(VaultError::CryptoFailure);
        }
        let ciphertext = B64.decode(&envelope.ciphertext_b64)?;
        let plaintext = self
            .cipher
            .decrypt(Nonce::from_slice(&nonce_bytes), ciphertext.as_ref())
            .map_err(|_| VaultError::CryptoFailure)?;
        let value = serde_json::from_slice(&plaintext)?;
        Ok(Some(value))
    }
}
