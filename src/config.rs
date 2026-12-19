use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Marketplace {
    Us,
    Uk,
    De,
    Fr,
    Ca,
    It,
    Au,
    In,
    Jp,
    Es,
    Br,
}

#[derive(Debug, Clone, Copy)]
pub struct MarketplaceMeta {
    pub code: &'static str,
    pub domain: &'static str,
    pub marketplace_id: &'static str,
    pub label: &'static str,
}

impl Marketplace {
    pub fn meta(self) -> MarketplaceMeta {
        match self {
            Marketplace::Us => MarketplaceMeta { code: "us", domain: "com", marketplace_id: "AF2M0KC94RCEA", label: "Estados Unidos (.com)" },
            Marketplace::Uk => MarketplaceMeta { code: "uk", domain: "co.uk", marketplace_id: "A2I9A3Q2GNFNGQ", label: "Reino Unido (.co.uk)" },
            Marketplace::De => MarketplaceMeta { code: "de", domain: "de", marketplace_id: "AN7V1F1VY261K", label: "Alemania (.de)" },
            Marketplace::Fr => MarketplaceMeta { code: "fr", domain: "fr", marketplace_id: "A2728XDNODOQ8T", label: "Francia (.fr)" },
            Marketplace::Ca => MarketplaceMeta { code: "ca", domain: "ca", marketplace_id: "A2CQZ5RBY40XE", label: "Canadá (.ca)" },
            Marketplace::It => MarketplaceMeta { code: "it", domain: "it", marketplace_id: "A2N7FU2W2BU2ZC", label: "Italia (.it)" },
            Marketplace::Au => MarketplaceMeta { code: "au", domain: "com.au", marketplace_id: "AN7EY7DTAW63G", label: "Australia (.com.au)" },
            Marketplace::In => MarketplaceMeta { code: "in", domain: "in", marketplace_id: "AJO3FBRUE6J4S", label: "India (.in)" },
            Marketplace::Jp => MarketplaceMeta { code: "jp", domain: "co.jp", marketplace_id: "A1QAP3MOU4173J", label: "Japón (.co.jp)" },
            Marketplace::Es => MarketplaceMeta { code: "es", domain: "es", marketplace_id: "ALMIKO4SZCSAR", label: "España (.es)" },
            Marketplace::Br => MarketplaceMeta { code: "br", domain: "com.br", marketplace_id: "A10J1VAYUDTYRN", label: "Brasil (.com.br)" },
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code.to_ascii_lowercase().as_str() {
            "us" => Some(Self::Us),
            "uk" => Some(Self::Uk),
            "de" => Some(Self::De),
            "fr" => Some(Self::Fr),
            "ca" => Some(Self::Ca),
            "it" => Some(Self::It),
            "au" => Some(Self::Au),
            "in" => Some(Self::In),
            "jp" => Some(Self::Jp),
            "es" => Some(Self::Es),
            "br" => Some(Self::Br),
            _ => None,
        }
    }

    pub fn supports_pre_amazon(self) -> bool {
        matches!(self, Self::Us | Self::Uk | Self::De)
    }

    pub fn api_audible_base(self) -> String {
        format!("https://api.audible.{}", self.meta().domain)
    }

    pub fn api_amazon_base(self) -> String {
        format!("https://api.amazon.{}", self.meta().domain)
    }

    pub fn web_library_url(self) -> String {
        format!("https://www.audible.{}/library/titles", self.meta().domain)
    }

    pub fn web_home_url(self) -> String {
        format!("https://www.audible.{}", self.meta().domain)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DownloadQuality {
    Low,
    Normal,
    High,
    Extreme,
}

impl DownloadQuality {
    pub fn as_api_str(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Normal => "Normal",
            Self::High => "High",
            Self::Extreme => "Extreme",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub download_quality: DownloadQuality,
    pub keep_encrypted_aaxc: bool,
    pub auto_decrypt_to_m4b: bool,
    pub export_metadata_json: bool,
    pub multi_part_download: bool,
    pub auto_refresh_token: bool,
    pub active_profile_key: Option<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            download_quality: DownloadQuality::High,
            keep_encrypted_aaxc: false,
            auto_decrypt_to_m4b: true,
            export_metadata_json: true,
            multi_part_download: false,
            auto_refresh_token: true,
            active_profile_key: None,
        }
    }
}

impl AppSettings {
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        fs::write(path, json)
    }
}
