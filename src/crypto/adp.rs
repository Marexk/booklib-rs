use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::signature::{SignatureEncoding, Signer};
use rsa::RsaPrivateKey;
use sha2::Sha256;
use thiserror::Error;

pub const ADP_ALG_HEADER: &str = "SHA256withRSA:1.0";

#[derive(Debug, Error)]
pub enum AdpSignError {
    #[error("Failed to parse RSA device private key (PEM or DER): {0}")]
    InvalidPrivateKey(String),
}

pub struct AdpHeaders {
    pub adp_token: String,
    pub adp_alg: &'static str,
    pub adp_signature: String,
}

/// Rounds a UTC timestamp down to the nearest 10-minute boundary and formats it as ISO-8601 UTC.
pub fn floor_utc_10min(now: DateTime<Utc>) -> String {
    let secs = now.timestamp();
    let floored_secs = secs - (secs.rem_euclid(600));
    let dt = DateTime::<Utc>::from_timestamp(floored_secs, 0)
        .unwrap_or_else(|| now - Duration::seconds(secs.rem_euclid(600)));
    dt.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Parses an RSA private key supplied as PKCS#1 PEM, PKCS#8 PEM, or raw Base64 DER.
fn parse_private_key(raw: &str) -> Result<RsaPrivateKey, AdpSignError> {
    let trimmed = raw.trim();
    if trimmed.contains("BEGIN RSA PRIVATE KEY") {
        RsaPrivateKey::from_pkcs1_pem(trimmed)
            .map_err(|e| AdpSignError::InvalidPrivateKey(e.to_string()))
    } else if trimmed.contains("BEGIN PRIVATE KEY") {
        RsaPrivateKey::from_pkcs8_pem(trimmed)
            .map_err(|e| AdpSignError::InvalidPrivateKey(e.to_string()))
    } else {
        // Fallback: wrap bare Base64 DER as PKCS#1 or decode DER directly
        let der = B64
            .decode(trimmed.replace(['\r', '\n', ' '], ""))
            .map_err(|e| AdpSignError::InvalidPrivateKey(e.to_string()))?;
        RsaPrivateKey::from_pkcs1_der(&der)
            .or_else(|_| RsaPrivateKey::from_pkcs8_der(&der))
            .map_err(|e| AdpSignError::InvalidPrivateKey(e.to_string()))
    }
}

/// Produces the ADP authentication headers (`x-adp-token`, `x-adp-alg`, `x-adp-signature`)
/// for signed API calls using SHA256withRSA PKCS#1 v1.5.
pub fn sign_request(
    method: &str,
    path_and_query: &str,
    body: &str,
    adp_token: &str,
    private_key_pem: &str,
) -> Result<AdpHeaders, AdpSignError> {
    let timestamp = floor_utc_10min(Utc::now());
    let canonical = format!(
        "{}\n{}\n{}\n{}\n{}",
        method.to_ascii_uppercase(),
        path_and_query,
        timestamp,
        body,
        adp_token
    );

    let key = parse_private_key(private_key_pem)?;
    let signing_key = SigningKey::<Sha256>::new(key);
    let sig_bytes = signing_key.sign(canonical.as_bytes()).to_bytes();
    let encoded_sig = B64.encode(sig_bytes.as_ref());

    Ok(AdpHeaders {
        adp_token: adp_token.to_string(),
        adp_alg: ADP_ALG_HEADER,
        adp_signature: format!("{}:{}", encoded_sig, timestamp),
    })
}
