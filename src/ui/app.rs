use crate::api::client::AudibleClient;
use crate::auth::pkce::OAuthSession;
use crate::auth::registration::{
    deregister_device, refresh_access_token, register_device, AccountProfile, ProfileStore,
};
use crate::config::{AppSettings, Marketplace};
use crate::crypto::vault::PortableVault;
use crate::db::store::LibraryStore;
use crate::paths::PortablePaths;
use crate::pipeline::run_download_pipeline;
use crate::ui::ipc::{PathsSummary, ProfileSummary, UiCommand, UiEvent};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder, WindowId};
use tokio::runtime::Runtime;
use wry::http::{header::CONTENT_TYPE, Response};
use wry::{WebContext, WebView, WebViewBuilder};

const MAIN_HTML: &str = include_str!("../../assets/index.html");
const PORTAL_BAR_JS: &str = include_str!("../../assets/portal_bar.js");
const OAUTH_BAR_JS: &str = include_str!("../../assets/oauth_bar.js");

/// Custom event loop messages routed back to the GUI thread.
#[derive(Debug)]
enum AppEvent {
    UiCommand(UiCommand),
    PushToMainUi(UiEvent),
    OpenOAuthWindow {
        url: String,
        title: String,
    },
    OAuthUrlChanged(String),
    OAuthCodeCaptured(String),
    OpenPortalWindow {
        url: String,
        title: String,
    },
}

struct BackendState {
    paths: PortablePaths,
    vault: PortableVault,
    profiles: Mutex<ProfileStore>,
    settings: Mutex<AppSettings>,
    db: Arc<Mutex<LibraryStore>>,
    client: Arc<AudibleClient>,
    pending_oauth: Mutex<Option<OAuthSession>>,
    cancel_flag: Arc<AtomicBool>,
}

impl BackendState {
    fn profile_summaries(&self) -> Vec<ProfileSummary> {
        let store = self.profiles.lock().unwrap();
        store
            .profiles
            .iter()
            .map(|p| ProfileSummary {
                profile_key: p.profile_key.clone(),
                alias: p.alias.clone(),
                marketplace: p.marketplace,
                marketplace_label: p.marketplace.meta().label.to_string(),
                customer_name: p.customer_name.clone(),
                device_name: p.device_name.clone(),
                pre_amazon: p.pre_amazon,
                web_library_url: p.marketplace.web_library_url(),
                web_home_url: p.marketplace.web_home_url(),
            })
            .collect()
    }

    fn active_profile(&self) -> Option<AccountProfile> {
        let key = self.settings.lock().unwrap().active_profile_key.clone()?;
        self.profiles.lock().unwrap().find(&key).cloned()
    }

    fn paths_summary(&self) -> PathsSummary {
        PathsSummary {
            root_dir: self.paths.root_dir.to_string_lossy().to_string(),
            data_dir: self.paths.data_dir.to_string_lossy().to_string(),
            downloads_dir: self.paths.downloads_dir.to_string_lossy().to_string(),
            webview2_dir: self.paths.webview2_dir.to_string_lossy().to_string(),
            logs_dir: self.paths.logs_dir.to_string_lossy().to_string(),
        }
    }
}

pub fn run_app(paths: PortablePaths) -> Result<(), Box<dyn std::error::Error>> {
    // Enforce portable WebView2 folder before creating any WebContext / WebView2 controller.
    paths.enforce_portable_webview2_env();

    let runtime = Arc::new(Runtime::new()?);
    let vault = PortableVault::open_or_create(&paths.vault_key_file)?;
    let profiles = ProfileStore::load(&vault, &paths.profiles_file)?;
    let mut settings = AppSettings::load(&paths.settings_file);
    if settings.active_profile_key.is_none() {
        settings.active_profile_key = profiles.profiles.first().map(|p| p.profile_key.clone());
    }
    let db = Arc::new(Mutex::new(LibraryStore::open(&paths.db_file)?));
    if let Some(ref key) = settings.active_profile_key {
        let _ = db.lock().unwrap().reconcile_local_files(key);
    }

    let state = Arc::new(BackendState {
        paths: paths.clone(),
        vault,
        profiles: Mutex::new(profiles),
        settings: Mutex::new(settings),
        db,
        client: Arc::new(AudibleClient::new()?),
        pending_oauth: Mutex::new(None),
        cancel_flag: Arc::new(AtomicBool::new(false)),
    });

    let event_loop: EventLoop<AppEvent> = EventLoopBuilder::with_user_event().build();
    let proxy: EventLoopProxy<AppEvent> = event_loop.create_proxy();

    // Shared portable WebContext rooted strictly inside `<exe_dir>/data/webview2`
    let mut web_context = WebContext::new(Some(paths.webview2_dir.clone()));

    let main_window = WindowBuilder::new()
        .with_title("BookLib-RS — Gestor Portable de Biblioteca")
        .with_inner_size(LogicalSize::new(1240.0, 820.0))
        .with_min_inner_size(LogicalSize::new(920.0, 620.0))
        .build(&event_loop)?;
    let main_window_id = main_window.id();

    let covers_dir = paths.covers_dir.clone();
    let ipc_proxy = proxy.clone();

    let main_webview_builder = WebViewBuilder::with_web_context(&mut web_context)
        .with_custom_protocol("app".into(), move |_id, request| {
            let path = request.uri().path();
            if path == "/" || path == "/index.html" {
                return Response::builder()
                    .header(CONTENT_TYPE, "text/html; charset=utf-8")
                    .body(Cow::Borrowed(MAIN_HTML.as_bytes()))
                    .unwrap();
            }
            if let Some(filename) = path.strip_prefix("/covers/") {
                let safe_name = filename.replace(['/', '\\', '.'], "");
                let img_path = covers_dir.join(format!("{}.jpg", safe_name));
                if let Ok(bytes) = fs::read(&img_path) {
                    return Response::builder()
                        .header(CONTENT_TYPE, "image/jpeg")
                        .body(Cow::Owned(bytes))
                        .unwrap();
                }
            }
            Response::builder()
                .status(404)
                .header(CONTENT_TYPE, "text/plain")
                .body(Cow::Borrowed(b"Not Found".as_slice()))
                .unwrap()
        })
        .with_ipc_handler(move |req| {
            if let Ok(cmd) = serde_json::from_str::<UiCommand>(req.body()) {
                let _ = ipc_proxy.send_event(AppEvent::UiCommand(cmd));
            }
        })
        .with_url("app://localhost/index.html");
    let main_webview = build_webview_for_window(main_webview_builder, &main_window)?;

    let mut secondary_windows: HashMap<WindowId, (Window, WebView)> = HashMap::new();
    let mut oauth_window_id: Option<WindowId> = None;
    let mut portal_window_id: Option<WindowId> = None;

    event_loop.run(move |event, event_loop_window_target, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if window_id == main_window_id {
                    secondary_windows.clear();
                    *control_flow = ControlFlow::Exit;
                } else {
                    secondary_windows.remove(&window_id);
                    if oauth_window_id == Some(window_id) {
                        oauth_window_id = None;
                    }
                    if portal_window_id == Some(window_id) {
                        portal_window_id = None;
                    }
                }
            }
            Event::UserEvent(app_event) => match app_event {
                AppEvent::PushToMainUi(ui_ev) => {
                    if let Ok(json) = serde_json::to_string(&ui_ev) {
                        let script = format!("window.__onBackendEvent && window.__onBackendEvent({});", json);
                        let _ = main_webview.evaluate_script(&script);
                    }
                }
                AppEvent::OpenOAuthWindow { url, title } => {
                    if let Some(old_id) = oauth_window_id.take() {
                        secondary_windows.remove(&old_id);
                    }
                    if let Ok(win) = WindowBuilder::new()
                        .with_title(title)
                        .with_inner_size(LogicalSize::new(560.0, 780.0))
                        .build(event_loop_window_target)
                    {
                        let wid = win.id();
                        let nav_proxy = proxy.clone();
                        let ipc_oauth_proxy = proxy.clone();
                        let oauth_builder = WebViewBuilder::with_web_context(&mut web_context)
                            .with_initialization_script(OAUTH_BAR_JS)
                            .with_ipc_handler(move |req| {
                                if let Ok(cmd) = serde_json::from_str::<UiCommand>(req.body()) {
                                    let _ = ipc_oauth_proxy.send_event(AppEvent::UiCommand(cmd));
                                }
                            })
                            .with_navigation_handler(move |nav_url: String| {
                                let _ = nav_proxy.send_event(AppEvent::OAuthUrlChanged(nav_url.clone()));
                                if nav_url.contains("openid.oa2.authorization_code=") {
                                    let _ = nav_proxy.send_event(AppEvent::OAuthCodeCaptured(nav_url));
                                }
                                // Always return true so WebView2 never kills the renderer with RESULT_CODE_KILLED_BAD_MESSAGE
                                true
                            })
                            .with_url(&url);
                        if let Ok(wv) = build_webview_for_window(oauth_builder, &win)
                        {
                            secondary_windows.insert(wid, (win, wv));
                            oauth_window_id = Some(wid);
                        }
                    }
                }
                AppEvent::OAuthUrlChanged(nav_url) => {
                    let has_code = nav_url.contains("openid.oa2.authorization_code=");
                    if let Some(oid) = oauth_window_id {
                        if let Some((win, _)) = secondary_windows.get(&oid) {
                            win.set_title(&format!("Login OAuth — {}", nav_url));
                        }
                    }
                    let _ = proxy.send_event(AppEvent::PushToMainUi(UiEvent::OAuthUrlUpdated {
                        url: nav_url,
                        has_code,
                    }));
                }
                AppEvent::OAuthCodeCaptured(callback_url) => {
                    if let Some(old_id) = oauth_window_id.take() {
                        secondary_windows.remove(&old_id);
                    }
                    handle_command(
                        UiCommand::SubmitManualOAuthUrl { callback_url },
                        state.clone(),
                        runtime.clone(),
                        proxy.clone(),
                    );
                }
                AppEvent::OpenPortalWindow { url, title } => {
                    // Reuse existing Account Web Portal window if already open
                    if let Some(pid) = portal_window_id {
                        if let Some((win, wv)) = secondary_windows.get(&pid) {
                            let _ = wv.load_url(&url);
                            win.set_focus();
                            return;
                        }
                    }
                    if let Ok(win) = WindowBuilder::new()
                        .with_title(title)
                        .with_inner_size(LogicalSize::new(1180.0, 820.0))
                        .build(event_loop_window_target)
                    {
                        let wid = win.id();
                        let portal_builder = WebViewBuilder::with_web_context(&mut web_context)
                            .with_initialization_script(PORTAL_BAR_JS)
                            .with_url(&url);
                        if let Ok(wv) = build_webview_for_window(portal_builder, &win)
                        {
                            secondary_windows.insert(wid, (win, wv));
                            portal_window_id = Some(wid);
                        }
                    }
                }
                AppEvent::UiCommand(cmd) => {
                    handle_command(cmd, state.clone(), runtime.clone(), proxy.clone());
                }
            },
            _ => {}
        }
    });
}

fn handle_command(
    cmd: UiCommand,
    state: Arc<BackendState>,
    runtime: Arc<Runtime>,
    proxy: EventLoopProxy<AppEvent>,
) {
    let emit = {
        let p = proxy.clone();
        move |ev: UiEvent| {
            let _ = p.send_event(AppEvent::PushToMainUi(ev));
        }
    };

    match cmd {
        UiCommand::Init => {
            let settings = state.settings.lock().unwrap().clone();
            let books = settings
                .active_profile_key
                .as_deref()
                .and_then(|k| state.db.lock().unwrap().list_books(k).ok())
                .unwrap_or_default();

            emit(UiEvent::Bootstrap {
                profiles: state.profile_summaries(),
                active_profile_key: settings.active_profile_key.clone(),
                books,
                settings,
                paths: state.paths_summary(),
            });
        }
        UiCommand::StartOAuthLogin {
            marketplace,
            pre_amazon,
        } => match OAuthSession::begin(marketplace, pre_amazon) {
            Ok(session) => {
                let url = session.auth_url.clone();
                *state.pending_oauth.lock().unwrap() = Some(session);
                emit(UiEvent::OAuthUrlUpdated {
                    url: url.clone(),
                    has_code: false,
                });
                let _ = proxy.send_event(AppEvent::OpenOAuthWindow {
                    url,
                    title: format!("Iniciar sesión — Audible {}", marketplace.meta().label),
                });
                emit(UiEvent::Log {
                    level: "info".into(),
                    message: "Ventana de inicio de sesión abierta. Al completar el acceso se capturará el código automáticamente.".into(),
                });
            }
            Err(err) => emit(UiEvent::Log {
                level: "error".into(),
                message: err.to_string(),
            }),
        },
        UiCommand::SubmitManualOAuthUrl { callback_url } => {
            let session = state.pending_oauth.lock().unwrap().clone();
            let Some(session) = session else {
                emit(UiEvent::Log {
                    level: "error".into(),
                    message: "No hay ninguna sesión OAuth activa. Inicia el login primero.".into(),
                });
                return;
            };
            let code = match OAuthSession::extract_authorization_code(&callback_url) {
                Ok(c) => c,
                Err(err) => {
                    emit(UiEvent::Log {
                        level: "error".into(),
                        message: format!("URL de redirección inválida: {}", err),
                    });
                    return;
                }
            };

            let state_bg = state.clone();
            let emit_bg = emit.clone();
            runtime.spawn(async move {
                emit_bg(UiEvent::SyncStatus {
                    busy: true,
                    message: "Registrando dispositivo virtual...".into(),
                });
                match register_device(state_bg.client.http(), &session, &code).await {
                    Ok(profile) => {
                        let key = profile.profile_key.clone();
                        let alias = profile.alias.clone();
                        {
                            let mut store = state_bg.profiles.lock().unwrap();
                            store.upsert(profile);
                            let _ = store.save(&state_bg.vault, &state_bg.paths.profiles_file);
                        }
                        {
                            let mut cfg = state_bg.settings.lock().unwrap();
                            cfg.active_profile_key = Some(key.clone());
                            let _ = cfg.save(&state_bg.paths.settings_file);
                        }
                        *state_bg.pending_oauth.lock().unwrap() = None;

                        emit_bg(UiEvent::ProfilesUpdated {
                            profiles: state_bg.profile_summaries(),
                            active_profile_key: Some(key.clone()),
                        });
                        emit_bg(UiEvent::Log {
                            level: "info".into(),
                            message: format!("Cuenta registrada correctamente: {}", alias),
                        });
                    }
                    Err(err) => {
                        emit_bg(UiEvent::Log {
                            level: "error".into(),
                            message: format!("Error al registrar dispositivo: {}", err),
                        });
                    }
                }
                emit_bg(UiEvent::SyncStatus {
                    busy: false,
                    message: String::new(),
                });
            });
        }
        UiCommand::SwitchProfile { profile_key } => {
            {
                let mut cfg = state.settings.lock().unwrap();
                cfg.active_profile_key = Some(profile_key.clone());
                let _ = cfg.save(&state.paths.settings_file);
            }
            let _ = state.db.lock().unwrap().reconcile_local_files(&profile_key);
            let books = state
                .db
                .lock()
                .unwrap()
                .list_books(&profile_key)
                .unwrap_or_default();
            emit(UiEvent::ProfilesUpdated {
                profiles: state.profile_summaries(),
                active_profile_key: Some(profile_key),
            });
            emit(UiEvent::BooksUpdated { books });
        }
        UiCommand::RenameProfile { profile_key, alias } => {
            {
                let mut store = state.profiles.lock().unwrap();
                if let Some(p) = store.find_mut(&profile_key) {
                    p.alias = alias.trim().to_string();
                    let _ = store.save(&state.vault, &state.paths.profiles_file);
                }
            }
            let active = state.settings.lock().unwrap().active_profile_key.clone();
            emit(UiEvent::ProfilesUpdated {
                profiles: state.profile_summaries(),
                active_profile_key: active,
            });
        }
        UiCommand::RemoveProfile {
            profile_key,
            deregister_remote,
        } => {
            let removed = {
                let mut store = state.profiles.lock().unwrap();
                let r = store.remove(&profile_key);
                let _ = store.save(&state.vault, &state.paths.profiles_file);
                r
            };
            let next_active = {
                let store = state.profiles.lock().unwrap();
                let mut cfg = state.settings.lock().unwrap();
                if cfg.active_profile_key.as_deref() == Some(&profile_key) {
                    cfg.active_profile_key = store.profiles.first().map(|p| p.profile_key.clone());
                    let _ = cfg.save(&state.paths.settings_file);
                }
                cfg.active_profile_key.clone()
            };
            emit(UiEvent::ProfilesUpdated {
                profiles: state.profile_summaries(),
                active_profile_key: next_active.clone(),
            });
            let books = next_active
                .as_deref()
                .and_then(|k| state.db.lock().unwrap().list_books(k).ok())
                .unwrap_or_default();
            emit(UiEvent::BooksUpdated { books });

            if deregister_remote {
                if let Some(mut prof) = removed {
                    let client = state.client.clone();
                    let emit_bg = emit.clone();
                    runtime.spawn(async move {
                        match deregister_device(client.http(), &mut prof).await {
                            Ok(()) => emit_bg(UiEvent::Log {
                                level: "info".into(),
                                message: format!("Dispositivo dado de baja en servidores: {}", prof.alias),
                            }),
                            Err(err) => emit_bg(UiEvent::Log {
                                level: "warn".into(),
                                message: format!("Perfil eliminado localmente; aviso al dar de baja remoto: {}", err),
                            }),
                        }
                    });
                }
            }
        }
        UiCommand::SyncLibrary { full_resync } => {
            let Some(mut profile) = state.active_profile() else {
                emit(UiEvent::Log {
                    level: "warn".into(),
                    message: "Agrega o selecciona una cuenta antes de sincronizar.".into(),
                });
                return;
            };
            let state_bg = state.clone();
            let emit_bg = emit.clone();
            runtime.spawn(async move {
                emit_bg(UiEvent::SyncStatus {
                    busy: true,
                    message: "Sincronizando biblioteca...".into(),
                });

                let auto_refresh = state_bg.settings.lock().unwrap().auto_refresh_token;
                if auto_refresh && profile.needs_token_refresh() {
                    if refresh_access_token(state_bg.client.http(), &mut profile)
                        .await
                        .is_ok()
                    {
                        let mut store = state_bg.profiles.lock().unwrap();
                        store.upsert(profile.clone());
                        let _ = store.save(&state_bg.vault, &state_bg.paths.profiles_file);
                    }
                }

                let since = if full_resync {
                    None
                } else {
                    state_bg
                        .db
                        .lock()
                        .unwrap()
                        .latest_purchase_date(&profile.profile_key)
                        .ok()
                        .flatten()
                };

                match state_bg.client.fetch_library(&profile, since).await {
                    Ok(products) => {
                        let count = {
                            let mut guard = state_bg.db.lock().unwrap();
                            guard.upsert_products(&profile.profile_key, &products).unwrap_or(0)
                        };

                        // Download missing cover thumbnails into data/covers/
                        for prod in &products {
                            if let Some(url) = prod
                                .product_images
                                .as_ref()
                                .and_then(|i| i.img_500.as_deref())
                            {
                                let dest = state_bg
                                    .paths
                                    .covers_dir
                                    .join(format!("{}.jpg", prod.asin));
                                if state_bg.client.download_cover(url, &dest).await.is_ok() {
                                    let _ = state_bg.db.lock().unwrap().set_cover_file(
                                        &profile.profile_key,
                                        &prod.asin,
                                        &format!("{}.jpg", prod.asin),
                                    );
                                }
                            }
                        }

                        let books = {
                            let guard = state_bg.db.lock().unwrap();
                            let _ = guard.reconcile_local_files(&profile.profile_key);
                            guard.list_books(&profile.profile_key).unwrap_or_default()
                        };
                        emit_bg(UiEvent::BooksUpdated { books });
                        emit_bg(UiEvent::Log {
                            level: "info".into(),
                            message: format!("Sincronización completada: {} título(s) procesado(s).", count),
                        });
                    }
                    Err(err) => {
                        emit_bg(UiEvent::Log {
                            level: "error".into(),
                            message: format!("Error al sincronizar biblioteca: {}", err),
                        });
                    }
                }

                emit_bg(UiEvent::SyncStatus {
                    busy: false,
                    message: String::new(),
                });
            });
        }
        UiCommand::DownloadBooks { asins } => {
            let Some(profile) = state.active_profile() else {
                emit(UiEvent::Log {
                    level: "warn".into(),
                    message: "No hay una cuenta activa seleccionada.".into(),
                });
                return;
            };
            if asins.is_empty() {
                return;
            }
            state.cancel_flag.store(false, Ordering::Relaxed);
            let settings = state.settings.lock().unwrap().clone();
            let paths = state.paths.clone();
            let client = state.client.clone();
            let db = state.db.clone();
            let cancel = state.cancel_flag.clone();
            let emit_bg = emit.clone();
            runtime.spawn(async move {
                run_download_pipeline(asins, profile, settings, paths, client, db, cancel, emit_bg)
                    .await;
            });
        }
        UiCommand::CancelDownloads => {
            state.cancel_flag.store(true, Ordering::Relaxed);
            emit(UiEvent::Log {
                level: "warn".into(),
                message: "Cancelación solicitada...".into(),
            });
        }
        UiCommand::SaveSettings { settings } => {
            let mut guard = state.settings.lock().unwrap();
            let active = guard.active_profile_key.clone();
            *guard = settings;
            guard.active_profile_key = active;
            let _ = guard.save(&state.paths.settings_file);
            emit(UiEvent::Log {
                level: "info".into(),
                message: "Preferencias guardadas en data/settings.json.".into(),
            });
        }
        UiCommand::OpenAccountWebPortal { url } => {
            let target_url = url.unwrap_or_else(|| {
                state
                    .active_profile()
                    .map(|p| p.marketplace.web_library_url())
                    .unwrap_or_else(|| Marketplace::Us.web_library_url())
            });
            let title = match state.active_profile() {
                Some(p) => format!("Mi Cuenta Web — {} (Portable WebView2)", p.alias),
                None => "Mi Cuenta Web — Audible (Portable WebView2)".to_string(),
            };
            let _ = proxy.send_event(AppEvent::OpenPortalWindow {
                url: target_url,
                title,
            });
        }
        UiCommand::OpenExternalUrl { url } => {
            open_external_url(&url);
        }
        UiCommand::OpenDownloadsFolder => {
            open_in_file_manager(&state.paths.downloads_dir);
        }
        UiCommand::OpenDataFolder => {
            open_in_file_manager(&state.paths.data_dir);
        }
    }
}

fn open_in_file_manager(path: &std::path::Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer").arg(path).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(path).spawn();
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

fn build_webview_for_window(
    builder: WebViewBuilder<'_>,
    window: &Window,
) -> wry::Result<WebView> {
    #[cfg(not(target_os = "linux"))]
    {
        builder.build(window)
    }
    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window
            .default_vbox()
            .expect("GTK default_vbox must exist on Linux");
        builder.build_gtk(vbox)
    }
}

fn open_external_url(url: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}
