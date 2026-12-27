#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use studio_core::bootstrap::init_project;
use studio_core::bridge::{run_bridge_server, DEFAULT_BRIDGE_PORT};
use studio_core::exporter::detect_best_h264_encoder;

fn resolve_default_project_dir() -> PathBuf {
    if let Some(arg) = std::env::args().nth(1) {
        let p = PathBuf::from(arg);
        if p.exists() {
            return p;
        }
    }
    let cwd_story = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("story.json");
    if cwd_story.exists() {
        return std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    }
    let example = PathBuf::from("examples/the-locked-basement");
    if example.exists() {
        return example;
    }
    let fallback = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("fastermilender-project");
    let _ = init_project(&fallback, Some("The Locked Basement"));
    fallback
}

#[tauri::command]
fn get_bridge_info() -> serde_json::Value {
    let probe = detect_best_h264_encoder();
    serde_json::json!({
        "bridge_url": format!("http://127.0.0.1:{DEFAULT_BRIDGE_PORT}"),
        "encoder": probe
    })
}

fn main() {
    let project_dir = resolve_default_project_dir();
    if !project_dir.join("story.json").exists() {
        let _ = init_project(&project_dir, Some("The Locked Basement"));
    }

    // Spawn the localhost HTTP/SSE bridge so the embedded WebView2 viewport
    // and external Claude Code `fastermilender mcp` process share live state.
    tauri::async_runtime::spawn(async move {
        if let Err(err) = run_bridge_server(&project_dir, DEFAULT_BRIDGE_PORT).await {
            eprintln!("[fastermilender] bridge server exited: {err}");
        }
    });

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![get_bridge_info])
        .run(tauri::generate_context!())
        .expect("error while running FasterMilender");
}
