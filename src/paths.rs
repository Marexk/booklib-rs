use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Manages the strictly portable directory tree next to the executable:
/// `<exe_dir>/data/` for all application state, SQLite DB, encrypted profiles, covers, logs, and WebView2 profile;
/// `<exe_dir>/dw/` for all downloaded and exported audiobook files.
#[derive(Debug, Clone)]
pub struct PortablePaths {
    pub root_dir: PathBuf,
    pub data_dir: PathBuf,
    pub downloads_dir: PathBuf,
    pub covers_dir: PathBuf,
    pub webview2_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub db_file: PathBuf,
    pub profiles_file: PathBuf,
    pub vault_key_file: PathBuf,
    pub settings_file: PathBuf,
}

impl PortablePaths {
    /// Resolves the directory containing the running executable and ensures
    /// `data/` and `dw/` subdirectories exist.
    pub fn initialize() -> io::Result<Self> {
        let exe_path = std::env::current_exe()?;
        let root_dir = exe_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));

        Self::from_root(root_dir)
    }

    pub fn from_root(root_dir: PathBuf) -> io::Result<Self> {
        let data_dir = root_dir.join("data");
        let downloads_dir = root_dir.join("dw");
        let covers_dir = data_dir.join("covers");
        let webview2_dir = data_dir.join("webview2");
        let logs_dir = data_dir.join("logs");

        for dir in [&data_dir, &downloads_dir, &covers_dir, &webview2_dir, &logs_dir] {
            fs::create_dir_all(dir)?;
        }

        Ok(Self {
            db_file: data_dir.join("library.db"),
            profiles_file: data_dir.join("profiles.enc"),
            vault_key_file: data_dir.join("vault.key"),
            settings_file: data_dir.join("settings.json"),
            root_dir,
            data_dir,
            downloads_dir,
            covers_dir,
            webview2_dir,
            logs_dir,
        })
    }

    /// Configures environment variables BEFORE WebView2 initialization so that
    /// Microsoft Edge WebView2 never writes cache, cookies, or EBWebView data to %LOCALAPPDATA%.
    pub fn enforce_portable_webview2_env(&self) {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &self.webview2_dir);
        #[cfg(target_os = "linux")]
        {
            let xdg_data = self.webview2_dir.join("xdg_data");
            let xdg_cache = self.webview2_dir.join("xdg_cache");
            let xdg_config = self.webview2_dir.join("xdg_config");
            let _ = fs::create_dir_all(&xdg_data);
            let _ = fs::create_dir_all(&xdg_cache);
            let _ = fs::create_dir_all(&xdg_config);
            std::env::set_var("XDG_DATA_HOME", xdg_data);
            std::env::set_var("XDG_CACHE_HOME", xdg_cache);
            std::env::set_var("XDG_CONFIG_HOME", xdg_config);
        }
    }

    /// Sanitizes an audiobook title + ASIN into a safe Windows filename stem inside `dw/`.
    pub fn download_stem(&self, title: &str, asin: &str, part: Option<i32>) -> PathBuf {
        let clean_title: String = title
            .chars()
            .map(|c| match c {
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
                c if c.is_control() => '_',
                _ => c,
            })
            .collect();
        let trimmed = clean_title.trim().trim_end_matches('.');
        let short: String = trimmed.chars().take(90).collect();
        let stem = match part {
            Some(p) if p > 0 => format!("{}_Part{:02}_{}", short.trim(), p, asin),
            _ => format!("{}_{}", short.trim(), asin),
        };
        self.downloads_dir.join(stem)
    }
}
