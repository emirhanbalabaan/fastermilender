use crate::doctor::{compute_camera_pose, project_to_screen_uv, sample_actor_pos};
use crate::schema::Story;
use glam::Vec3;
use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("FFmpeg not found or failed to launch: {0}")]
    FfmpegSpawn(String),
    #[error("FFmpeg pipe IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("FFmpeg exited with error ({0}): {1}")]
    FfmpegFailed(i32, String),
    #[error("Image encoding error: {0}")]
    Image(#[from] image::ImageError),
    #[error("Invalid export state: {0}")]
    InvalidState(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncoderProbe {
    pub encoder: String,
    pub hardware_accelerated: bool,
    pub available_candidates: Vec<String>,
}

fn can_actually_encode(encoder: &str) -> bool {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "color=c=black:s=128x128:r=30:d=0.05",
        "-frames:v",
        "1",
        "-c:v",
        encoder,
    ]);
    if encoder == "libx264" {
        cmd.args(["-preset", "ultrafast"]);
    }
    cmd.args(["-pix_fmt", "yuv420p", "-f", "null", "-"]);
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    match cmd.status() {
        Ok(st) => st.success(),
        Err(_) => false,
    }
}

/// Probes encoders by test-encoding a 1-frame dummy clip so systems listing `h264_nvenc`
/// without physical NVENC silicon (e.g. MX150/MX350/GT1030) fall back cleanly.
pub fn detect_best_h264_encoder() -> EncoderProbe {
    let order = ["h264_qsv", "h264_nvenc", "h264_amf", "libx264"];
    let mut available = Vec::new();
    let mut chosen = "libx264".to_string();
    let mut found_chosen = false;

    for enc in order {
        if can_actually_encode(enc) {
            available.push(enc.to_string());
            if !found_chosen {
                chosen = enc.to_string();
                found_chosen = true;
            }
        }
    }

    let hw = chosen != "libx264";
    EncoderProbe {
        encoder: chosen,
        hardware_accelerated: hw,
        available_candidates: available,
    }
}

#[derive(Debug, Clone, Copy)]
pub enum FramePixelFormat {
    /// Streams JPEG frames via `image2pipe -vcodec mjpeg` (tiny IPC payload for WebView2).
    Mjpeg,
    /// Streams raw RGBA8 frames via `rawvideo`.
    RgbaRaw,
}

pub struct ExportSession {
    child: Child,
    stdin: Option<ChildStdin>,
    pub output_path: PathBuf,
    pub encoder: String,
    pub frames_written: u64,
}

struct AudioInput {
    path: PathBuf,
    gain_l: f32,
    gain_r: f32,
    volume: f32,
    delay_ms: u64,
    is_bgm: bool,
    is_voice: bool,
    muffled: bool,
    reverb_filter: Option<&'static str>,
}

fn infer_reverb_filter(cue_reverb: Option<&str>, env_file: Option<&str>) -> Option<&'static str> {
    let mode = cue_reverb.unwrap_or_else(|| {
        let e = env_file.unwrap_or("").to_ascii_lowercase();
        if e.contains("hallway") {
            "hallway"
        } else if e.contains("alley") {
            "alley"
        } else if e.contains("elevator") {
            "elevator"
        } else {
            "none"
        }
    });
    match mode {
        "hallway" => Some("aecho=0.8:0.78:42:0.20"),
        "alley" => Some("aecho=0.8:0.75:90:0.16"),
        "elevator" => Some("aecho=0.8:0.82:22:0.24"),
        _ => None,
    }
}

fn compute_stereo_gains(
    src_pos: Vec3,
    cam_pos: Vec3,
    cam_look: Vec3,
    volume: f32,
) -> (f32, f32) {
    let cam_fwd = (cam_look - cam_pos).normalize_or_zero();
    let cam_right = cam_fwd.cross(Vec3::Y).normalize_or_zero();
    let to_src = (src_pos - cam_pos).normalize_or_zero();
    let pan = cam_right.dot(to_src).clamp(-0.75, 0.75);
    let angle = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
    let gain_l = angle.cos() * 1.414 * volume;
    let gain_r = angle.sin() * 1.414 * volume;
    (gain_l, gain_r)
}

fn collect_audio_inputs(story: &Story, project_dir: &Path) -> Vec<AudioInput> {
    let mut inputs = Vec::new();
    let mut cast_heights = BTreeMap::new();
    for (k, v) in &story.cast {
        cast_heights.insert(k.clone(), v.height_meters.max(0.5));
    }

    if let Some(bgm) = &story.bgm {
        let p = project_dir.join(&bgm.file);
        if p.exists() {
            inputs.push(AudioInput {
                path: p,
                gain_l: bgm.volume.clamp(0.0, 2.0),
                gain_r: bgm.volume.clamp(0.0, 2.0),
                volume: bgm.volume.clamp(0.0, 2.0),
                delay_ms: 0,
                is_bgm: true,
                is_voice: false,
                muffled: false,
                reverb_filter: None,
            });
        }
    }

    if let Some(voice) = &story.voice {
        let p = project_dir.join(&voice.file);
        if p.exists() {
            let vol = voice.volume.clamp(0.0, 2.5);
            inputs.push(AudioInput {
                path: p,
                gain_l: vol,
                gain_r: vol,
                volume: vol,
                delay_ms: (voice.at.max(0.0) * 1000.0).round() as u64,
                is_bgm: false,
                is_voice: true,
                muffled: false,
                reverb_filter: None,
            });
        }
    }

    let mut shot_cursor = 0.0f32;
    for shot in &story.shots {
        let mut all_cues = shot.sfx.clone();
        all_cues.extend(crate::audio_sfx::generate_auto_footstep_cues(shot));

        for cue in &all_cues {
            let p = project_dir.join(&cue.file);
            if p.exists() {
                let start_s = (shot_cursor + cue.at).max(0.0);
                let u = if shot.duration > 0.01 {
                    (cue.at / shot.duration).clamp(0.0, 1.0)
                } else {
                    0.5
                };
                let (cam_pos, cam_look) =
                    compute_camera_pose(&shot.camera, shot, &cast_heights, u);
                let src_pos = cue.spatial_pos.map(Vec3::from_array).unwrap_or_else(|| {
                    shot.actors
                        .get(&shot.camera.target)
                        .map(|a| sample_actor_pos(a, u))
                        .unwrap_or(cam_look)
                });
                let vol = cue.volume.clamp(0.0, 2.5);
                let (gain_l, gain_r) = compute_stereo_gains(src_pos, cam_pos, cam_look, vol);
                inputs.push(AudioInput {
                    path: p,
                    gain_l,
                    gain_r,
                    volume: vol,
                    delay_ms: (start_s * 1000.0).round() as u64,
                    is_bgm: false,
                    is_voice: false,
                    muffled: cue.muffled,
                    reverb_filter: infer_reverb_filter(
                        cue.reverb.as_deref(),
                        shot.environment.as_deref(),
                    ),
                });
            }
        }
        shot_cursor += shot.duration.max(0.0);
    }
    inputs
}

impl ExportSession {
    pub fn start(
        story: &Story,
        project_dir: &Path,
        output_path: &Path,
        format: FramePixelFormat,
        forced_encoder: Option<&str>,
    ) -> Result<Self, ExportError> {
        if let Some(parent) = output_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let encoder = match forced_encoder {
            Some(e) if !e.is_empty() => e.to_string(),
            _ => detect_best_h264_encoder().encoder,
        };

        let [w, h] = story.resolution;
        let fps = story.fps.max(1);
        let total_dur = story.total_duration_secs().max(0.2);

        let mut cmd = Command::new("ffmpeg");
        cmd.arg("-y").args(["-hide_banner", "-loglevel", "error"]);

        // Input 0: video frames from stdin pipe
        match format {
            FramePixelFormat::Mjpeg => {
                cmd.args([
                    "-f",
                    "image2pipe",
                    "-vcodec",
                    "mjpeg",
                    "-framerate",
                    &fps.to_string(),
                    "-i",
                    "pipe:0",
                ]);
            }
            FramePixelFormat::RgbaRaw => {
                cmd.args([
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgba",
                    "-s",
                    &format!("{w}x{h}"),
                    "-r",
                    &fps.to_string(),
                    "-i",
                    "pipe:0",
                ]);
            }
        }

        // Input 1: silent master clock track for frame-accurate SFX mixing
        cmd.args([
            "-f",
            "lavfi",
            "-t",
            &format!("{total_dur:.3}"),
            "-i",
            "anullsrc=r=44100:cl=stereo",
        ]);

        let audio_inputs = collect_audio_inputs(story, project_dir);
        for inp in &audio_inputs {
            cmd.arg("-i").arg(&inp.path);
        }

        // Build filter_complex mixing silence + auto-ducked BGM + 3D spatial SFX + optional -14 LUFS mastering
        let mut filters = vec![format!("[1:a]atrim=0:{total_dur:.3},asetpts=PTS-STARTPTS[base]")];
        let mut mix_labels = vec!["[base]".to_string()];
        let fade_start = (total_dur - 0.8).max(0.0);

        // Identify up to 8 dramatic non-footstep SFX impact windows to gently duck BGM underneath
        let mut duck_windows: Vec<(f32, f32)> = Vec::new();
        for inp in &audio_inputs {
            if duck_windows.len() >= 8 {
                break;
            }
            if inp.is_bgm || inp.is_voice || inp.volume < 0.72 {
                continue;
            }
            let fname = inp
                .path
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if fname.contains("step_") || fname.contains("footsteps") || fname.contains("rain_loop") {
                continue;
            }
            let t0 = inp.delay_ms as f32 / 1000.0;
            duck_windows.push((t0, (t0 + 0.65).min(total_dur)));
        }

        // The voice also drives a compressor on the BGM so music drops under speech and returns in pauses
        let duck_bgm_under_voice =
            audio_inputs.iter().any(|a| a.is_voice) && audio_inputs.iter().any(|a| a.is_bgm);

        for (i, inp) in audio_inputs.iter().enumerate() {
            let input_idx = i + 2;
            let label = format!("a{i}");
            if inp.is_bgm {
                let mut bgm_chain = format!(
                    "[{input_idx}:a]aresample=44100,aformat=channel_layouts=stereo,volume={:.3},aloop=loop=-1:size=2000000000,atrim=0:{total_dur:.3}",
                    inp.volume
                );
                for &(t0, t1) in &duck_windows {
                    bgm_chain.push_str(&format!(
                        ",volume='1.0-0.52*between(t,{t0:.2},{t1:.2})':eval=frame"
                    ));
                }
                if !story.loop_seamless {
                    bgm_chain.push_str(&format!(",afade=t=out:st={fade_start:.3}:d=0.8"));
                }
                if duck_bgm_under_voice {
                    bgm_chain.push_str("[bgmraw]");
                    filters.push(bgm_chain);
                    filters.push(format!(
                        "[bgmraw][voicekey]sidechaincompress=threshold=0.02:ratio=5:attack=25:release=400[{label}]"
                    ));
                } else {
                    bgm_chain.push_str(&format!("[{label}]"));
                    filters.push(bgm_chain);
                }
            } else {
                let mut chain = format!("[{input_idx}:a]aresample=44100,aformat=channel_layouts=mono");
                if inp.muffled {
                    chain.push_str(",lowpass=f=620");
                }
                chain.push_str(&format!(
                    ",pan=stereo|c0={:.3}*c0|c1={:.3}*c0",
                    inp.gain_l, inp.gain_r
                ));
                if let Some(reverb) = inp.reverb_filter {
                    chain.push(',');
                    chain.push_str(reverb);
                }
                chain.push_str(&format!(",adelay={}|{}", inp.delay_ms, inp.delay_ms));
                if inp.is_voice && duck_bgm_under_voice {
                    // Padded: the compressor would otherwise end the music together with the voice
                    chain.push_str(&format!(",asplit=2[{label}][vk]"));
                    filters.push(chain);
                    filters.push(format!("[vk]apad,atrim=0:{total_dur:.3}[voicekey]"));
                } else {
                    chain.push_str(&format!("[{label}]"));
                    filters.push(chain);
                }
            }
            mix_labels.push(format!("[{label}]"));
        }

        let k = mix_labels.len();
        if story.master_audio {
            filters.push(format!(
                "{}amix=inputs={k}:duration=first:dropout_transition=0:normalize=0,loudnorm=I=-14:TP=-1.0:LRA=11,aresample=44100,alimiter=limit=0.95[aout]",
                mix_labels.join("")
            ));
        } else {
            filters.push(format!(
                "{}amix=inputs={k}:duration=first:dropout_transition=0:normalize=0,alimiter=limit=0.95[aout]",
                mix_labels.join("")
            ));
        }
        let filter_complex = filters.join(";");

        cmd.args([
            "-filter_complex",
            &filter_complex,
            "-map",
            "0:v:0",
            "-map",
            "[aout]",
            "-c:v",
            &encoder,
        ]);

        match encoder.as_str() {
            "libx264" => {
                cmd.args(["-preset", "superfast", "-crf", "18"]);
            }
            "h264_nvenc" => {
                cmd.args(["-preset", "p4", "-cq", "20"]);
            }
            "h264_qsv" => {
                cmd.args(["-global_quality", "21"]);
            }
            _ => {}
        }

        cmd.args([
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-shortest",
            "-movflags",
            "+faststart",
        ])
        .arg(output_path);

        cmd.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| ExportError::FfmpegSpawn(e.to_string()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| ExportError::FfmpegSpawn("Could not capture FFmpeg stdin".into()))?;

        Ok(Self {
            child,
            stdin: Some(stdin),
            output_path: output_path.to_path_buf(),
            encoder,
            frames_written: 0,
        })
    }

    pub fn write_frame(&mut self, bytes: &[u8]) -> Result<(), ExportError> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| ExportError::InvalidState("Export pipe already closed".into()))?;
        stdin.write_all(bytes)?;
        self.frames_written += 1;
        Ok(())
    }

    pub fn finish(mut self) -> Result<PathBuf, ExportError> {
        if let Some(mut stdin) = self.stdin.take() {
            let _ = stdin.flush();
            drop(stdin);
        }
        let out = self.child.wait_with_output()?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(ExportError::FfmpegFailed(
                out.status.code().unwrap_or(-1),
                stderr,
            ));
        }
        Ok(self.output_path)
    }
}

// --- Pure-Rust Headless Blocking Storyboard Fallback (when Studio WebView2 isn't open) ---

fn blend_px(img: &mut RgbaImage, x: i32, y: i32, color: Rgba<u8>) {
    if x < 0 || y < 0 || x >= img.width() as i32 || y >= img.height() as i32 {
        return;
    }
    let p = img.get_pixel_mut(x as u32, y as u32);
    let a = color[3] as f32 / 255.0;
    let inv = 1.0 - a;
    p[0] = (p[0] as f32 * inv + color[0] as f32 * a).round() as u8;
    p[1] = (p[1] as f32 * inv + color[1] as f32 * a).round() as u8;
    p[2] = (p[2] as f32 * inv + color[2] as f32 * a).round() as u8;
    p[3] = 255;
}

fn fill_rect(img: &mut RgbaImage, x0: i32, y0: i32, w: i32, h: i32, color: Rgba<u8>) {
    for y in y0..(y0 + h) {
        for x in x0..(x0 + w) {
            blend_px(img, x, y, color);
        }
    }
}

fn draw_line(img: &mut RgbaImage, x0: f32, y0: f32, x1: f32, y1: f32, color: Rgba<u8>) {
    let steps = (x1 - x0).abs().max((y1 - y0).abs()).ceil() as i32;
    if steps <= 0 {
        blend_px(img, x0.round() as i32, y0.round() as i32, color);
        return;
    }
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        blend_px(
            img,
            (x0 + (x1 - x0) * t).round() as i32,
            (y0 + (y1 - y0) * t).round() as i32,
            color,
        );
    }
}

fn draw_circle(img: &mut RgbaImage, cx: i32, cy: i32, r: i32, color: Rgba<u8>) {
    let r2 = r * r;
    for dy in -r..=r {
        for dx in -r..=r {
            if dx * dx + dy * dy <= r2 {
                blend_px(img, cx + dx, cy + dy, color);
            }
        }
    }
}

fn palette_for_atmosphere(preset: &str, fog_density: f32) -> (Rgba<u8>, Rgba<u8>, Rgba<u8>) {
    // Extremely dense fog simulates crushed darkness so ExposureDoctor catches it accurately.
    let dark_scale = if fog_density > 0.35 { 0.25 } else { 1.0 };
    let scale = |r: u8, g: u8, b: u8| {
        Rgba([
            (r as f32 * dark_scale) as u8,
            (g as f32 * dark_scale) as u8,
            (b as f32 * dark_scale) as u8,
            255,
        ])
    };
    match preset {
        "warm_noir" => (
            scale(34, 27, 22),
            scale(94, 68, 44),
            Rgba([245, 200, 128, 72]),
        ),
        "fluorescent_liminal" => (
            scale(28, 42, 38),
            scale(68, 96, 86),
            Rgba([206, 246, 224, 68]),
        ),
        "emergency_red" => (
            scale(38, 16, 18),
            scale(96, 30, 36),
            Rgba([255, 86, 86, 82]),
        ),
        "moonlit_fog" => (
            scale(24, 34, 52),
            scale(64, 86, 122),
            Rgba([164, 204, 255, 72]),
        ),
        _ => (
            scale(22, 30, 48),
            scale(52, 68, 102),
            Rgba([146, 192, 255, 72]),
        ),
    }
}

/// Renders a `Rows = Shots × 3 Columns (START 8%, MID 50%, END 92%)` 9:16 contact sheet PNG
/// directly on CPU with perspective camera projection and YouTube Shorts Safe-Zone guides.
pub fn render_headless_blocking_storyboard(
    story: &Story,
    out_path: &Path,
    show_safe_zones: bool,
) -> Result<PathBuf, ExportError> {
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let rows = story.shots.len().max(1) as u32;
    let cols = 3u32;
    let moments: [f32; 3] = [0.08, 0.50, 0.92];
    let tile_w = 300u32;
    let tile_h = 533u32;
    let pad = 12u32;
    let sheet_w = cols * tile_w + (cols + 1) * pad;
    let sheet_h = rows * tile_h + (rows + 1) * pad;
    let mut img = RgbaImage::from_pixel(sheet_w, sheet_h, Rgba([10, 12, 18, 255]));

    let mut cast_heights = BTreeMap::new();
    for (k, v) in &story.cast {
        cast_heights.insert(k.clone(), v.height_meters.max(0.5));
    }

    let aspect = tile_w as f32 / tile_h as f32;

    for (row_idx, shot) in story.shots.iter().enumerate() {
        let oy = (pad + row_idx as u32 * (tile_h + pad)) as i32;
        let (bg, mid, beam) = palette_for_atmosphere(&shot.atmosphere.preset, shot.atmosphere.fog_density);

        for (col_idx, &u) in moments.iter().enumerate() {
            let ox = (pad + col_idx as u32 * (tile_w + pad)) as i32;

            // Background vertical gradient
            for y in 0..tile_h as i32 {
                let t = y as f32 / tile_h as f32;
                let r = (bg[0] as f32 * (1.0 - t) + mid[0] as f32 * t) as u8;
                let g = (bg[1] as f32 * (1.0 - t) + mid[1] as f32 * t) as u8;
                let b = (bg[2] as f32 * (1.0 - t) + mid[2] as f32 * t) as u8;
                fill_rect(&mut img, ox, oy + y, tile_w as i32, 1, Rgba([r, g, b, 255]));
            }

            // Fake volumetric beam cone
            if shot.atmosphere.light_beams && shot.atmosphere.fog_density <= 0.35 {
                for y in 0..(tile_h as i32 * 3 / 4) {
                    let half_w = (12.0 + y as f32 * 0.28) as i32;
                    let cx = ox + tile_w as i32 / 2;
                    let fade = (1.0 - y as f32 / (tile_h as f32 * 0.78)).max(0.0);
                    let c = Rgba([beam[0], beam[1], beam[2], (beam[3] as f32 * fade) as u8]);
                    fill_rect(&mut img, cx - half_w, oy + y, half_w * 2, 1, c);
                }
            }

            let (cam_pos, cam_look) = compute_camera_pose(&shot.camera, shot, &cast_heights, u);

            // Floor perspective grid
            let grid_c = Rgba([130, 152, 192, 82]);
            for gz in -4..=4 {
                let z = gz as f32;
                if let (Some((u0, v0)), Some((u1, v1))) = (
                    project_to_screen_uv(Vec3::new(-3.0, 0.0, z), cam_pos, cam_look, shot.camera.fov, aspect),
                    project_to_screen_uv(Vec3::new(3.0, 0.0, z), cam_pos, cam_look, shot.camera.fov, aspect),
                ) {
                    draw_line(
                        &mut img,
                        ox as f32 + u0 * tile_w as f32,
                        oy as f32 + v0 * tile_h as f32,
                        ox as f32 + u1 * tile_w as f32,
                        oy as f32 + v1 * tile_h as f32,
                        grid_c,
                    );
                }
            }
            for gx in -3..=3 {
                let x = gx as f32;
                if let (Some((u0, v0)), Some((u1, v1))) = (
                    project_to_screen_uv(Vec3::new(x, 0.0, -4.0), cam_pos, cam_look, shot.camera.fov, aspect),
                    project_to_screen_uv(Vec3::new(x, 0.0, 4.0), cam_pos, cam_look, shot.camera.fov, aspect),
                ) {
                    draw_line(
                        &mut img,
                        ox as f32 + u0 * tile_w as f32,
                        oy as f32 + v0 * tile_h as f32,
                        ox as f32 + u1 * tile_w as f32,
                        oy as f32 + v1 * tile_h as f32,
                        grid_c,
                    );
                }
            }

            // Draw actor silhouettes
            for (actor_name, act) in &shot.actors {
                let h = cast_heights.get(actor_name).copied().unwrap_or(1.75);
                let foot = sample_actor_pos(act, u);
                let hip = foot + Vec3::Y * (h * 0.52);
                let shoulder = foot + Vec3::Y * (h * 0.80);
                let head = foot + Vec3::Y * (h * 0.91);

                if let (Some((fu, fv)), Some((_hu, hv)), Some((su, sv)), Some((eu, ev))) = (
                    project_to_screen_uv(foot, cam_pos, cam_look, shot.camera.fov, aspect),
                    project_to_screen_uv(hip, cam_pos, cam_look, shot.camera.fov, aspect),
                    project_to_screen_uv(shoulder, cam_pos, cam_look, shot.camera.fov, aspect),
                    project_to_screen_uv(head, cam_pos, cam_look, shot.camera.fov, aspect),
                ) {
                    let px_foot_y = oy as f32 + fv * tile_h as f32;
                    let px_hip_y = oy as f32 + hv * tile_h as f32;
                    let px_sh_y = oy as f32 + sv * tile_h as f32;
                    let px_head_y = oy as f32 + ev * tile_h as f32;
                    let px_cx = ox as f32 + su * tile_w as f32;
                    let px_h = (px_foot_y - px_head_y).abs().clamp(16.0, tile_h as f32 * 0.95);
                    let body_w = (px_h * 0.24) as i32;
                    let head_r = (px_h * 0.085).max(5.0) as i32;

                    fill_rect(
                        &mut img,
                        (ox as f32 + fu * tile_w as f32) as i32 - body_w / 2,
                        px_hip_y as i32,
                        body_w / 2 - 2,
                        (px_foot_y - px_hip_y).max(2.0) as i32,
                        Rgba([210, 224, 245, 225]),
                    );
                    fill_rect(
                        &mut img,
                        (ox as f32 + fu * tile_w as f32) as i32 + 2,
                        px_hip_y as i32,
                        body_w / 2 - 2,
                        (px_foot_y - px_hip_y).max(2.0) as i32,
                        Rgba([210, 224, 245, 225]),
                    );
                    fill_rect(
                        &mut img,
                        px_cx as i32 - body_w / 2,
                        px_sh_y as i32,
                        body_w,
                        (px_hip_y - px_sh_y).max(4.0) as i32,
                        Rgba([96, 144, 226, 240]),
                    );
                    draw_circle(
                        &mut img,
                        (ox as f32 + eu * tile_w as f32) as i32,
                        px_head_y as i32,
                        head_r,
                        Rgba([242, 208, 182, 250]),
                    );
                    draw_circle(&mut img, px_cx as i32, px_hip_y as i32, 3, Rgba([255, 220, 90, 255]));
                }
            }

            // Caption preview bar inside Shorts safe zone
            if shot.caption.is_some() {
                fill_rect(
                    &mut img,
                    ox + 26,
                    oy + (tile_h as i32 * 64 / 100),
                    tile_w as i32 - 68,
                    38,
                    Rgba([10, 12, 18, 185]),
                );
                fill_rect(
                    &mut img,
                    ox + 34,
                    oy + (tile_h as i32 * 64 / 100) + 10,
                    tile_w as i32 - 96,
                    8,
                    Rgba([255, 214, 70, 235]),
                );
                fill_rect(
                    &mut img,
                    ox + 34,
                    oy + (tile_h as i32 * 64 / 100) + 23,
                    tile_w as i32 - 122,
                    5,
                    Rgba([235, 240, 248, 210]),
                );
            }

            // Red YouTube Shorts Safe-Zone overlays
            if show_safe_zones {
                let right_x = ox + (tile_w as f32 * 0.85) as i32;
                fill_rect(
                    &mut img,
                    right_x,
                    oy + (tile_h as i32 * 40 / 100),
                    tile_w as i32 - (right_x - ox),
                    tile_h as i32 * 60 / 100,
                    Rgba([235, 45, 55, 65]),
                );
                draw_line(
                    &mut img,
                    right_x as f32,
                    oy as f32,
                    right_x as f32,
                    (oy + tile_h as i32) as f32,
                    Rgba([255, 70, 70, 190]),
                );
                let bot_y = oy + (tile_h as f32 * 0.80) as i32;
                fill_rect(&mut img, ox, bot_y, tile_w as i32, oy + tile_h as i32 - bot_y, Rgba([235, 45, 55, 75]));
                draw_line(&mut img, ox as f32, bot_y as f32, (ox + tile_w as i32) as f32, bot_y as f32, Rgba([255, 70, 70, 190]));
            }

            draw_line(&mut img, ox as f32, oy as f32, (ox + tile_w as i32) as f32, oy as f32, Rgba([90, 108, 145, 190]));
            draw_line(&mut img, ox as f32, (oy + tile_h as i32) as f32, (ox + tile_w as i32) as f32, (oy + tile_h as i32) as f32, Rgba([90, 108, 145, 190]));
        }
    }

    img.save(out_path)?;
    Ok(out_path.to_path_buf())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThumbnailReport {
    pub ok: bool,
    pub renderer: String,
    pub output_path: String,
    pub shot_id: String,
    pub time_secs: f32,
    pub headline: String,
}

/// Scores every shot for dramatic tension (camera shake, emergency red, peak SFX, shocked expression, stage motion)
/// and returns `(shot_index, global_time_secs, normalized_u)`.
pub fn find_peak_tension_moment(story: &Story) -> (usize, f32, f32) {
    if story.shots.is_empty() {
        return (0, 0.0, 0.5);
    }
    let mut best_idx = 0usize;
    let mut best_score = f32::MIN;
    let mut cursor = 0.0f32;
    let mut best_time = 0.0f32;
    for (idx, shot) in story.shots.iter().enumerate() {
        let max_sfx = shot.sfx.iter().map(|c| c.volume).fold(0.0f32, f32::max);
        let red_bonus = if shot.atmosphere.preset == "emergency_red" { 2.0 } else { 0.0 };
        let expr_bonus = if shot.actors.values().any(|a| {
            matches!(a.expression.as_deref(), Some("shock_gasp") | Some("fear_wide"))
                || a.beats.iter().any(|b| {
                    matches!(b.expression.as_deref(), Some("shock_gasp") | Some("fear_wide"))
                })
        }) {
            1.5
        } else {
            0.0
        };
        let score = shot.camera.shake * 3.0 + red_bonus + max_sfx + expr_bonus + shot.stage_actions.len() as f32 * 0.5;
        if score > best_score {
            best_score = score;
            best_idx = idx;
            best_time = cursor + shot.duration * 0.58;
        }
        cursor += shot.duration.max(0.0);
    }
    (best_idx, best_time, 0.58)
}

/// Renders a high-contrast 1080x1920 YouTube Shorts poster thumbnail PNG directly on CPU.
pub fn render_headless_thumbnail(
    story: &Story,
    out_path: &Path,
    time_secs: Option<f32>,
    headline_override: Option<&str>,
) -> Result<ThumbnailReport, ExportError> {
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let (shot_idx, t_sec, u) = match time_secs {
        Some(t) => {
            let mut cursor = 0.0f32;
            let mut picked = (0usize, t.max(0.0), 0.5f32);
            for (idx, s) in story.shots.iter().enumerate() {
                if t <= cursor + s.duration || idx + 1 == story.shots.len() {
                    let local = (t - cursor).clamp(0.0, s.duration.max(0.001));
                    picked = (idx, t.max(0.0), (local / s.duration.max(0.001)).clamp(0.0, 1.0));
                    break;
                }
                cursor += s.duration.max(0.0);
            }
            picked
        }
        None => find_peak_tension_moment(story),
    };
    let shot = &story.shots[shot_idx];
    let headline = headline_override
        .map(str::to_string)
        .or_else(|| shot.caption.as_ref().map(|c| c.text.clone()))
        .unwrap_or_else(|| story.title.to_uppercase());

    let w = 1080u32;
    let h = 1920u32;
    let (bg, mid, beam) = palette_for_atmosphere(&shot.atmosphere.preset, shot.atmosphere.fog_density.min(0.25));
    let mut img = RgbaImage::from_pixel(w, h, bg);

    // High-contrast vertical cinema gradient
    for y in 0..h as i32 {
        let t = y as f32 / h as f32;
        let boost = 1.0 + (1.0 - (t - 0.52).abs() * 1.4).max(0.0) * 0.45;
        let r = ((bg[0] as f32 * (1.0 - t) + mid[0] as f32 * t) * boost).min(255.0) as u8;
        let g = ((bg[1] as f32 * (1.0 - t) + mid[1] as f32 * t) * boost).min(255.0) as u8;
        let b = ((bg[2] as f32 * (1.0 - t) + mid[2] as f32 * t) * boost).min(255.0) as u8;
        fill_rect(&mut img, 0, y, w as i32, 1, Rgba([r, g, b, 255]));
    }

    // Dramatic diagonal key beam
    for y in 0..(h as i32 * 4 / 5) {
        let half_w = (44.0 + y as f32 * 0.34) as i32;
        let cx = (w as i32 / 2) + ((y - 600) as f32 * 0.06) as i32;
        let fade = (1.0 - y as f32 / (h as f32 * 0.85)).max(0.0);
        let c = Rgba([beam[0], beam[1], beam[2], (115.0 * fade) as u8]);
        fill_rect(&mut img, cx - half_w, y, half_w * 2, 1, c);
    }

    let mut cast_heights = BTreeMap::new();
    for (k, v) in &story.cast {
        cast_heights.insert(k.clone(), v.height_meters.max(0.5));
    }
    let (cam_pos, cam_look, eff_fov) =
        crate::doctor::compute_camera_pose_and_fov(&shot.camera, shot, &cast_heights, u);
    let aspect = w as f32 / h as f32;

    // Perspective floor grid
    let grid_c = Rgba([165, 190, 232, 92]);
    for gz in -4..=4 {
        let z = gz as f32;
        if let (Some((u0, v0)), Some((u1, v1))) = (
            project_to_screen_uv(Vec3::new(-3.0, 0.0, z), cam_pos, cam_look, eff_fov, aspect),
            project_to_screen_uv(Vec3::new(3.0, 0.0, z), cam_pos, cam_look, eff_fov, aspect),
        ) {
            draw_line(&mut img, u0 * w as f32, v0 * h as f32, u1 * w as f32, v1 * h as f32, grid_c);
        }
    }

    // Bold backlit character silhouettes
    for (actor_name, act) in &shot.actors {
        let ah = cast_heights.get(actor_name).copied().unwrap_or(1.75);
        let foot = sample_actor_pos(act, u);
        let hip = foot + Vec3::Y * (ah * 0.52);
        let shoulder = foot + Vec3::Y * (ah * 0.80);
        let head = foot + Vec3::Y * (ah * 0.91);
        if let (Some((fu, fv)), Some((_hu, hv)), Some((su, sv)), Some((eu, ev))) = (
            project_to_screen_uv(foot, cam_pos, cam_look, eff_fov, aspect),
            project_to_screen_uv(hip, cam_pos, cam_look, eff_fov, aspect),
            project_to_screen_uv(shoulder, cam_pos, cam_look, eff_fov, aspect),
            project_to_screen_uv(head, cam_pos, cam_look, eff_fov, aspect),
        ) {
            let px_foot_y = fv * h as f32;
            let px_hip_y = hv * h as f32;
            let px_sh_y = sv * h as f32;
            let px_head_y = ev * h as f32;
            let px_cx = su * w as f32;
            let px_h = (px_foot_y - px_head_y).abs().clamp(120.0, h as f32 * 0.92);
            let body_w = (px_h * 0.25) as i32;
            let head_r = (px_h * 0.088).max(24.0) as i32;
            fill_rect(&mut img, (fu * w as f32) as i32 - body_w / 2, px_hip_y as i32, body_w / 2 - 6, (px_foot_y - px_hip_y).max(16.0) as i32, Rgba([225, 234, 248, 240]));
            fill_rect(&mut img, (fu * w as f32) as i32 + 6, px_hip_y as i32, body_w / 2 - 6, (px_foot_y - px_hip_y).max(16.0) as i32, Rgba([225, 234, 248, 240]));
            fill_rect(&mut img, px_cx as i32 - body_w / 2, px_sh_y as i32, body_w, (px_hip_y - px_sh_y).max(20.0) as i32, Rgba([108, 158, 242, 248]));
            draw_circle(&mut img, (eu * w as f32) as i32, px_head_y as i32, head_r, Rgba([248, 214, 186, 255]));
        }
    }

    // High-CTR crimson & gold poster border + headline badge
    fill_rect(&mut img, 0, 0, w as i32, 16, Rgba([239, 68, 68, 255]));
    fill_rect(&mut img, 0, h as i32 - 16, w as i32, 16, Rgba([239, 68, 68, 255]));
    fill_rect(&mut img, 72, 250, w as i32 - 144, 168, Rgba([10, 12, 18, 215]));
    fill_rect(&mut img, 72, 250, 18, 168, Rgba([250, 204, 21, 255]));
    fill_rect(&mut img, 122, 298, w as i32 - 244, 28, Rgba([250, 204, 21, 245]));
    fill_rect(&mut img, 122, 348, (w as i32 - 244) * 2 / 3, 20, Rgba([248, 250, 252, 230]));

    img.save(out_path)?;
    Ok(ThumbnailReport {
        ok: true,
        renderer: "headless_poster_fallback".to_string(),
        output_path: out_path.display().to_string(),
        shot_id: shot.id.clone(),
        time_secs: (t_sec * 100.0).round() / 100.0,
        headline,
    })
}
