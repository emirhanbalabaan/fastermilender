use crate::audio_sfx::wav_duration_secs;
use crate::glb_tools::inspect_glb;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlbAssetInfo {
    pub path: String,
    pub dimensions_meters: [f32; 3],
    pub triangle_count: u64,
    pub humanoid_rig_detected: bool,
    pub animations: Vec<String>,
    pub estimated_vram_mb: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioAssetInfo {
    pub path: String,
    pub file_size_kb: f32,
    pub duration_secs: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectAssetCatalog {
    pub characters: Vec<GlbAssetInfo>,
    pub environments: Vec<GlbAssetInfo>,
    pub animations: Vec<GlbAssetInfo>,
    pub sfx: Vec<AudioAssetInfo>,
    pub audio: Vec<AudioAssetInfo>,
}

fn scan_glb_dir(project_dir: &Path, subdir: &str) -> Vec<GlbAssetInfo> {
    let dir = project_dir.join(subdir);
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase());
        if matches!(ext.as_deref(), Some("glb") | Some("gltf")) {
            let rel = format!("{subdir}/{}", entry.file_name().to_string_lossy());
            if let Ok(rep) = inspect_glb(&p) {
                out.push(GlbAssetInfo {
                    path: rel,
                    dimensions_meters: rep.dimensions_meters,
                    triangle_count: rep.triangle_count,
                    humanoid_rig_detected: rep.humanoid_rig_detected,
                    animations: rep.animations,
                    estimated_vram_mb: rep.estimated_vram_mb,
                });
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn scan_audio_dir(project_dir: &Path, subdir: &str) -> Vec<AudioAssetInfo> {
    let dir = project_dir.join(subdir);
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase());
        if matches!(ext.as_deref(), Some("wav") | Some("mp3") | Some("ogg")) {
            let rel = format!("{subdir}/{}", entry.file_name().to_string_lossy());
            let size_kb = fs::metadata(&p)
                .map(|m| ((m.len() as f64 / 1024.0) * 10.0).round() as f32 / 10.0)
                .unwrap_or(0.0);
            let dur = if ext.as_deref() == Some("wav") {
                wav_duration_secs(&p).map(|d| (d * 100.0).round() / 100.0)
            } else {
                None
            };
            out.push(AudioAssetInfo {
                path: rel,
                file_size_kb: size_kb,
                duration_secs: dur,
            });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

pub fn scan_project_assets(project_dir: &Path) -> ProjectAssetCatalog {
    ProjectAssetCatalog {
        characters: scan_glb_dir(project_dir, "characters"),
        environments: scan_glb_dir(project_dir, "envs"),
        animations: scan_glb_dir(project_dir, "animations"),
        sfx: scan_audio_dir(project_dir, "sfx"),
        audio: scan_audio_dir(project_dir, "audio"),
    }
}
