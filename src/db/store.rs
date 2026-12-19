use crate::api::models::{ApiChapter, ApiProduct, ContentLicense};
use crate::config::DownloadQuality;
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BookState {
    Remote,
    LicenseGranted,
    LicenseDenied,
    Downloading,
    DownloadError,
    LocalLocked,
    Unlocking,
    UnlockingFailed,
    LocalUnlocked,
    Exported,
}

impl BookState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Remote => "remote",
            Self::LicenseGranted => "license_granted",
            Self::LicenseDenied => "license_denied",
            Self::Downloading => "downloading",
            Self::DownloadError => "download_error",
            Self::LocalLocked => "local_locked",
            Self::Unlocking => "unlocking",
            Self::UnlockingFailed => "unlocking_failed",
            Self::LocalUnlocked => "local_unlocked",
            Self::Exported => "exported",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "license_granted" => Self::LicenseGranted,
            "license_denied" => Self::LicenseDenied,
            "downloading" => Self::Downloading,
            "download_error" => Self::DownloadError,
            "local_locked" => Self::LocalLocked,
            "unlocking" => Self::Unlocking,
            "unlocking_failed" => Self::UnlockingFailed,
            "local_unlocked" => Self::LocalUnlocked,
            "exported" => Self::Exported,
            _ => Self::Remote,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookRecord {
    pub asin: String,
    pub profile_key: String,
    pub title: String,
    pub subtitle: String,
    pub authors: String,
    pub narrators: String,
    pub series_asin: String,
    pub series_name: String,
    pub series_seq: String,
    pub publisher: String,
    pub summary: String,
    pub language: String,
    pub purchase_date: String,
    pub release_date: String,
    pub runtime_secs: i64,
    pub file_size_bytes: i64,
    pub cover_url: String,
    pub cover_file: String,
    pub sku: String,
    pub state: BookState,
    pub download_stem: String,
    pub license_key: String,
    pub license_iv: String,
    pub quality: String,
    pub channels_suffix: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlatChapter {
    pub title: String,
    pub start_offset_ms: i64,
    pub length_ms: i64,
}

pub struct LibraryStore {
    conn: Connection,
}

impl LibraryStore {
    pub fn open(db_path: &Path) -> Result<Self, DbError> {
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS books (
                asin TEXT NOT NULL,
                profile_key TEXT NOT NULL,
                title TEXT NOT NULL,
                subtitle TEXT NOT NULL DEFAULT '',
                authors TEXT NOT NULL DEFAULT '',
                narrators TEXT NOT NULL DEFAULT '',
                series_asin TEXT NOT NULL DEFAULT '',
                series_name TEXT NOT NULL DEFAULT '',
                series_seq TEXT NOT NULL DEFAULT '',
                publisher TEXT NOT NULL DEFAULT '',
                summary TEXT NOT NULL DEFAULT '',
                language TEXT NOT NULL DEFAULT '',
                purchase_date TEXT NOT NULL DEFAULT '',
                release_date TEXT NOT NULL DEFAULT '',
                runtime_secs INTEGER NOT NULL DEFAULT 0,
                file_size_bytes INTEGER NOT NULL DEFAULT 0,
                cover_url TEXT NOT NULL DEFAULT '',
                cover_file TEXT NOT NULL DEFAULT '',
                sku TEXT NOT NULL DEFAULT '',
                state TEXT NOT NULL DEFAULT 'remote',
                download_stem TEXT NOT NULL DEFAULT '',
                license_key TEXT NOT NULL DEFAULT '',
                license_iv TEXT NOT NULL DEFAULT '',
                quality TEXT NOT NULL DEFAULT '',
                channels_suffix TEXT NOT NULL DEFAULT '',
                brand_intro_ms INTEGER NOT NULL DEFAULT 0,
                brand_outro_ms INTEGER NOT NULL DEFAULT 0,
                chapters_json TEXT NOT NULL DEFAULT '[]',
                raw_product_json TEXT NOT NULL DEFAULT '{}',
                updated_at TEXT NOT NULL DEFAULT '',
                PRIMARY KEY (asin, profile_key)
            );

            CREATE INDEX IF NOT EXISTS idx_books_profile ON books(profile_key);
            CREATE INDEX IF NOT EXISTS idx_books_purchase ON books(profile_key, purchase_date);
            ",
        )?;

        Ok(Self { conn })
    }

    pub fn latest_purchase_date(&self, profile_key: &str) -> Result<Option<DateTime<Utc>>, DbError> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT MAX(purchase_date) FROM books WHERE profile_key = ?1 AND purchase_date != ''",
                params![profile_key],
                |row| row.get(0),
            )
            .optional()?
            .flatten();

        Ok(raw.and_then(|s| DateTime::parse_from_rfc3339(&s).ok().map(|d| d.with_timezone(&Utc))))
    }

    pub fn upsert_products(
        &mut self,
        profile_key: &str,
        products: &[ApiProduct],
    ) -> Result<usize, DbError> {
        let tx = self.conn.transaction()?;
        let now = Utc::now().to_rfc3339();
        let mut count = 0usize;

        for p in products {
            let authors = p
                .authors
                .as_ref()
                .map(|v| {
                    v.iter()
                        .filter_map(|a| a.name.as_deref())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let narrators = p
                .narrators
                .as_ref()
                .map(|v| {
                    v.iter()
                        .filter_map(|n| n.name.as_deref())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let (series_asin, series_name, series_seq) = p
                .series
                .as_ref()
                .and_then(|s| s.first())
                .map(|s| {
                    (
                        s.asin.clone().unwrap_or_default(),
                        s.title.clone().unwrap_or_default(),
                        s.sequence.clone().unwrap_or_default(),
                    )
                })
                .unwrap_or_default();
            let cover_url = p
                .product_images
                .as_ref()
                .and_then(|i| i.img_500.clone())
                .unwrap_or_default();
            let runtime_secs = i64::from(p.runtime_length_min.unwrap_or(0)) * 60;
            let raw_json = serde_json::to_string(p)?;

            tx.execute(
                "
                INSERT INTO books (
                    asin, profile_key, title, subtitle, authors, narrators,
                    series_asin, series_name, series_seq, publisher, summary, language,
                    purchase_date, release_date, runtime_secs, cover_url, sku, raw_product_json, updated_at
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6,
                    ?7, ?8, ?9, ?10, ?11, ?12,
                    ?13, ?14, ?15, ?16, ?17, ?18, ?19
                )
                ON CONFLICT(asin, profile_key) DO UPDATE SET
                    title = excluded.title,
                    subtitle = excluded.subtitle,
                    authors = excluded.authors,
                    narrators = excluded.narrators,
                    series_asin = excluded.series_asin,
                    series_name = excluded.series_name,
                    series_seq = excluded.series_seq,
                    publisher = excluded.publisher,
                    summary = excluded.summary,
                    language = excluded.language,
                    purchase_date = excluded.purchase_date,
                    release_date = excluded.release_date,
                    runtime_secs = CASE WHEN books.runtime_secs = 0 THEN excluded.runtime_secs ELSE books.runtime_secs END,
                    cover_url = excluded.cover_url,
                    sku = excluded.sku,
                    raw_product_json = excluded.raw_product_json,
                    updated_at = excluded.updated_at
                ",
                params![
                    p.asin,
                    profile_key,
                    p.title.as_deref().unwrap_or("Sin título"),
                    p.subtitle.as_deref().unwrap_or(""),
                    authors,
                    narrators,
                    series_asin,
                    series_name,
                    series_seq,
                    p.publisher_name.as_deref().unwrap_or(""),
                    p.publisher_summary
                        .as_deref()
                        .or(p.merchandising_summary.as_deref())
                        .unwrap_or(""),
                    p.language.as_deref().unwrap_or(""),
                    p.purchase_date.as_deref().unwrap_or(""),
                    p.release_date.as_deref().unwrap_or(""),
                    runtime_secs,
                    cover_url,
                    p.sku.as_deref().unwrap_or(""),
                    raw_json,
                    now
                ],
            )?;
            count += 1;
        }

        tx.commit()?;
        Ok(count)
    }

    pub fn list_books(&self, profile_key: &str) -> Result<Vec<BookRecord>, DbError> {
        let mut stmt = self.conn.prepare(
            "
            SELECT
                asin, profile_key, title, subtitle, authors, narrators,
                series_asin, series_name, series_seq, publisher, summary, language,
                purchase_date, release_date, runtime_secs, file_size_bytes,
                cover_url, cover_file, sku, state, download_stem,
                license_key, license_iv, quality, channels_suffix
            FROM books
            WHERE profile_key = ?1
            ORDER BY purchase_date DESC, title ASC
            ",
        )?;

        let rows = stmt.query_map(params![profile_key], |row| {
            let state_str: String = row.get(19)?;
            Ok(BookRecord {
                asin: row.get(0)?,
                profile_key: row.get(1)?,
                title: row.get(2)?,
                subtitle: row.get(3)?,
                authors: row.get(4)?,
                narrators: row.get(5)?,
                series_asin: row.get(6)?,
                series_name: row.get(7)?,
                series_seq: row.get(8)?,
                publisher: row.get(9)?,
                summary: row.get(10)?,
                language: row.get(11)?,
                purchase_date: row.get(12)?,
                release_date: row.get(13)?,
                runtime_secs: row.get(14)?,
                file_size_bytes: row.get(15)?,
                cover_url: row.get(16)?,
                cover_file: row.get(17)?,
                sku: row.get(18)?,
                state: BookState::from_str(&state_str),
                download_stem: row.get(20)?,
                license_key: row.get(21)?,
                license_iv: row.get(22)?,
                quality: row.get(23)?,
                channels_suffix: row.get(24)?,
            })
        })?;

        let mut books = Vec::new();
        for row in rows {
            books.push(row?);
        }
        Ok(books)
    }

    pub fn get_book(&self, profile_key: &str, asin: &str) -> Result<Option<BookRecord>, DbError> {
        let books = self.list_books(profile_key)?;
        Ok(books.into_iter().find(|b| b.asin == asin))
    }

    pub fn set_cover_file(&self, profile_key: &str, asin: &str, cover_file: &str) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE books SET cover_file = ?1 WHERE profile_key = ?2 AND asin = ?3",
            params![cover_file, profile_key, asin],
        )?;
        Ok(())
    }

    pub fn update_state(&self, profile_key: &str, asin: &str, state: BookState) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE books SET state = ?1, updated_at = ?2 WHERE profile_key = ?3 AND asin = ?4",
            params![state.as_str(), Utc::now().to_rfc3339(), profile_key, asin],
        )?;
        Ok(())
    }

    pub fn save_license(
        &self,
        profile_key: &str,
        asin: &str,
        license: &ContentLicense,
        quality: DownloadQuality,
        download_stem: &str,
    ) -> Result<(), DbError> {
        let (key, iv) = license
            .decoded_voucher
            .as_ref()
            .map(|v| (v.key.as_str(), v.iv.as_str()))
            .unwrap_or(("", ""));

        let meta = license.content_metadata.as_ref();
        let file_size = meta
            .and_then(|m| m.content_reference.as_ref())
            .and_then(|r| r.content_size_in_bytes)
            .unwrap_or(0);
        let ch_info = meta.and_then(|m| m.chapter_info.as_ref());
        let runtime_secs = ch_info.and_then(|c| c.runtime_length_sec).unwrap_or(0);
        let intro_ms = ch_info.and_then(|c| c.brand_intro_duration_ms).unwrap_or(0);
        let outro_ms = ch_info.and_then(|c| c.brand_outro_duration_ms).unwrap_or(0);

        let mut flat = Vec::new();
        if let Some(chapters) = ch_info.and_then(|c| c.chapters.as_ref()) {
            flatten_chapters(chapters, &mut flat);
        }
        let chapters_json = serde_json::to_string(&flat)?;

        self.conn.execute(
            "
            UPDATE books SET
                state = ?1,
                license_key = ?2,
                license_iv = ?3,
                quality = ?4,
                download_stem = ?5,
                file_size_bytes = CASE WHEN ?6 > 0 THEN ?6 ELSE file_size_bytes END,
                runtime_secs = CASE WHEN ?7 > 0 THEN ?7 ELSE runtime_secs END,
                brand_intro_ms = ?8,
                brand_outro_ms = ?9,
                chapters_json = ?10,
                updated_at = ?11
            WHERE profile_key = ?12 AND asin = ?13
            ",
            params![
                BookState::LicenseGranted.as_str(),
                key,
                iv,
                quality.as_api_str(),
                download_stem,
                file_size,
                runtime_secs,
                intro_ms,
                outro_ms,
                chapters_json,
                Utc::now().to_rfc3339(),
                profile_key,
                asin
            ],
        )?;
        Ok(())
    }

    pub fn save_channels_suffix(
        &self,
        profile_key: &str,
        asin: &str,
        suffix: &str,
    ) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE books SET channels_suffix = ?1 WHERE profile_key = ?2 AND asin = ?3",
            params![suffix, profile_key, asin],
        )?;
        Ok(())
    }

    pub fn get_export_payload(
        &self,
        profile_key: &str,
        asin: &str,
    ) -> Result<Option<(i64, i64, i64, Vec<FlatChapter>, String)>, DbError> {
        let row: Option<(i64, i64, i64, String, String)> = self
            .conn
            .query_row(
                "SELECT runtime_secs, brand_intro_ms, brand_outro_ms, chapters_json, raw_product_json
                 FROM books WHERE profile_key = ?1 AND asin = ?2",
                params![profile_key, asin],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;

        match row {
            Some((runtime, intro, outro, ch_json, raw_prod)) => {
                let chapters: Vec<FlatChapter> = serde_json::from_str(&ch_json).unwrap_or_default();
                Ok(Some((runtime, intro, outro, chapters, raw_prod)))
            }
            None => Ok(None),
        }
    }


    pub fn list_series_raw_products(
        &self,
        profile_key: &str,
        series_asin: &str,
    ) -> Result<Vec<String>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT raw_product_json FROM books
             WHERE profile_key = ?1 AND series_asin = ?2 AND raw_product_json != '{}'
             ORDER BY CAST(series_seq AS REAL) ASC, series_seq ASC, title ASC",
        )?;
        let rows = stmt.query_map(params![profile_key, series_asin], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Extracts ordered child part ASINs for multi-part audiobooks from `raw_product_json`.
    pub fn multipart_part_asins(
        &self,
        profile_key: &str,
        asin: &str,
    ) -> Result<Vec<String>, DbError> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT raw_product_json FROM books WHERE profile_key = ?1 AND asin = ?2",
                params![profile_key, asin],
                |r| r.get(0),
            )
            .optional()?;
        let Some(raw_json) = raw else {
            return Ok(Vec::new());
        };
        let Ok(product) = serde_json::from_str::<ApiProduct>(&raw_json) else {
            return Ok(Vec::new());
        };
        let mut parts: Vec<(i32, String)> = product
            .relationships
            .unwrap_or_default()
            .into_iter()
            .filter(|r| {
                r.relationship_to_product.as_deref() == Some("child")
                    && (r.content_delivery_type.as_deref() == Some("AudioPart")
                        || r.relationship_type.as_deref() == Some("component"))
            })
            .filter_map(|r| {
                let part_asin = r.asin?;
                let order = r
                    .sort
                    .as_deref()
                    .or(r.sequence.as_deref())
                    .and_then(|s| s.parse::<i32>().ok())
                    .unwrap_or(0);
                Some((order, part_asin))
            })
            .collect();
        parts.sort_by_key(|(ord, _)| *ord);
        Ok(parts.into_iter().map(|(_, a)| a).collect())
    }

    /// Reconciles database status against actual files present in `dw/`.
    pub fn reconcile_local_files(&self, profile_key: &str) -> Result<(), DbError> {
        let books = self.list_books(profile_key)?;
        for book in books {
            if book.download_stem.is_empty() {
                continue;
            }
            let m4b = format!("{}{}.m4b", book.download_stem, book.channels_suffix);
            let m4b_plain = format!("{}.m4b", book.download_stem);
            let aaxc = format!("{}{}.aaxc", book.download_stem, book.channels_suffix);
            let aaxc_plain = format!("{}.aaxc", book.download_stem);

            let has_m4b = Path::new(&m4b).exists() || Path::new(&m4b_plain).exists();
            let has_aaxc = Path::new(&aaxc).exists() || Path::new(&aaxc_plain).exists();

            let reconciled = if has_m4b {
                if book.state == BookState::Exported {
                    BookState::Exported
                } else {
                    BookState::LocalUnlocked
                }
            } else if has_aaxc {
                BookState::LocalLocked
            } else if matches!(
                book.state,
                BookState::Downloading | BookState::Unlocking | BookState::LocalLocked | BookState::LocalUnlocked
            ) {
                BookState::Remote
            } else {
                book.state
            };

            if reconciled != book.state {
                self.update_state(profile_key, &book.asin, reconciled)?;
            }
        }
        Ok(())
    }
}

fn flatten_chapters(nodes: &[ApiChapter], out: &mut Vec<FlatChapter>) {
    for node in nodes {
        out.push(FlatChapter {
            title: node.title.clone().unwrap_or_else(|| "Capítulo".to_string()),
            start_offset_ms: node.start_offset_ms.unwrap_or(0),
            length_ms: node.length_ms.unwrap_or(0),
        });
        if let Some(children) = &node.chapters {
            flatten_chapters(children, out);
        }
    }
}
