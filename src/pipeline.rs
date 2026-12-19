use crate::api::client::AudibleClient;
use crate::auth::registration::AccountProfile;
use crate::config::AppSettings;
use crate::db::store::{BookState, LibraryStore};
use crate::media::aaxc::decrypt_aaxc_to_m4b;
use crate::media::exporter::export_book_metadata;
use crate::paths::PortablePaths;
use crate::ui::ipc::UiEvent;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;

/// Orchestrates license acquisition -> streaming download to `dw/` ->
/// pure-Rust AAXC-to-M4B decryption -> JSON metadata export, emitting real-time UI events.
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

    emit(UiEvent::Log {
        level: "info".into(),
        message: format!("Iniciando descarga de {} audiolibro(s) en dw/...", total),
    });

    for (idx, asin) in asins.into_iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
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

        let stem_path = if book.download_stem.is_empty() {
            paths.download_stem(&book.title, &book.asin, None)
        } else {
            PathBuf::from(&book.download_stem)
        };
        let stem_str = stem_path.to_string_lossy().to_string();

        // 1. License request
        emit(UiEvent::BookProgress {
            asin: asin.clone(),
            stage: "license".into(),
            percent: 0.0,
            detail: format!("({}/{}) Solicitando licencia...", idx + 1, total),
        });

        let license = match client
            .request_download_license(&profile, &asin, settings.download_quality)
            .await
        {
            Ok(lic) => {
                if let Ok(guard) = db.lock() {
                    let _ = guard.save_license(
                        &profile.profile_key,
                        &asin,
                        &lic,
                        settings.download_quality,
                        &stem_str,
                    );
                }
                lic
            }
            Err(err) => {
                if let Ok(guard) = db.lock() {
                    let _ = guard.update_state(&profile.profile_key, &asin, BookState::LicenseDenied);
                }
                emit(UiEvent::Log {
                    level: "error".into(),
                    message: format!("Licencia denegada para {}: {}", book.title, err),
                });
                emit(UiEvent::BookStateChanged {
                    asin: asin.clone(),
                    state: BookState::LicenseDenied,
                });
                continue;
            }
        };

        let Some(download_url) = license
            .content_metadata
            .as_ref()
            .and_then(|m| m.content_url.as_ref())
            .and_then(|u| u.offline_url.clone())
        else {
            if let Ok(guard) = db.lock() {
                let _ = guard.update_state(&profile.profile_key, &asin, BookState::DownloadError);
            }
            emit(UiEvent::Log {
                level: "error".into(),
                message: format!("La licencia de {} no incluyó URL de descarga.", book.title),
            });
            continue;
        };

        // 2. Download encrypted .aaxc stream into dw/
        let aaxc_path = PathBuf::from(format!("{}.aaxc", stem_str));
        if let Ok(guard) = db.lock() {
            let _ = guard.update_state(&profile.profile_key, &asin, BookState::Downloading);
        }
        emit(UiEvent::BookStateChanged {
            asin: asin.clone(),
            state: BookState::Downloading,
        });

        let emit_dl = emit.clone();
        let asin_dl = asin.clone();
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
                            "Descargando {:.1} MB / {:.1} MB",
                            done as f64 / 1_048_576.0,
                            total_bytes.unwrap_or(0) as f64 / 1_048_576.0
                        ),
                    });
                },
            )
            .await;

        if let Err(err) = dl_res {
            if let Ok(guard) = db.lock() {
                let _ = guard.update_state(&profile.profile_key, &asin, BookState::DownloadError);
            }
            emit(UiEvent::Log {
                level: "error".into(),
                message: format!("Error descargando {}: {}", book.title, err),
            });
            emit(UiEvent::BookStateChanged {
                asin: asin.clone(),
                state: BookState::DownloadError,
            });
            continue;
        }

        if let Ok(guard) = db.lock() {
            let _ = guard.update_state(&profile.profile_key, &asin, BookState::LocalLocked);
        }
        emit(UiEvent::BookStateChanged {
            asin: asin.clone(),
            state: BookState::LocalLocked,
        });

        // 3. Optional pure-Rust AAXC -> M4B decryption
        if settings.auto_decrypt_to_m4b {
            if let Some(voucher) = license.decoded_voucher.clone() {
                let _permit = decrypt_semaphore.acquire().await.unwrap();
                if let Ok(guard) = db.lock() {
                    let _ = guard.update_state(&profile.profile_key, &asin, BookState::Unlocking);
                }
                emit(UiEvent::BookStateChanged {
                    asin: asin.clone(),
                    state: BookState::Unlocking,
                });

                let m4b_path = PathBuf::from(format!("{}.m4b", stem_str));
                let aaxc_clone = aaxc_path.clone();
                let m4b_clone = m4b_path.clone();
                let cancel_dec = cancel_flag.clone();
                let emit_dec = emit.clone();
                let asin_dec = asin.clone();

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
                                detail: format!("Procesando M4B {:.0}%", ratio * 100.0),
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
                                let final_aaxc =
                                    PathBuf::from(format!("{}{}.aaxc", stem_str, suffix));
                                let _ = fs::rename(&aaxc_path, &final_aaxc);
                            }
                            if let Ok(guard) = db.lock() {
                                let _ = guard.save_channels_suffix(
                                    &profile.profile_key,
                                    &asin,
                                    suffix,
                                );
                            }
                        }

                        if !settings.keep_encrypted_aaxc {
                            let _ = fs::remove_file(&aaxc_path);
                        }

                        if let Ok(guard) = db.lock() {
                            let _ = guard.update_state(
                                &profile.profile_key,
                                &asin,
                                BookState::LocalUnlocked,
                            );
                        }
                        emit(UiEvent::BookStateChanged {
                            asin: asin.clone(),
                            state: BookState::LocalUnlocked,
                        });

                        // 4. Export metadata JSON sidecars
                        if settings.export_metadata_json {
                            let payload = {
                                let guard = db.lock().unwrap();
                                guard.get_export_payload(&profile.profile_key, &asin).ok().flatten()
                            };
                            if let Some((runtime, intro, outro, chapters, raw_prod)) = payload {
                                if export_book_metadata(
                                    &paths.downloads_dir,
                                    &book,
                                    runtime,
                                    intro,
                                    outro,
                                    &chapters,
                                    &raw_prod,
                                )
                                .is_ok()
                                {
                                    if let Ok(guard) = db.lock() {
                                        let _ = guard.update_state(
                                            &profile.profile_key,
                                            &asin,
                                            BookState::Exported,
                                        );
                                    }
                                    emit(UiEvent::BookStateChanged {
                                        asin: asin.clone(),
                                        state: BookState::Exported,
                                    });
                                }
                            }
                        }

                        emit(UiEvent::Log {
                            level: "info".into(),
                            message: format!(
                                "Completado: {} ({} muestras procesadas, {})",
                                book.title,
                                info.samples_decrypted,
                                if info.channels == 1 { "Mono" } else { "Stereo" }
                            ),
                        });
                    }
                    Ok(Err(err)) => {
                        if let Ok(guard) = db.lock() {
                            let _ = guard.update_state(
                                &profile.profile_key,
                                &asin,
                                BookState::UnlockingFailed,
                            );
                        }
                        emit(UiEvent::Log {
                            level: "error".into(),
                            message: format!("Error procesando {}: {}", book.title, err),
                        });
                        emit(UiEvent::BookStateChanged {
                            asin: asin.clone(),
                            state: BookState::UnlockingFailed,
                        });
                    }
                    Err(join_err) => {
                        emit(UiEvent::Log {
                            level: "error".into(),
                            message: format!("Fallo interno de hilo: {}", join_err),
                        });
                    }
                }
            }
        }
    }

    emit(UiEvent::PipelineFinished);
}
