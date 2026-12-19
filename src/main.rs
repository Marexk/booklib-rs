#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod auth;
mod config;
mod crypto;
mod db;
mod media;
mod paths;
mod pipeline;
mod ui;

use crate::paths::PortablePaths;
use tracing_subscriber::EnvFilter;

fn main() {
    let paths = PortablePaths::initialize().expect("No se pudieron crear data/ y dw/ junto al ejecutable");
    paths.enforce_portable_webview2_env();

    let _ = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("booklib_rs=info".parse().unwrap()))
        .with_ansi(false)
        .try_init();

    if let Err(err) = ui::app::run_app(paths) {
        eprintln!("Error fatal en BookLib-RS: {}", err);
    }
}
