use crate::api::models::RegistrationResponse;
use crate::auth::pkce::{encode_client_id, OAuthSession, AUDIBLE_IOS_DEVICE_TYPE};
use crate::config::Marketplace;
use crate::crypto::vault::{PortableVault, VaultError};
use chrono::{DateTime, Duration, Utc};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;
use thiserror::Error;

const APP_NAME: &str = "Audible";
const IOS_VERSION: &str = "26.2";
const APP_VERSION: &str = "4.60";
const SOFTWARE_VERSION: &str = "46000856";

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Unexpected response status {status}: {body}")]
    ApiStatus { status: u16, body: String },
    #[error("Invalid registration payload: {0}")]
    InvalidPayload(String),
    #[error("Vault storage error: {0}")]
    Vault(#[from] VaultError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CookieEntry {
    pub name: String,
    pub value: String,
    pub domain: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountProfile {
    pub profile_key: String,
    pub alias: String,
    pub marketplace: Marketplace,
    pub pre_amazon: bool,
    pub account_id: String,
    pub customer_name: String,
    pub device_name: String,
    pub device_type: String,
    pub device_serial: String,
    pub access_token: String,
    pub refresh_token: String,
    pub token_expires_at: DateTime<Utc>,
    pub adp_token: String,
    pub private_key_pem: String,
    pub store_auth_cookie: String,
    pub website_cookies: Vec<CookieEntry>,
}

impl AccountProfile {
    pub fn make_key(account_id: &str, marketplace: Marketplace) -> String {
        format!("{}:{}", account_id, marketplace.meta().code)
    }

    pub fn auth_base_url(&self) -> String {
        if self.pre_amazon {
            self.marketplace.api_audible_base()
        } else {
            self.marketplace.api_amazon_base()
        }
    }

    pub fn needs_token_refresh(&self) -> bool {
        Utc::now() >= self.token_expires_at - Duration::minutes(5)
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ProfileStore {
    pub profiles: Vec<AccountProfile>,
}

impl ProfileStore {
    pub fn load(vault: &PortableVault, path: &Path) -> Result<Self, VaultError> {
        Ok(vault.unseal_from_file(path)?.unwrap_or_default())
    }

    pub fn save(&self, vault: &PortableVault, path: &Path) -> Result<(), VaultError> {
        vault.seal_to_file(path, self)
    }

    pub fn upsert(&mut self, profile: AccountProfile) -> Option<AccountProfile> {
        if let Some(pos) = self
            .profiles
            .iter()
            .position(|p| p.profile_key == profile.profile_key)
        {
            let prev = std::mem::replace(&mut self.profiles[pos], profile);
            Some(prev)
        } else {
            self.profiles.push(profile);
            None
        }
    }

    pub fn remove(&mut self, key: &str) -> Option<AccountProfile> {
        self.profiles
            .iter()
            .position(|p| p.profile_key == key)
            .map(|idx| self.profiles.remove(idx))
    }

    pub fn find(&self, key: &str) -> Option<&AccountProfile> {
        self.profiles.iter().find(|p| p.profile_key == key)
    }

    pub fn find_mut(&mut self, key: &str) -> Option<&mut AccountProfile> {
        self.profiles.iter_mut().find(|p| p.profile_key == key)
    }
}

/// Registers a virtual Audible iOS device using the OAuth authorization code + PKCE verifier.
pub async fn register_device(
    http: &Client,
    session: &OAuthSession,
    authorization_code: &str,
) -> Result<AccountProfile, AuthError> {
    let meta = session.marketplace.meta();
    let base = if session.pre_amazon {
        session.marketplace.api_audible_base()
    } else {
        session.marketplace.api_amazon_base()
    };
    let endpoint = format!("{}/auth/register", base);

    let payload = json!({
        "requested_token_type": [
            "bearer",
            "mac_dms",
            "website_cookies",
            "store_authentication_cookie"
        ],
        "cookies": {
            "website_cookies": [],
            "domain": format!(".amazon.{}", meta.domain)
        },
        "registration_data": {
            "domain": "Device",
            "app_version": APP_VERSION,
            "device_serial": session.device_serial,
            "device_type": AUDIBLE_IOS_DEVICE_TYPE,
            "device_name": "%FIRST_NAME%%FIRST_NAME_POSSESSIVE_STRING%%DUPE_STRATEGY_1ST%Audible for iPhone",
            "os_version": IOS_VERSION,
            "software_version": SOFTWARE_VERSION,
            "device_model": "iPhone",
            "app_name": APP_NAME
        },
        "auth_data": {
            "client_id": encode_client_id(&session.device_serial),
            "authorization_code": authorization_code,
            "code_verifier": session.code_verifier,
            "code_algorithm": "SHA-256",
            "client_domain": "DeviceLegacy"
        },
        "requested_extensions": ["device_info", "customer_info"]
    });

    let resp = http
        .post(&endpoint)
        .header("Accept", "application/json")
        .json(&payload)
        .send()
        .await?;

    let status = resp.status().as_u16();
    let body = resp.text().await?;
    if !(200..300).contains(&status) {
        return Err(AuthError::ApiStatus { status, body });
    }

    let parsed: RegistrationResponse =
        serde_json::from_str(&body).map_err(|e| AuthError::InvalidPayload(e.to_string()))?;

    let success = parsed
        .response
        .and_then(|r| r.success)
        .ok_or_else(|| AuthError::InvalidPayload("Missing response.success".into()))?;

    let device_info = success
        .extensions
        .as_ref()
        .and_then(|e| e.device_info.as_ref())
        .ok_or_else(|| AuthError::InvalidPayload("Missing device_info".into()))?;
    let customer_info = success
        .extensions
        .as_ref()
        .and_then(|e| e.customer_info.as_ref())
        .ok_or_else(|| AuthError::InvalidPayload("Missing customer_info".into()))?;
    let tokens = success
        .tokens
        .ok_or_else(|| AuthError::InvalidPayload("Missing tokens".into()))?;
    let mac_dms = tokens
        .mac_dms
        .ok_or_else(|| AuthError::InvalidPayload("Missing mac_dms".into()))?;
    let bearer = tokens
        .bearer
        .ok_or_else(|| AuthError::InvalidPayload("Missing bearer".into()))?;

    let expires_secs: i64 = bearer
        .expires_in
        .as_deref()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3600);

    let account_id = customer_info.user_id.clone().unwrap_or_default();
    let customer_name = customer_info
        .name
        .clone()
        .unwrap_or_else(|| "Audible User".to_string());
    let profile_key = AccountProfile::make_key(&account_id, session.marketplace);

    let website_cookies = tokens
        .website_cookies
        .unwrap_or_default()
        .into_iter()
        .filter_map(|c| {
            Some(CookieEntry {
                name: c.name?,
                value: c.value?.replace('"', ""),
                domain: c.domain,
                path: c.path,
            })
        })
        .collect();

    Ok(AccountProfile {
        profile_key,
        alias: format!("{} ({})", customer_name, meta.code.to_uppercase()),
        marketplace: session.marketplace,
        pre_amazon: session.pre_amazon,
        account_id,
        customer_name,
        device_name: device_info.device_name.clone().unwrap_or_default(),
        device_type: device_info
            .device_type
            .clone()
            .unwrap_or_else(|| AUDIBLE_IOS_DEVICE_TYPE.to_string()),
        device_serial: device_info
            .device_serial_number
            .clone()
            .unwrap_or_else(|| session.device_serial.clone()),
        access_token: bearer.access_token.unwrap_or_default(),
        refresh_token: bearer.refresh_token.unwrap_or_default(),
        token_expires_at: Utc::now() + Duration::seconds(expires_secs),
        adp_token: mac_dms.adp_token.unwrap_or_default(),
        private_key_pem: mac_dms.device_private_key.unwrap_or_default(),
        store_auth_cookie: tokens
            .store_authentication_cookie
            .and_then(|c| c.cookie)
            .unwrap_or_default(),
        website_cookies,
    })
}

/// Refreshes the OAuth access token using the profile's refresh token.
pub async fn refresh_access_token(
    http: &Client,
    profile: &mut AccountProfile,
) -> Result<(), AuthError> {
    let base = profile.auth_base_url();
    let endpoint = format!("{}/auth/token", base);
    let host = url::Url::parse(&base)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default();

    let form = [
        ("app_name", APP_NAME),
        ("app_version", APP_VERSION),
        ("source_token", profile.refresh_token.as_str()),
        ("requested_token_type", "access_token"),
        ("source_token_type", "refresh_token"),
    ];

    let resp = http
        .post(&endpoint)
        .header("Accept", "application/json")
        .header("x-amzn-identity-auth-domain", host)
        .form(&form)
        .send()
        .await?;

    let status = resp.status().as_u16();
    let body = resp.text().await?;
    if !(200..300).contains(&status) {
        return Err(AuthError::ApiStatus { status, body });
    }

    let doc: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| AuthError::InvalidPayload(e.to_string()))?;
    if let Some(tok) = doc.get("access_token").and_then(|v| v.as_str()) {
        profile.access_token = tok.to_string();
    }
    let expires = doc
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .unwrap_or(3600);
    profile.token_expires_at = Utc::now() + Duration::seconds(expires);
    Ok(())
}

/// Deregisters the virtual device from Amazon/Audible servers.
pub async fn deregister_device(
    http: &Client,
    profile: &mut AccountProfile,
) -> Result<(), AuthError> {
    if profile.needs_token_refresh() {
        let _ = refresh_access_token(http, profile).await;
    }

    let endpoint = format!("{}/auth/deregister", profile.auth_base_url());
    let resp = http
        .post(&endpoint)
        .header("Accept", "application/json")
        .header("Authorization", format!("Bearer {}", profile.access_token))
        .form(&[("deregister_all_existing_accounts", "false")])
        .send()
        .await?;

    let status = resp.status().as_u16();
    let body = resp.text().await?;
    if !(200..300).contains(&status) {
        return Err(AuthError::ApiStatus { status, body });
    }
    Ok(())
}
