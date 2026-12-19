use crate::api::models::{
    ApiChapter, ApiChapterInfo, ApiProduct, ContentMetadata, ContentReference,
    MetadataExportContainer, SimsBySeriesResponse,
};
use crate::db::store::{BookRecord, FlatChapter};
use std::fs;
use std::path::Path;

/// Exports chapter metadata (`content_metadata_<ASIN>.json`) and product metadata (`<ASIN>.json`)
/// into `dw/` for full compatibility with downstream audiobook tools.
pub fn export_book_metadata(
    dw_dir: &Path,
    asin: &str,
    sku: &str,
    file_size_bytes: i64,
    runtime_secs: i64,
    brand_intro_ms: i64,
    brand_outro_ms: i64,
    chapters: &[FlatChapter],
    raw_product_json: &str,
) -> std::io::Result<()> {
    // 1. Export content_metadata_<ASIN>.json
    let api_chapters: Vec<ApiChapter> = chapters
        .iter()
        .map(|c| ApiChapter {
            length_ms: Some(c.length_ms),
            start_offset_ms: Some(c.start_offset_ms),
            start_offset_sec: Some(c.start_offset_ms / 1000),
            title: Some(c.title.clone()),
            chapters: None,
        })
        .collect();

    let container = MetadataExportContainer {
        content_metadata: ContentMetadata {
            chapter_info: Some(ApiChapterInfo {
                brand_intro_duration_ms: Some(brand_intro_ms),
                brand_outro_duration_ms: Some(brand_outro_ms),
                is_accurate: Some(true),
                runtime_length_ms: Some(runtime_secs * 1000),
                runtime_length_sec: Some(runtime_secs),
                chapters: Some(api_chapters),
            }),
            content_reference: Some(ContentReference {
                acr: None,
                asin: Some(asin.to_string()),
                content_format: Some("M4B".to_string()),
                content_size_in_bytes: Some(file_size_bytes),
                file_version: None,
                marketplace: None,
                sku: Some(sku.to_string()),
                tempo: None,
                version: None,
            }),
            content_url: None,
        },
    };

    let meta_path = dw_dir.join(format!("content_metadata_{}.json", asin));
    let meta_json = serde_json::to_string(&container)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    fs::write(meta_path, meta_json)?;

    // 2. Export <ASIN>.json (wrapped as ProductResponse)
    if !raw_product_json.trim().is_empty() && raw_product_json.trim() != "{}" {
        let product_wrapper = format!(r#"{{"product":{}}}"#, raw_product_json);
        let prod_path = dw_dir.join(format!("{}.json", asin));
        fs::write(prod_path, product_wrapper)?;
    }

    Ok(())
}

/// Exports `series_titles_<SERIES_ASIN>.json` containing all library books in the same series,
/// ordered by sequence, matching the SimsBySeriesResponse schema.
pub fn export_series_metadata(
    dw_dir: &Path,
    book: &BookRecord,
    series_raw_products: &[String],
) -> std::io::Result<()> {
    if book.series_asin.trim().is_empty() || series_raw_products.is_empty() {
        return Ok(());
    }

    let similar_products: Vec<ApiProduct> = series_raw_products
        .iter()
        .filter_map(|raw| serde_json::from_str::<ApiProduct>(raw).ok())
        .collect();

    if similar_products.is_empty() {
        return Ok(());
    }

    let container = SimsBySeriesResponse { similar_products };
    let json = serde_json::to_string(&container)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    let out_path = dw_dir.join(format!("series_titles_{}.json", book.series_asin));
    fs::write(out_path, json)?;
    Ok(())
}
