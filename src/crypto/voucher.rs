use crate::api::models::Voucher;
use aes::Aes128;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use cbc::cipher::block_padding::NoPadding;
use cbc::cipher::{BlockDecryptMut, KeyIvInit};
use sha2::{Digest, Sha256};
use thiserror::Error;

type Aes128CbcDec = cbc::Decryptor<Aes128>;

#[derive(Debug, Error)]
pub enum VoucherError {
    #[error("Base64 decode failed: {0}")]
    Base64(#[from] base64::DecodeError),
    #[error("Ciphertext too short to contain an AES block")]
    TooShort,
    #[error("AES-128-CBC decryption failed")]
    DecryptFailed,
    #[error("Voucher JSON parse error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Decodes the Base64 `license_response` payload from `/1.0/content/{asin}/licenserequest`.
///
/// Key derivation algorithm:
/// `digest = SHA-256(ASCII(device_type || device_serial || account_id || asin))`
/// `key = digest[0..16]`, `iv = digest[16..32]`
/// Decrypts complete 16-byte blocks with AES-128-CBC (no padding) and trims trailing NUL bytes.
pub fn decode_license_voucher(
    device_type: &str,
    device_serial: &str,
    account_id: &str,
    asin: &str,
    license_response_b64: &str,
) -> Result<Voucher, VoucherError> {
    let seed = format!("{}{}{}{}", device_type, device_serial, account_id, asin);
    let digest = Sha256::digest(seed.as_bytes());
    let key = &digest[0..16];
    let iv = &digest[16..32];

    let mut buffer = B64.decode(license_response_b64.trim())?;
    let aligned_len = buffer.len() & !15;
    if aligned_len == 0 {
        return Err(VoucherError::TooShort);
    }

    let decryptor = Aes128CbcDec::new_from_slices(key, iv)
        .map_err(|_| VoucherError::DecryptFailed)?;
    decryptor
        .decrypt_padded_mut::<NoPadding>(&mut buffer[..aligned_len])
        .map_err(|_| VoucherError::DecryptFailed)?;

    let plain_end = buffer[..aligned_len]
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(aligned_len);
    let json_text = String::from_utf8_lossy(&buffer[..plain_end]);
    let voucher: Voucher = serde_json::from_str(&json_text)?;
    Ok(voucher)
}
