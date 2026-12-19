use crate::api::client::AudibleClient;
use crate::auth::registration::AccountProfile;
use crate::config::AppSettings;
use crate::db::store::{BookRecord, BookState, FlatChapter, LibraryStore};
use crate::media::aaxc::decrypt_aaxc_to_m4b;
use crate::media::exporter::{export_book_metadata, export_series_metadata};
use crate::paths::PortablePaths;
use crate::ui::ipc::UiEvent;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;

/// Orchestrates license acquisition -> streaming download to `dw/` ->
/// pure-Rust AAXC-to-M4B decryption -> JSON metadata & series export (including multi-part books).
pub async fn run_download_pipeline<E>(
    asins: Vec<String>,
    profile: AccountProfile,
    settings: AppSettings,
    paths: PortablePaths,
    client: Arc<AudibleClient>,
    db: Arc<Mutex<LibraryStore>>,
    cancel_flag: Arc<AtomicBool>,
    emit: E,
) where
    E: Fn(UiEvent) + Send + Sync + Clone + 'static,
{
    let decrypt_semaphore = Arc::new(Semaphore::new(1));
    let total = asins.len();

    tracing::info!("Iniciando descarga de {} audiolibro(s)", total);
    emit(UiEvent::Log {
        level: "info".into(),
        message: format!("Iniciando descarga de {} audiolibro(s) en dw/...", total),
    });

    for (idx, asin) in asins.into_iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            tracing::warn!("Cola de descargas cancelada por el usuario");
            emit(UiEvent::Log {
                level: "warn".into(),
                message: "Cola de descargas cancelada por el usuario.".into(),
            });
            break;
        }

        let book = {
            let guard = db.lock().unwrap();
            guard.get_book(&profile.profile_key, &asin).ok().flatten()
        };

        let Some(book) = book else {
            emit(UiEvent::Log {
                level: "error".into(),
                message: format!("No se encontró el ASIN {} en la base local.", asin),
            });
            continue;
        };

        // Check whether this book should be processed as multi-part components
        let child_parts = if settings.multi_part_download {
            db.lock()
                .unwrap()
                .multipart_part_asins(&profile.profile_key, &asin)
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        if !child_parts.is_empty() {
            emit(UiEvent::Log {
                level: "info".into(),
                message: format!(
                    "{}: detectadas {} parte(s); descargando en modo multiparte...",
                    book.title,
                    child_parts.len()
                ),
            });
            let mut all_ok = true;
            for (part_idx, part_asin) in child_parts.iter().enumerate() {
                if cancel_flag.load(Ordering::Relaxed) {
                    all_ok = false;
                    break;
                }
                let part_num = (part_idx + 1) as i32;
                let fetched_meta = client
                    .fetch_product(&profile, part_asin)
                    .await
                    .ok()
                    .flatten();
                let raw_part_json = fetched_meta
                    .as_ref()
                    .and_then(|p| serde_json::to_string(p).ok())
                    .unwrap_or_else(|| "{}".to_string());
                let part_sku = fetched_meta
                    .as_ref()
                    .and_then(|p| p.sku.clone())
                    .unwrap_or_else(|| book.sku.clone());
                let stem = paths.download_stem(&book.title, part_asin, Some(part_num));

                let ok = process_single_unit(
                    &book,
                    part_asin,
                    &part_sku,
                    &raw_part_json,
                    stem,
                    format!("Parte {}/{}", part_num, child_parts.len()),
                    &profile,
                    &settings,
                    &paths,
                    &client,
                    &db,
                    &decrypt_semaphore,
                    &cancel_flag,
                    &emit,
                )
                .await;
                if !ok {
                    all_ok = false;
                }
            }

            if all_ok && settings.export_metadata_json {
                export_series_if_applicable(&paths, &db, &profile.profile_key, &book);
                if let Ok(guard) = db.lock() {
                    let _ = guard.update_state(&profile.profile_key, &asin, BookState::Exported);
                }
                emit(UiEvent::BookStateChanged {
                    asin: asin.clone(),
                    state: BookState::Exported,
                });
            }
            continue;
        }

        // Standard single-file audiobook flow
        let stem_path = if book.download_stem.is_empty() {
            paths.download_stem(&book.title, &book.asin, None)
        } else {
            PathBuf::from(&book.download_stem)
        };
        let raw_prod_json = db
            .lock()
            .unwrap()
            .get_export_payload(&profile.profile_key, &asin)
            .ok()
            .flatten()
            .map(|(_, _, _, _, raw)| raw)
            .unwrap_or_else(|| "{}".to_string());

        let ok = process_single_unit(
            &book,
            &asin,
            &book.sku,
            &raw_prod_json,
            stem_path,
            format!("({}/{})", idx + 1, total),
            &profile,
            &settings,
            &paths,
            &client,
            &db,
            &decrypt_semaphore,
            &cancel_flag,
            &emit,
        )
        .await;

        if ok && settings.export_metadata_json {
            export_series_if_applicable(&paths, &db, &profile.profile_key, &book);
        }
    }

    emit(UiEvent::PipelineFinished);
}

#[allow(clippy::too_many_arguments)]
async fn process_single_unit<E>(
    parent_book: &BookRecord,
    unit_asin: &str,
    unit_sku: &str,
    raw_unit_json: &str,
    stem_path: PathBuf,
    label_prefix: String,
    profile: &AccountProfile,
    settings: &AppSettings,
    paths: &PortablePaths,
    client: &Arc<AudibleClient>,
    db: &Arc<Mutex<LibraryStore>>,
    decrypt_semaphore: &Arc<Semaphore>,
    cancel_flag: &Arc<AtomicBool>,
    emit: &E,
) -> bool
where
    E: Fn(UiEvent) + Send + Sync + Clone + 'static,
{
    let parent_asin = parent_book.asin.clone();
    let stem_str = stem_path.to_string_lossy().to_string();

    emit(UiEvent::BookProgress {
        asin: parent_asin.clone(),
        stage: "license".into(),
        percent: 0.0,
        detail: format!("{} Solicitando licencia...", label_prefix),
    });

    let license = match client
        .request_download_license(profile, unit_asin, settings.download_quality)
        .await
    {
        Ok(lic) => {
            if unit_asin == parent_book.asin {
                if let Ok(guard) = db.lock() {
                    let _ = guard.save_license(
                        &profile.profile_key,
                        &parent_asin,
                        &lic,
                        settings.download_quality,
                        &stem_str,
                    );
                }
            }
            lic
        }
        Err(err) => {
            if let Ok(guard) = db.lock() {
                let _ = guard.update_state(
                    &profile.profile_key,
                    &parent_asin,
                    BookState::LicenseDenied,
                );
            }
            tracing::error!("Licencia denegada para {}: {}", unit_asin, err);
            emit(UiEvent::Log {
                level: "error".into(),
                message: format!("Licencia denegada para {}: {}", parent_book.title, err),
            });
            emit(UiEvent::BookStateChanged {
                asin: parent_asin,
                state: BookState::LicenseDenied,
            });
            return false;
        }
    };

    let Some(download_url) = license
        .content_metadata
        .as_ref()
        .and_then(|m| m.content_url.as_ref())
        .and_then(|u| u.offline_url.clone())
    else {
        if let Ok(guard) = db.lock() {
            let _ = guard.update_state(
                &profile.profile_key,
                &parent_asin,
                BookState::DownloadError,
            );
        }
        emit(UiEvent::Log {
            level: "error".into(),
            message: format!("La licencia de {} no incluyó URL de descarga.", unit_asin),
        });
        return false;
    };

    let aaxc_path = PathBuf::from(format!("{}.aaxc", stem_str));
    if let Ok(guard) = db.lock() {
        let _ = guard.update_state(&profile.profile_key, &parent_asin, BookState::Downloading);
    }
    emit(UiEvent::BookStateChanged {
        asin: parent_asin.clone(),
        state: BookState::Downloading,
    });

    let emit_dl = emit.clone();
    let asin_dl = parent_asin.clone();
    let prefix_dl = label_prefix.clone();
    let dl_res = client
        .download_stream(
            &download_url,
            &aaxc_path,
            cancel_flag.clone(),
            move |done, total_bytes| {
                let pct = total_bytes
                    .filter(|&t| t > 0)
                    .map(|t| (done as f64 / t as f64) * 100.0)
                    .unwrap_or(0.0);
                emit_dl(UiEvent::BookProgress {
                    asin: asin_dl.clone(),
                    stage: "downloading".into(),
                    percent: pct,
                    detail: format!(
                        "{} {:.1} / {:.1} MB",
                        prefix_dl,
                        done as f64 / 1_048_576.0,
                        total_bytes.unwrap_or(0) as f64 / 1_048_576.0
                    ),
                });
            },
        )
        .await;

    let downloaded_bytes = match dl_res {
        Ok(b) => b as i64,
        Err(err) => {
            if let Ok(guard) = db.lock() {
                let _ = guard.update_state(
                    &profile.profile_key,
                    &parent_asin,
                    BookState::DownloadError,
                );
            }
            tracing::error!("Error descargando {}: {}", unit_asin, err);
            emit(UiEvent::Log {
                level: "error".into(),
                message: format!("Error descargando {}: {}", parent_book.title, err),
            });
            emit(UiEvent::BookStateChanged {
                asin: parent_asin,
                state: BookState::DownloadError,
            });
            return false;
        }
    };

    if let Ok(guard) = db.lock() {
        let _ = guard.update_state(&profile.profile_key, &parent_asin, BookState::LocalLocked);
    }
    emit(UiEvent::BookStateChanged {
        asin: parent_asin.clone(),
        state: BookState::LocalLocked,
    });

    if !settings.auto_decrypt_to_m4b {
        return true;
    }

    let Some(voucher) = license.decoded_voucher.clone() else {
        return true;
    };

    let _permit = decrypt_semaphore.acquire().await.unwrap();
    if let Ok(guard) = db.lock() {
        let _ = guard.update_state(&profile.profile_key, &parent_asin, BookState::Unlocking);
    }
    emit(UiEvent::BookStateChanged {
        asin: parent_asin.clone(),
        state: BookState::Unlocking,
    });

    let m4b_path = PathBuf::from(format!("{}.m4b", stem_str));
    let aaxc_clone = aaxc_path.clone();
    let m4b_clone = m4b_path.clone();
    let cancel_dec = cancel_flag.clone();
    let emit_dec = emit.clone();
    let asin_dec = parent_asin.clone();
    let prefix_dec = label_prefix.clone();

    let dec_res = tokio::task::spawn_blocking(move || {
        decrypt_aaxc_to_m4b(
            &aaxc_clone,
            &m4b_clone,
            &voucher.key,
            &voucher.iv,
            cancel_dec,
            move |ratio| {
                emit_dec(UiEvent::BookProgress {
                    asin: asin_dec.clone(),
                    stage: "decrypting".into(),
                    percent: ratio * 100.0,
                    detail: format!("{} M4B {:.0}%", prefix_dec, ratio * 100.0),
                });
            },
        )
    })
    .await;

    match dec_res {
        Ok(Ok(info)) => {
            let suffix = match info.channels {
                1 => "_Mono",
                c if c >= 2 => "_Stereo",
                _ => "",
            };
            if !suffix.is_empty() {
                let final_m4b = PathBuf::from(format!("{}{}.m4b", stem_str, suffix));
                let _ = fs::rename(&m4b_path, &final_m4b);
                if settings.keep_encrypted_aaxc {
                    let final_aaxc = PathBuf::from(format!("{}{}.aaxc", stem_str, suffix));
                    let _ = fs::rename(&aaxc_path, &final_aaxc);
                }
                if unit_asin == parent_book.asin {
                    if let Ok(guard) = db.lock() {
                        let _ = guard.save_channels_suffix(
                            &profile.profile_key,
                            &parent_asin,
                            suffix,
                        );
                    }
                }
            }

            if !settings.keep_encrypted_aaxc {
                let _ = fs::remove_file(&aaxc_path);
            }

            if let Ok(guard) = db.lock() {
                let _ = guard.update_state(
                    &profile.profile_key,
                    &parent_asin,
                    BookState::LocalUnlocked,
                );
            }
            emit(UiEvent::BookStateChanged {
                asin: parent_asin.clone(),
                state: BookState::LocalUnlocked,
            });

            if settings.export_metadata_json {
                let ch_info = license
                    .content_metadata
                    .as_ref()
                    .and_then(|m| m.chapter_info.as_ref());
                let runtime_secs = ch_info
                    .and_then(|c| c.runtime_length_sec)
                    .unwrap_or(parent_book.runtime_secs);
                let intro_ms = ch_info.and_then(|c| c.brand_intro_duration_ms).unwrap_or(0);
                let outro_ms = ch_info.and_then(|c| c.brand_outro_duration_ms).unwrap_or(0);
                let mut chapters = Vec::new();
                if let Some(nodes) = ch_info.and_then(|c| c.chapters.as_ref()) {
                    flatten_license_chapters(nodes, &mut chapters);
                }
                if export_book_metadata(
                    &paths.downloads_dir,
                    unit_asin,
                    unit_sku,
                    downloaded_bytes,
                    runtime_secs,
                    intro_ms,
                    outro_ms,
                    &chapters,
                    raw_unit_json,
                )
                .is_ok()
                {
                    if let Ok(guard) = db.lock() {
                        let _ = guard.update_state(
                            &profile.profile_key,
                            &parent_asin,
                            BookState::Exported,
                        );
                    }
                    emit(UiEvent::BookStateChanged {
                        asin: parent_asin.clone(),
                        state: BookState::Exported,
                    });
                }
            }

            tracing::info!(
                "Completado {} ({} muestras, {} ch)",
                unit_asin,
                info.samples_decrypted,
                info.channels
            );
            emit(UiEvent::Log {
                level: "info".into(),
                message: format!(
                    "Completado {} — {} ({})",
                    label_prefix,
                    parent_book.title,
                    if info.channels == 1 { "Mono" } else { "Stereo" }
                ),
            });
            true
        }
        Ok(Err(err)) => {
            if let Ok(guard) = db.lock() {
                let _ = guard.update_state(
                    &profile.profile_key,
                    &parent_asin,
                    BookState::UnlockingFailed,
                );
            }
            tracing::error!("Error procesando {}: {}", unit_asin, err);
            emit(UiEvent::Log {
                level: "error".into(),
                message: format!("Error procesando {}: {}", parent_book.title, err),
            });
            emit(UiEvent::BookStateChanged {
                asin: parent_asin,
                state: BookState::UnlockingFailed,
            });
            false
        }
        Err(join_err) => {
            tracing::error!("Fallo interno de hilo: {}", join_err);
            emit(UiEvent::Log {
                level: "error".into(),
                message: format!("Fallo interno de hilo: {}", join_err),
            });
            false
        }
    }
}

fn export_series_if_applicable(
    paths: &PortablePaths,
    db: &Arc<Mutex<LibraryStore>>,
    profile_key: &str,
    book: &BookRecord,
) {
    if book.series_asin.trim().is_empty() {
        return;
    }
    if let Ok(raw_list) = db
        .lock()
        .unwrap()
        .list_series_raw_products(profile_key, &book.series_asin)
    {
        let _ = export_series_metadata(&paths.downloads_dir, book, &raw_list);
    }
}

fn flatten_license_chapters(
    nodes: &[crate::api::models::ApiChapter],
    out: &mut Vec<FlatChapter>,
) {
    for node in nodes {
        out.push(FlatChapter {
            title: node.title.clone().unwrap_or_else(|| "Capítulo".to_string()),
            start_offset_ms: node.start_offset_ms.unwrap_or(0),
            length_ms: node.length_ms.unwrap_or(0),
        });
        if let Some(children) = &node.chapters {
            flatten_license_chapters(children, out);
        }
    }
}
