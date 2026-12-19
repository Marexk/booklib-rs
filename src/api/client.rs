use crate::api::models::{ApiProduct, ContentLicense, LibraryResponse, LicenseResponse, ProductResponse};
use crate::auth::registration::AccountProfile;
use crate::config::DownloadQuality;
use crate::crypto::adp::{sign_request, AdpSignError};
use crate::crypto::voucher::{decode_license_voucher, VoucherError};
use chrono::{DateTime, Utc};
use futures_util::StreamExt;
use reqwest::{Client, Method};
use serde_json::json;
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use thiserror::Error;
use tokio::fs::File;
use tokio::io::AsyncWriteExt;

const DOWNLOAD_USER_AGENT: &str = "Audible/671 CFNetwork/1240.0.4 Darwin/20.6.0";
const LIBRARY_PAGE_SIZE: usize = 100;
const LIBRARY_RESPONSE_GROUPS: &str = "badge_types,category_ladders,claim_code_url,contributors,is_downloaded,is_returnable,media,origin_asin,pdf_url,percent_complete,price,product_attrs,product_desc,product_extended_attrs,product_plan_details,product_plans,provided_review,rating,relationships,review_attrs,reviews,sample,series,sku";
const PRODUCT_RESPONSE_GROUPS: &str = "contributors,media,product_attrs,product_desc,product_extended_attrs,product_plan_details,product_plans,rating,review_attrs,reviews,sample,sku";

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("ADP request signing error: {0}")]
    Sign(#[from] AdpSignError),
    #[error("Voucher decryption error: {0}")]
    Voucher(#[from] VoucherError),
    #[error("JSON parse error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("API returned status {status}: {body}")]
    Status { status: u16, body: String },
    #[error("License denied: {0}")]
    LicenseDenied(String),
    #[error("Download cancelled by user")]
    Cancelled,
}

pub struct AudibleClient {
    http: Client,
}

impl AudibleClient {
    pub fn new() -> Result<Self, ApiError> {
        let http = Client::builder()
            .cookie_store(true)
            .gzip(true)
            .build()?;
        Ok(Self { http })
    }

    pub fn http(&self) -> &Client {
        &self.http
    }

    /// Executes an ADP-signed GET or POST request against `https://api.audible.<domain>`.
    async fn signed_request(
        &self,
        profile: &AccountProfile,
        method: Method,
        path_and_query: &str,
        json_body: Option<String>,
    ) -> Result<String, ApiError> {
        let body_str = json_body.as_deref().unwrap_or("");
        let headers = sign_request(
            method.as_str(),
            path_and_query,
            body_str,
            &profile.adp_token,
            &profile.private_key_pem,
        )?;

        let url = format!("{}{}", profile.marketplace.api_audible_base(), path_and_query);
        let mut req = self
            .http
            .request(method, &url)
            .header("Accept", "application/json")
            .header("x-adp-token", headers.adp_token)
            .header("x-adp-alg", headers.adp_alg)
            .header("x-adp-signature", headers.adp_signature);

        if let Some(body) = json_body {
            req = req
                .header("Content-Type", "application/json")
                .body(body);
        }

        let resp = req.send().await?;
        let status = resp.status().as_u16();
        let text = resp.text().await?;
        if !(200..300).contains(&status) {
            return Err(ApiError::Status { status, body: text });
        }
        Ok(text)
    }

    /// Fetches the user's library (incremental from `purchased_after` or full resync from epoch),
    /// deduplicates by ASIN, and sorts chronologically by purchase date.
    pub async fn fetch_library(
        &self,
        profile: &AccountProfile,
        purchased_after: Option<DateTime<Utc>>,
    ) -> Result<Vec<ApiProduct>, ApiError> {
        let since_iso = purchased_after
            .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
            .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_string());

        let mut collected = Vec::new();
        let mut seen = HashSet::new();
        let mut page = 1usize;

        loop {
            let path = format!(
                "/1.0/library?purchased_after={}&num_results={}&page={}&response_groups={}",
                since_iso, LIBRARY_PAGE_SIZE, page, LIBRARY_RESPONSE_GROUPS
            );

            let raw = self.signed_request(profile, Method::GET, &path, None).await?;
            let resp: LibraryResponse = serde_json::from_str(&raw)?;
            if resp.items.is_empty() {
                break;
            }

            let count = resp.items.len();
            for item in resp.items {
                if seen.insert(item.asin.clone()) {
                    collected.push(item);
                }
            }

            if count < LIBRARY_PAGE_SIZE {
                break;
            }
            page += 1;
        }

        collected.sort_by(|a, b| a.purchase_date.cmp(&b.purchase_date));
        Ok(collected)
    }

    /// Fetches detailed catalog metadata for a single ASIN (useful for multi-part components).
    pub async fn fetch_product(
        &self,
        profile: &AccountProfile,
        asin: &str,
    ) -> Result<Option<ApiProduct>, ApiError> {
        let path = format!(
            "/1.0/catalog/products/{}?response_groups={}",
            asin, PRODUCT_RESPONSE_GROUPS
        );
        let raw = self.signed_request(profile, Method::GET, &path, None).await?;
        let resp: ProductResponse = serde_json::from_str(&raw)?;
        Ok(resp.product)
    }

    /// Requests a download license and decodes its AES-128-CBC voucher payload.
    pub async fn request_download_license(
        &self,
        profile: &AccountProfile,
        asin: &str,
        quality: DownloadQuality,
    ) -> Result<ContentLicense, ApiError> {
        let path = format!("/1.0/content/{}/licenserequest", asin);
        let body = json!({
            "consumption_type": "Download",
            "supported_drm_types": ["Adrm", "Mpeg"],
            "quality": quality.as_api_str(),
            "response_groups": "last_position_heard,pdf_url,content_reference,chapter_info"
        })
        .to_string();

        let raw = self
            .signed_request(profile, Method::POST, &path, Some(body))
            .await?;
        let resp: LicenseResponse = serde_json::from_str(&raw)?;
        let mut license = resp.content_license.ok_or_else(|| {
            ApiError::LicenseDenied("Response omitted content_license".into())
        })?;

        if license.status_code.as_deref() != Some("Granted") {
            let reason = license
                .license_denial_reasons
                .as_ref()
                .and_then(|r| r.first())
                .and_then(|r| r.message.clone().or_else(|| r.rejection_reason.clone()))
                .or_else(|| license.message.clone())
                .unwrap_or_else(|| "License status was not Granted".into());
            return Err(ApiError::LicenseDenied(reason));
        }

        if let Some(ref enc_voucher) = license.license_response {
            let voucher = decode_license_voucher(
                &profile.device_type,
                &profile.device_serial,
                &profile.account_id,
                asin,
                enc_voucher,
            )?;
            license.decoded_voucher = Some(voucher);
        }

        Ok(license)
    }

    /// Streams an audiobook file directly to disk with byte-level progress and cancellation support.
    pub async fn download_stream<F>(
        &self,
        download_url: &str,
        dest_path: &Path,
        cancel_flag: Arc<AtomicBool>,
        mut on_progress: F,
    ) -> Result<u64, ApiError>
    where
        F: FnMut(u64, Option<u64>),
    {
        let resp = self
            .http
            .get(download_url)
            .header("User-Agent", DOWNLOAD_USER_AGENT)
            .send()
            .await?;

        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let body = resp.text().await.unwrap_or_default();
            return Err(ApiError::Status { status, body });
        }

        let total_size = resp.content_length();
        let mut file = File::create(dest_path).await?;
        let mut stream = resp.bytes_stream();
        let mut downloaded: u64 = 0;

        while let Some(chunk_res) = stream.next().await {
            if cancel_flag.load(Ordering::Relaxed) {
                drop(file);
                let _ = tokio::fs::remove_file(dest_path).await;
                return Err(ApiError::Cancelled);
            }
            let chunk = chunk_res?;
            file.write_all(&chunk).await?;
            downloaded += chunk.len() as u64;
            on_progress(downloaded, total_size);
        }

        file.flush().await?;
        Ok(downloaded)
    }

    /// Downloads a cover image to `data/covers/<asin>.jpg` if not already cached.
    pub async fn download_cover(&self, url: &str, dest_path: &Path) -> Result<bool, ApiError> {
        if dest_path.exists() {
            return Ok(false);
        }
        let resp = self.http.get(url).send().await?;
        if !resp.status().is_success() {
            return Ok(false);
        }
        let bytes = resp.bytes().await?;
        tokio::fs::write(dest_path, &bytes).await?;
        Ok(true)
    }
}
