use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistrationResponse {
    pub response: Option<RegResponseBody>,
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegResponseBody {
    pub success: Option<RegSuccess>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegSuccess {
    pub extensions: Option<RegExtensions>,
    pub tokens: Option<RegTokens>,
    pub customer_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegExtensions {
    pub device_info: Option<RegDeviceInfo>,
    pub customer_info: Option<RegCustomerInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegDeviceInfo {
    pub device_name: Option<String>,
    pub device_serial_number: Option<String>,
    pub device_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegCustomerInfo {
    pub account_pool: Option<String>,
    pub user_id: Option<String>,
    pub home_region: Option<String>,
    pub name: Option<String>,
    pub given_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegTokens {
    pub website_cookies: Option<Vec<RegWebsiteCookie>>,
    pub store_authentication_cookie: Option<RegStoreAuthCookie>,
    pub mac_dms: Option<RegMacDms>,
    pub bearer: Option<RegBearer>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegStoreAuthCookie {
    pub cookie: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegMacDms {
    pub device_private_key: Option<String>,
    pub adp_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegBearer {
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub expires_in: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegWebsiteCookie {
    #[serde(rename = "Name")]
    pub name: Option<String>,
    #[serde(rename = "Value")]
    pub value: Option<String>,
    #[serde(rename = "Domain")]
    pub domain: Option<String>,
    #[serde(rename = "Path")]
    pub path: Option<String>,
}

// ---------- Library & Catalog Models ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryResponse {
    #[serde(default)]
    pub items: Vec<ApiProduct>,
    pub response_groups: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProductResponse {
    pub product: Option<ApiProduct>,
    pub response_groups: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimsBySeriesResponse {
    pub similar_products: Vec<ApiProduct>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiProduct {
    pub asin: String,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub authors: Option<Vec<ApiPerson>>,
    pub narrators: Option<Vec<ApiPerson>>,
    pub publisher_name: Option<String>,
    pub publisher_summary: Option<String>,
    pub merchandising_summary: Option<String>,
    pub format_type: Option<String>,
    pub content_delivery_type: Option<String>,
    pub language: Option<String>,
    pub purchase_date: Option<String>,
    pub release_date: Option<String>,
    pub runtime_length_min: Option<i32>,
    pub sku: Option<String>,
    pub sku_lite: Option<String>,
    pub is_adult_product: Option<bool>,
    pub is_listenable: Option<bool>,
    pub product_images: Option<ApiProductImages>,
    pub rating: Option<ApiRating>,
    pub series: Option<Vec<ApiSeries>>,
    pub relationships: Option<Vec<ApiRelationship>>,
    pub available_codecs: Option<Vec<ApiCodec>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiPerson {
    pub asin: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiProductImages {
    #[serde(rename = "500")]
    pub img_500: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiRating {
    pub overall_distribution: Option<ApiRatingDist>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiRatingDist {
    pub average_rating: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiSeries {
    pub asin: Option<String>,
    pub sequence: Option<String>,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiRelationship {
    pub asin: Option<String>,
    pub content_delivery_type: Option<String>,
    pub relationship_to_product: Option<String>,
    pub relationship_type: Option<String>,
    pub sequence: Option<String>,
    pub sku: Option<String>,
    pub sku_lite: Option<String>,
    pub sort: Option<String>,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiCodec {
    pub enhanced_codec: Option<String>,
    pub format: Option<String>,
    pub name: Option<String>,
}

// ---------- License & Voucher Models ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LicenseResponse {
    pub content_license: Option<ContentLicense>,
    pub response_groups: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentLicense {
    pub acr: Option<String>,
    pub asin: Option<String>,
    pub content_metadata: Option<ContentMetadata>,
    pub drm_type: Option<String>,
    pub license_id: Option<String>,
    pub license_response: Option<String>,
    pub message: Option<String>,
    pub status_code: Option<String>,
    pub voucher_id: Option<String>,
    pub license_denial_reasons: Option<Vec<LicenseDenialReason>>,
    #[serde(skip)]
    pub decoded_voucher: Option<Voucher>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LicenseDenialReason {
    pub message: Option<String>,
    #[serde(rename = "rejectionReason")]
    pub rejection_reason: Option<String>,
    #[serde(rename = "validationType")]
    pub validation_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentMetadata {
    pub chapter_info: Option<ApiChapterInfo>,
    pub content_reference: Option<ContentReference>,
    pub content_url: Option<ContentUrl>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiChapterInfo {
    #[serde(rename = "brandIntroDurationMs")]
    pub brand_intro_duration_ms: Option<i64>,
    #[serde(rename = "brandOutroDurationMs")]
    pub brand_outro_duration_ms: Option<i64>,
    pub is_accurate: Option<bool>,
    pub runtime_length_ms: Option<i64>,
    pub runtime_length_sec: Option<i64>,
    pub chapters: Option<Vec<ApiChapter>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiChapter {
    pub length_ms: Option<i64>,
    pub start_offset_ms: Option<i64>,
    pub start_offset_sec: Option<i64>,
    pub title: Option<String>,
    pub chapters: Option<Vec<ApiChapter>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentReference {
    pub acr: Option<String>,
    pub asin: Option<String>,
    pub content_format: Option<String>,
    pub content_size_in_bytes: Option<i64>,
    pub file_version: Option<String>,
    pub marketplace: Option<String>,
    pub sku: Option<String>,
    pub tempo: Option<String>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentUrl {
    pub offline_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Voucher {
    pub key: String,
    pub iv: String,
    pub rules: Option<Vec<serde_json::Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetadataExportContainer {
    pub content_metadata: ContentMetadata,
}
