use crate::config::{AppSettings, Marketplace};
use crate::db::store::{BookRecord, BookState};
use serde::{Deserialize, Serialize};

/// Summary DTO of an account profile sent to the WebView2 UI (never exposes private keys or tokens).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileSummary {
    pub profile_key: String,
    pub alias: String,
    pub marketplace: Marketplace,
    pub marketplace_label: String,
    pub customer_name: String,
    pub device_name: String,
    pub pre_amazon: bool,
    pub web_library_url: String,
    pub web_home_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PathsSummary {
    pub root_dir: String,
    pub data_dir: String,
    pub downloads_dir: String,
    pub webview2_dir: String,
    pub logs_dir: String,
}

/// Commands invoked from the WebView2 frontend via `window.ipc.postMessage(JSON.stringify(...))`.
#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum UiCommand {
    Init,
    #[serde(rename = "start_oauth_login")]
    StartOAuthLogin {
        marketplace: Marketplace,
        pre_amazon: bool,
    },
    #[serde(rename = "submit_manual_oauth_url")]
    SubmitManualOAuthUrl {
        callback_url: String,
    },
    SwitchProfile {
        profile_key: String,
    },
    RenameProfile {
        profile_key: String,
        alias: String,
    },
    RemoveProfile {
        profile_key: String,
        deregister_remote: bool,
    },
    SyncLibrary {
        full_resync: bool,
    },
    DownloadBooks {
        asins: Vec<String>,
    },
    CancelDownloads,
    SaveSettings {
        settings: AppSettings,
    },
    /// Extra feature: opens the embedded portable WebView2 Account Web Portal window
    /// pointing to the active profile's Audible web account & library.
    OpenAccountWebPortal {
        url: Option<String>,
    },
    OpenExternalUrl {
        url: String,
    },
    OpenDownloadsFolder,
    OpenDataFolder,
}

/// Events pushed from the Rust backend to the WebView2 frontend via `window.__onBackendEvent(...)`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum UiEvent {
    Bootstrap {
        profiles: Vec<ProfileSummary>,
        active_profile_key: Option<String>,
        books: Vec<BookRecord>,
        settings: AppSettings,
        paths: PathsSummary,
    },
    ProfilesUpdated {
        profiles: Vec<ProfileSummary>,
        active_profile_key: Option<String>,
    },
    BooksUpdated {
        books: Vec<BookRecord>,
    },
    BookProgress {
        asin: String,
        stage: String,
        percent: f64,
        detail: String,
    },
    BookStateChanged {
        asin: String,
        state: BookState,
    },
    PipelineFinished,
    #[serde(rename = "oauth_url_updated")]
    OAuthUrlUpdated {
        url: String,
        has_code: bool,
    },
    SyncStatus {
        busy: bool,
        message: String,
    },
    Log {
        level: String,
        message: String,
    },
}
