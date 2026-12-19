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
use chrono::Local;
use std::fs::OpenOptions;
use tracing_subscriber::EnvFilter;

fn main() {
    let paths = PortablePaths::initialize()
        .expect("No se pudieron crear data/ y dw/ junto al ejecutable");
    paths.enforce_portable_webview2_env();

    let log_file_path = paths
        .logs_dir
        .join(format!("booklib-{}.log", Local::now().format("%Y-%m-%d")));

    let filter = EnvFilter::from_default_env()
        .add_directive("booklib_rs=info".parse().unwrap());

    if let Ok(file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_file_path)
    {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(file))
            .try_init();
    } else {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .try_init();
    }

    tracing::info!("BookLib-RS iniciado en modo portable: {:?}", paths.root_dir);

    if let Err(err) = ui::app::run_app(paths) {
        tracing::error!("Error fatal en BookLib-RS: {}", err);
        eprintln!("Error fatal en BookLib-RS: {}", err);
    }
}
