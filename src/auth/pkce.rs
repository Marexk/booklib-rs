use crate::config::Marketplace;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::rngs::OsRng;
use rand::{Rng, RngCore};
use sha2::{Digest, Sha256};
use thiserror::Error;
use url::Url;

pub const AUDIBLE_IOS_DEVICE_TYPE: &str = "A2CZJZGLK2JJVM";
const SERIAL_ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

#[derive(Debug, Error)]
pub enum PkceError {
    #[error("Pre-Amazon username sign-in is only supported for US, UK, and DE marketplaces")]
    UnsupportedPreAmazonMarketplace,
    #[error("Invalid callback URL: {0}")]
    InvalidUrl(#[from] url::ParseError),
    #[error("Callback URL does not contain an authorization code")]
    MissingAuthorizationCode,
}

#[derive(Debug, Clone)]
pub struct OAuthSession {
    pub marketplace: Marketplace,
    pub pre_amazon: bool,
    pub device_serial: String,
    pub client_id_hex: String,
    pub code_verifier: String,
    pub code_challenge: String,
    pub auth_url: String,
}

impl OAuthSession {
    /// Generates a fresh OAuth 2.0 + PKCE (S256) login session with a 40-char alphanumeric device serial.
    pub fn begin(marketplace: Marketplace, pre_amazon: bool) -> Result<Self, PkceError> {
        if pre_amazon && !marketplace.supports_pre_amazon() {
            return Err(PkceError::UnsupportedPreAmazonMarketplace);
        }

        let meta = marketplace.meta();
        let device_serial = generate_device_serial();
        let client_id_hex = encode_client_id(&device_serial);
        let code_verifier = generate_code_verifier();
        let code_challenge = compute_s256_challenge(&code_verifier);

        let (base_url, return_to, assoc_handle, page_id) = if pre_amazon {
            (
                format!("https://www.audible.{}/ap/signin", meta.domain),
                format!("https://www.audible.{}/ap/maplanding", meta.domain),
                format!("amzn_audible_ios_lap_{}", meta.code),
                "amzn_audible_ios_privatepool".to_string(),
            )
        } else {
            (
                format!("https://www.amazon.{}/ap/signin", meta.domain),
                format!("https://www.amazon.{}/ap/maplanding", meta.domain),
                format!("amzn_audible_ios_{}", meta.code),
                "amzn_audible_ios".to_string(),
            )
        };

        let mut url = Url::parse(&base_url)?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("openid.oa2.response_type", "code");
            pairs.append_pair("openid.oa2.code_challenge_method", "S256");
            pairs.append_pair("openid.oa2.code_challenge", &code_challenge);
            pairs.append_pair("openid.return_to", &return_to);
            pairs.append_pair("openid.assoc_handle", &assoc_handle);
            pairs.append_pair(
                "openid.identity",
                "http://specs.openid.net/auth/2.0/identifier_select",
            );
            pairs.append_pair("pageId", &page_id);
            pairs.append_pair("accountStatusPolicy", "P1");
            pairs.append_pair(
                "openid.claimed_id",
                "http://specs.openid.net/auth/2.0/identifier_select",
            );
            pairs.append_pair("openid.mode", "checkid_setup");
            pairs.append_pair("openid.ns.oa2", "http://www.amazon.com/ap/ext/oauth/2");
            pairs.append_pair("openid.oa2.client_id", &format!("device:{}", client_id_hex));
            pairs.append_pair(
                "openid.ns.pape",
                "http://specs.openid.net/extensions/pape/1.0",
            );
            pairs.append_pair("marketPlaceId", meta.marketplace_id);
            pairs.append_pair("openid.oa2.scope", "device_auth_access");
            pairs.append_pair("forceMobileLayout", "true");
            pairs.append_pair("openid.ns", "http://specs.openid.net/auth/2.0");
            pairs.append_pair("openid.pape.max_auth_age", "0");
        }

        Ok(Self {
            marketplace,
            pre_amazon,
            device_serial,
            client_id_hex,
            code_verifier,
            code_challenge,
            auth_url: url.to_string(),
        })
    }

    /// Extracts `openid.oa2.authorization_code` from a `/ap/maplanding` redirect URL.
    pub fn extract_authorization_code(callback_url: &str) -> Result<String, PkceError> {
        let parsed = Url::parse(callback_url.trim())?;
        parsed
            .query_pairs()
            .find(|(k, _)| k == "openid.oa2.authorization_code")
            .map(|(_, v)| v.into_owned())
            .filter(|v| !v.is_empty())
            .ok_or(PkceError::MissingAuthorizationCode)
    }
}

pub fn generate_device_serial() -> String {
    let mut rng = OsRng;
    (0..40)
        .map(|_| {
            let idx = rng.gen_range(0..SERIAL_ALPHABET.len());
            SERIAL_ALPHABET[idx] as char
        })
        .collect()
}

pub fn encode_client_id(device_serial: &str) -> String {
    let raw = format!("{}#{}", device_serial, AUDIBLE_IOS_DEVICE_TYPE);
    hex::encode(raw.as_bytes())
}

pub fn generate_code_verifier() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn compute_s256_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}
