use crate::glb_tools::inspect_glb;
use crate::schema::{ActorAction, CameraSpec, LookTarget, Shot, Story};
use glam::{Mat4, Vec3, Vec4};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

const BASE_BUFFERS_VRAM_MB: f32 = 82.0; // 1080x1920 render targets + post-fx + shadow map

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueSeverity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorIssue {
    pub severity: IssueSeverity,
    pub code: String,
    pub shot_id: Option<String>,
    pub message: String,
    pub fix_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShotSummary {
    pub id: String,
    pub start_secs: f32,
    pub duration_secs: f32,
    pub estimated_vram_mb: f32,
    pub camera_preset: String,
    pub sfx_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorReport {
    pub ok: bool,
    pub title: String,
    pub resolution: [u32; 2],
    pub fps: u32,
    pub total_duration_secs: f32,
    pub total_frames: u32,
    pub vram_budget_mb: u32,
    pub peak_vram_mb: f32,
    pub shots: Vec<ShotSummary>,
    pub issues: Vec<DoctorIssue>,
}

fn catmull_rom(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

fn build_spline_samples(mv: &crate::schema::MoveSpec) -> (Vec<Vec3>, Vec<f32>, f32) {
    let mut ctrl = Vec::with_capacity(mv.waypoints.len() + 2);
    ctrl.push(Vec3::from_array(mv.from));
    for wp in &mv.waypoints {
        ctrl.push(Vec3::from_array(*wp));
    }
    ctrl.push(Vec3::from_array(mv.to));

    let segs = ctrl.len() - 1;
    let samples_per_seg = 16usize;
    let total_steps = (segs * samples_per_seg).max(1);
    let mut pts: Vec<Vec3> = Vec::with_capacity(total_steps + 1);
    let mut cum_len: Vec<f32> = Vec::with_capacity(total_steps + 1);
    let mut acc = 0.0f32;

    for i in 0..=total_steps {
        let g = (i as f32 / total_steps as f32) * segs as f32;
        let seg = (g.floor() as usize).min(segs - 1);
        let t = (g - seg as f32).clamp(0.0, 1.0);
        let p1 = ctrl[seg];
        let p2 = ctrl[seg + 1];
        let p0 = if seg == 0 { p1 + (p1 - p2) } else { ctrl[seg - 1] };
        let p3 = if seg + 2 >= ctrl.len() { p2 + (p2 - p1) } else { ctrl[seg + 2] };
        let p = catmull_rom(p0, p1, p2, p3, t);
        if let Some(prev) = pts.last() {
            let d = Vec3::new(p.x - prev.x, 0.0, p.z - prev.z).length();
            acc += d;
        }
        pts.push(p);
        cum_len.push(acc);
    }
    (pts, cum_len, acc)
}

/// Horizontal XZ arc length of an actor's movement path (supports curved Catmull-Rom waypoints).
pub fn actor_path_length(action: &ActorAction) -> f32 {
    let Some(mv) = &action.move_path else {
        return 0.0;
    };
    if mv.waypoints.is_empty() {
        let d = Vec3::from_array(mv.to) - Vec3::from_array(mv.from);
        return Vec3::new(d.x, 0.0, d.z).length();
    }
    build_spline_samples(mv).2
}

/// Deterministic actor world position at normalized arc-length `u` in `[0.0, 1.0]`.
pub fn sample_actor_pos(action: &ActorAction, u: f32) -> Vec3 {
    let u = u.clamp(0.0, 1.0);
    if let Some(mv) = &action.move_path {
        if mv.waypoints.is_empty() {
            let a = Vec3::from_array(mv.from);
            let b = Vec3::from_array(mv.to);
            return a.lerp(b, u);
        }
        let (pts, cum_len, total_len) = build_spline_samples(mv);
        if total_len < 1e-4 {
            return pts[0];
        }
        let target_d = u * total_len;
        for i in 1..cum_len.len() {
            if cum_len[i] >= target_d {
                let seg_len = (cum_len[i] - cum_len[i - 1]).max(1e-5);
                let frac = (target_d - cum_len[i - 1]) / seg_len;
                return pts[i - 1].lerp(pts[i], frac.clamp(0.0, 1.0));
            }
        }
        return *pts.last().unwrap_or(&Vec3::ZERO);
    } else if let Some(p) = action.pos {
        Vec3::from_array(p)
    } else {
        Vec3::ZERO
    }
}

/// Horizontal unit tangent direction along an actor's movement path at normalized time `u`.
pub fn sample_actor_tangent(action: &ActorAction, u: f32) -> Option<Vec3> {
    let mv = action.move_path.as_ref()?;
    if mv.waypoints.is_empty() {
        let delta = Vec3::from_array(mv.to) - Vec3::from_array(mv.from);
        let horiz = Vec3::new(delta.x, 0.0, delta.z);
        return if horiz.length_squared() > 1e-4 {
            Some(horiz.normalize())
        } else {
            None
        };
    }
    let u0 = (u - 0.015).clamp(0.0, 1.0);
    let u1 = (u + 0.015).clamp(0.0, 1.0);
    let p0 = sample_actor_pos(action, u0);
    let p1 = sample_actor_pos(action, u1);
    let horiz = Vec3::new(p1.x - p0.x, 0.0, p1.z - p0.z);
    if horiz.length_squared() > 1e-5 {
        Some(horiz.normalize())
    } else {
        None
    }
}

fn actor_forward_dir(action: &ActorAction, shot: &Shot, u: f32) -> Vec3 {
    if let Some(dir) = sample_actor_tangent(action, u) {
        return dir;
    }
    if let Some(target) = &action.face_towards {
        let self_pos = sample_actor_pos(action, u);
        let tgt_pos = match target {
            LookTarget::Point(p) => Vec3::from_array(*p),
            LookTarget::Actor(name) => shot
                .actors
                .get(name)
                .map(|other| sample_actor_pos(other, u))
                .unwrap_or(self_pos + Vec3::Z),
        };
        let horiz = Vec3::new(tgt_pos.x - self_pos.x, 0.0, tgt_pos.z - self_pos.z);
        if horiz.length_squared() > 1e-4 {
            return horiz.normalize();
        }
    }
    Vec3::Z
}

/// Mirrors `src/engine/CameraRig.ts` camera placement and FOV (incl. `keyframes` spline).
pub fn compute_camera_pose_and_fov(
    cam: &CameraSpec,
    shot: &Shot,
    cast_heights: &BTreeMap<String, f32>,
    u: f32,
) -> (Vec3, Vec3, f32) {
    let offset = cam.offset.map(Vec3::from_array).unwrap_or(Vec3::ZERO);

    if !cam.keyframes.is_empty() {
        let mut sorted = cam.keyframes.clone();
        sorted.sort_by(|a, b| a.at_u.partial_cmp(&b.at_u).unwrap_or(std::cmp::Ordering::Equal));
        let u_clamped = u.clamp(0.0, 1.0);
        if u_clamped <= sorted[0].at_u || sorted.len() == 1 {
            let kf = &sorted[0];
            return (
                Vec3::from_array(kf.pos) + offset,
                Vec3::from_array(kf.look),
                kf.fov.unwrap_or(cam.fov),
            );
        }
        let last = sorted.last().unwrap();
        if u_clamped >= last.at_u {
            return (
                Vec3::from_array(last.pos) + offset,
                Vec3::from_array(last.look),
                last.fov.unwrap_or(cam.fov),
            );
        }
        for w in sorted.windows(2) {
            let a = &w[0];
            let b = &w[1];
            if u_clamped >= a.at_u && u_clamped <= b.at_u {
                let span = (b.at_u - a.at_u).max(1e-4);
                let raw_t = ((u_clamped - a.at_u) / span).clamp(0.0, 1.0);
                let k = raw_t * raw_t * (3.0 - 2.0 * raw_t);
                let pos = Vec3::from_array(a.pos).lerp(Vec3::from_array(b.pos), k) + offset;
                let look = Vec3::from_array(a.look).lerp(Vec3::from_array(b.look), k);
                let fa = a.fov.unwrap_or(cam.fov);
                let fb = b.fov.unwrap_or(cam.fov);
                return (pos, look, fa + (fb - fa) * k);
            }
        }
    }

    let target_action = match shot.actors.get(&cam.target) {
        Some(a) => a,
        None => return (Vec3::new(0.0, 1.5, -3.0) + offset, Vec3::new(0.0, 1.2, 0.0), cam.fov),
    };
    let h = cast_heights.get(&cam.target).copied().unwrap_or(1.75);
    let base = sample_actor_pos(target_action, u);
    let fwd = actor_forward_dir(target_action, shot, u);
    let right = fwd.cross(Vec3::Y).normalize_or_zero();

    let (pos, look) = match cam.preset.as_str() {
        "follow_behind_low" => {
            let p = base - fwd * 2.55 + Vec3::Y * (h * 0.62) + right * 0.35;
            let l = base + fwd * 0.4 + Vec3::Y * (h * 0.72);
            (p, l)
        }
        "close_up_tension" => {
            let p = base + fwd * 1.45 + right * 0.38 + Vec3::Y * (h * 0.88);
            let l = base + Vec3::Y * (h * 0.84);
            (p, l)
        }
        "over_the_shoulder" => {
            let shoulder_origin = cam
                .secondary_target
                .as_ref()
                .and_then(|name| shot.actors.get(name))
                .map(|a| sample_actor_pos(a, u))
                .unwrap_or_else(|| base + fwd * 1.8 - right * 0.55);
            let dir = (base - shoulder_origin).normalize_or_zero();
            let s_right = dir.cross(Vec3::Y).normalize_or_zero();
            let p = shoulder_origin - dir * 0.55 + s_right * 0.36 + Vec3::Y * (h * 0.86);
            let l = base + Vec3::Y * (h * 0.82);
            (p, l)
        }
        "low_angle_reveal" => {
            let p = base + fwd * 2.95 - right * 0.5 + Vec3::Y * 0.45;
            let l = base + Vec3::Y * (h * 0.68);
            (p, l)
        }
        "first_person_pov" => {
            let p = base + Vec3::Y * (h * 0.90) + fwd * 0.14;
            let l = p + fwd * 2.5 - Vec3::Y * 0.08;
            (p, l)
        }
        "dolly_zoom_shock" => {
            let dist = 2.6 - 0.9 * u;
            let p = base + fwd * dist + Vec3::Y * (h * 0.80);
            let l = base + Vec3::Y * (h * 0.82);
            (p, l)
        }
        "orbit_dramatic" => {
            let angle = -0.75 + 1.5 * u;
            let radius = 3.0;
            let p = base
                + Vec3::new(angle.sin() * radius, h * 0.72, angle.cos() * radius);
            let l = base + Vec3::Y * (h * 0.66);
            (p, l)
        }
        _ => {
            let p = base + fwd * 2.8 + Vec3::Y * (h * 0.75);
            let l = base + Vec3::Y * (h * 0.72);
            (p, l)
        }
    };

    let effective_fov = if cam.preset == "dolly_zoom_shock" {
        (cam.fov + u * 24.0).min(82.0)
    } else {
        cam.fov
    };
    (pos + offset, look, effective_fov)
}

/// Mirrors `src/engine/CameraRig.ts` camera placement so frustum checks match Three.js output.
pub fn compute_camera_pose(
    cam: &CameraSpec,
    shot: &Shot,
    cast_heights: &BTreeMap<String, f32>,
    u: f32,
) -> (Vec3, Vec3) {
    let (p, l, _) = compute_camera_pose_and_fov(cam, shot, cast_heights, u);
    (p, l)
}

/// Projects a world point to screen UV coordinates `[0..1, 0..1]` where `(0,0)` is top-left.
/// Returns `None` if point is behind the camera plane.
pub fn project_to_screen_uv(
    point: Vec3,
    cam_pos: Vec3,
    cam_look: Vec3,
    fov_deg: f32,
    aspect: f32,
) -> Option<(f32, f32)> {
    let view = Mat4::look_at_rh(cam_pos, cam_look, Vec3::Y);
    let proj = Mat4::perspective_rh(fov_deg.clamp(12.0, 110.0).to_radians(), aspect, 0.05, 100.0);
    let clip: Vec4 = proj * view * point.extend(1.0);
    if clip.w <= 0.001 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    let u = (ndc.x + 1.0) * 0.5;
    let v = (1.0 - ndc.y) * 0.5;
    Some((u, v))
}

pub fn validate_story(story: &Story, project_dir: &Path) -> DoctorReport {
    let mut issues = Vec::new();
    let mut cast_vram = BTreeMap::<String, f32>::new();
    let mut cast_heights = BTreeMap::<String, f32>::new();
    let mut env_vram_cache = BTreeMap::<String, f32>::new();
    let mut env_nodes_cache = BTreeMap::<String, Vec<String>>::new();
    let mut env_bounds_cache = BTreeMap::<String, ([f32; 3], [f32; 3])>::new();

    if story.resolution[0] == 0 || story.resolution[1] == 0 {
        issues.push(DoctorIssue {
            severity: IssueSeverity::Error,
            code: "INVALID_RESOLUTION".into(),
            shot_id: None,
            message: "Resolution width and height must be positive.".into(),
            fix_hint: Some("Use [1080, 1920] for YouTube Shorts 9:16.".into()),
        });
    } else {
        let aspect = story.resolution[0] as f32 / story.resolution[1] as f32;
        if (aspect - 9.0 / 16.0).abs() > 0.05 {
            issues.push(DoctorIssue {
                severity: IssueSeverity::Warning,
                code: "NON_SHORTS_ASPECT".into(),
                shot_id: None,
                message: format!(
                    "Resolution {}x{} is not 9:16 YouTube Shorts vertical aspect.",
                    story.resolution[0], story.resolution[1]
                ),
                fix_hint: Some("Set resolution to [1080, 1920].".into()),
            });
        }
    }

    if story.fps == 0 || story.fps > 60 {
        issues.push(DoctorIssue {
            severity: IssueSeverity::Warning,
            code: "UNUSUAL_FPS".into(),
            shot_id: None,
            message: format!("FPS {} is outside typical 24-60 range for 2GB VRAM.", story.fps),
            fix_hint: Some("Use fps: 30 for optimal 2GB VRAM export speed.".into()),
        });
    }

    if let Some(bgm) = &story.bgm {
        let p = project_dir.join(&bgm.file);
        if !p.exists() {
            issues.push(DoctorIssue {
                severity: IssueSeverity::Error,
                code: "MISSING_BGM_FILE".into(),
                shot_id: None,
                message: format!("BGM file not found: {}", bgm.file),
                fix_hint: Some("Place the audio file inside project directory or remove bgm.".into()),
            });
        }
    }

    if let Some(voice) = &story.voice {
        let p = project_dir.join(&voice.file);
        if !p.exists() {
            issues.push(DoctorIssue {
                severity: IssueSeverity::Error,
                code: "MISSING_VOICE_FILE".into(),
                shot_id: None,
                message: format!("Voice file not found: {}", voice.file),
                fix_hint: Some("Run the `import_voice` tool or remove voice.".into()),
            });
        } else if let Some(len) = crate::audio_sfx::wav_duration_secs(&p) {
            let end = voice.at.max(0.0) + len;
            let total = story.total_duration_secs();
            if end > total + 0.02 {
                issues.push(DoctorIssue {
                    severity: IssueSeverity::Warning,
                    code: "VOICE_LONGER_THAN_STORY".into(),
                    shot_id: None,
                    message: format!("Voice ends at {end:.2}s but the story is {total:.2}s; the end is cut off."),
                    fix_hint: Some("Lengthen the shots to cover the voice.".into()),
                });
            }
        }
        if voice.captions && !voice.words.is_empty() {
            for shot in &story.shots {
                if shot.caption.as_ref().is_some_and(|c| c.style != "hook_banner") {
                    issues.push(DoctorIssue {
                        severity: IssueSeverity::Warning,
                        code: "CAPTION_OVERLAP".into(),
                        shot_id: Some(shot.id.clone()),
                        message: "The shot caption and the spoken-word captions use the same place.".into(),
                        fix_hint: Some("Remove the shot caption, use style 'hook_banner', or set voice.captions to false.".into()),
                    });
                }
            }
        }
    }

    for shot in &story.shots {
        let hdri = match shot.atmosphere.preset.as_str() {
            "real_day" => Some("hdri/sky_day_cloudy.hdr"),
            "real_gold" => Some("hdri/sky_sunset.hdr"),
            _ => None,
        };
        if let Some(rel) = hdri.filter(|rel| !project_dir.join(rel).exists()) {
            issues.push(DoctorIssue {
                severity: IssueSeverity::Error,
                code: "MISSING_HDRI".into(),
                shot_id: Some(shot.id.clone()),
                message: format!("Atmosphere '{}' needs {rel}.", shot.atmosphere.preset),
                fix_hint: Some("Copy the sky file into the project's hdri folder.".into()),
            });
        }
        for (name, action) in &shot.actors {
            if let Some(rel) = action.prop.as_deref().filter(|p| p.ends_with(".glb")) {
                if !project_dir.join(rel).exists() {
                    issues.push(DoctorIssue {
                        severity: IssueSeverity::Error,
                        code: "MISSING_PROP_MODEL".into(),
                        shot_id: Some(shot.id.clone()),
                        message: format!("Prop of '{name}' not found: {rel}"),
                        fix_hint: Some("Point prop to an existing .glb in props/.".into()),
                    });
                }
            }
        }
    }

    for (name, member) in &story.cast {
        cast_heights.insert(name.clone(), member.height_meters.max(0.5));
        let model_path = project_dir.join(&member.model);
        if !model_path.exists() {
            issues.push(DoctorIssue {
                severity: IssueSeverity::Error,
                code: "MISSING_CAST_MODEL".into(),
                shot_id: None,
                message: format!("Cast '{name}' model not found: {}", member.model),
                fix_hint: Some("Run `fastermilender init` or point to an existing .glb path.".into()),
            });
            cast_vram.insert(name.clone(), 0.0);
            continue;
        }
        match inspect_glb(&model_path) {
            Ok(rep) => {
                cast_vram.insert(name.clone(), rep.estimated_vram_mb);
                if rep.estimated_vram_mb > 220.0 {
                    issues.push(DoctorIssue {
                        severity: IssueSeverity::Warning,
                        code: "HIGH_VRAM_CHARACTER".into(),
                        shot_id: None,
                        message: format!(
                            "Cast '{name}' ({}) estimates {:.1} MB VRAM.",
                            member.model, rep.estimated_vram_mb
                        ),
                        fix_hint: Some(format!(
                            "Run `fastermilender optimize-glb {} --max-dim 1024`.",
                            member.model
                        )),
                    });
                }
                if !rep.humanoid_rig_detected {
                    issues.push(DoctorIssue {
                        severity: IssueSeverity::Info,
                        code: "NON_HUMANOID_RIG".into(),
                        shot_id: None,
                        message: format!(
                            "Cast '{name}' did not match standard humanoid bone names; procedural walk may be limited."
                        ),
                        fix_hint: Some("Use Mixamo/AccuRIG/MakeHuman named bones (Hips, Chest, Head, LeftLeg, RightLeg).".into()),
                    });
                }
            }
            Err(e) => {
                issues.push(DoctorIssue {
                    severity: IssueSeverity::Error,
                    code: "INVALID_CAST_GLB".into(),
                    shot_id: None,
                    message: format!("Failed to parse cast '{name}' GLB ({}): {e}", member.model),
                    fix_hint: Some("Verify the file is a valid glTF 2.0 .glb binary.".into()),
                });
                cast_vram.insert(name.clone(), 0.0);
            }
        }
    }

    if story.shots.is_empty() {
        issues.push(DoctorIssue {
            severity: IssueSeverity::Error,
            code: "NO_SHOTS".into(),
            shot_id: None,
            message: "Story has zero shots.".into(),
            fix_hint: Some("Add at least one shot to `shots`.".into()),
        });
    }

    let aspect = if story.resolution[1] > 0 {
        story.resolution[0] as f32 / story.resolution[1] as f32
    } else {
        9.0 / 16.0
    };

    let mut shot_summaries = Vec::new();
    let mut peak_vram_mb = 0.0f32;
    let mut cursor = 0.0f32;

    for shot in &story.shots {
        let mut shot_vram = BASE_BUFFERS_VRAM_MB + if shot.camera.bokeh > 0.01 { 3.5 } else { 0.0 };

        if shot.duration <= 0.1 {
            issues.push(DoctorIssue {
                severity: IssueSeverity::Error,
                code: "INVALID_SHOT_DURATION".into(),
                shot_id: Some(shot.id.clone()),
                message: format!("Shot '{}' duration ({:.2}s) must be > 0.1s.", shot.id, shot.duration),
                fix_hint: Some("Use 1.5s to 6.0s per Shorts shot for crisp pacing.".into()),
            });
        }

        if let Some(env_file) = &shot.environment {
            let vram = if let Some(&cached) = env_vram_cache.get(env_file) {
                cached
            } else {
                let p = project_dir.join(env_file);
                if !p.exists() {
                    issues.push(DoctorIssue {
                        severity: IssueSeverity::Error,
                        code: "MISSING_ENV_MODEL".into(),
                        shot_id: Some(shot.id.clone()),
                        message: format!("Environment model not found: {env_file}"),
                        fix_hint: Some("Check relative path or omit `environment` for procedural fallback.".into()),
                    });
                    0.0
                } else {
                    match inspect_glb(&p) {
                        Ok(r) => {
                            if r.estimated_vram_mb > 320.0 {
                                issues.push(DoctorIssue {
                                    severity: IssueSeverity::Warning,
                                    code: "HIGH_VRAM_ENV".into(),
                                    shot_id: Some(shot.id.clone()),
                                    message: format!(
                                        "Environment '{}' uses ~{:.1} MB VRAM.",
                                        env_file, r.estimated_vram_mb
                                    ),
                                    fix_hint: Some(format!(
                                        "Run `fastermilender optimize-glb {env_file} --max-dim 1024` (or 512 for dark backgrounds)."
                                    )),
                                });
                            }
                            env_vram_cache.insert(env_file.clone(), r.estimated_vram_mb);
                            env_nodes_cache.insert(env_file.clone(), r.node_names.clone());
                            env_bounds_cache.insert(env_file.clone(), (r.bounds_min, r.bounds_max));
                            r.estimated_vram_mb
                        }
                        Err(e) => {
                            issues.push(DoctorIssue {
                                severity: IssueSeverity::Error,
                                code: "INVALID_ENV_GLB".into(),
                                shot_id: Some(shot.id.clone()),
                                message: format!("Failed to parse environment GLB '{env_file}': {e}"),
                                fix_hint: None,
                            });
                            0.0
                        }
                    }
                }
            };
            shot_vram += vram;
        }

        // Validate stage_actions target node names against loaded environment GLB
        if !shot.stage_actions.is_empty() {
            if let Some(env_file) = &shot.environment {
                if let Some(nodes) = env_nodes_cache.get(env_file) {
                    for sa in &shot.stage_actions {
                        if !nodes.iter().any(|n| n == &sa.node) {
                            issues.push(DoctorIssue {
                                severity: IssueSeverity::Warning,
                                code: "UNKNOWN_STAGE_NODE".into(),
                                shot_id: Some(shot.id.clone()),
                                message: format!(
                                    "Stage action targets unknown node '{}' in '{}'.",
                                    sa.node, env_file
                                ),
                                fix_hint: Some(format!("Available nodes: {}", nodes.join(", "))),
                            });
                        }
                    }
                }
            }
        }

        // Validate actor membership, VRAM sum (shot-by-shot streaming!), and foot-sliding speeds.
        let mut actor_keys: Vec<&String> = shot.actors.keys().collect();
        actor_keys.sort();
        for actor_name in &actor_keys {
            if !story.cast.contains_key(*actor_name) {
                issues.push(DoctorIssue {
                    severity: IssueSeverity::Error,
                    code: "UNKNOWN_ACTOR".into(),
                    shot_id: Some(shot.id.clone()),
                    message: format!("Actor '{actor_name}' is not declared in `cast`."),
                    fix_hint: Some(format!("Add '{actor_name}' to top-level `cast`.")),
                });
                continue;
            }
            shot_vram += cast_vram.get(*actor_name).copied().unwrap_or(0.0);

            let action = &shot.actors[*actor_name];
            if let Some(mv) = &action.move_path {
                let horiz_dist = actor_path_length(action);
                if shot.duration > 0.01 && horiz_dist > 0.05 {
                    let speed = horiz_dist / shot.duration;
                    let anim_lower = mv.anim.to_ascii_lowercase();
                    if anim_lower.starts_with("walk") && !(0.4..=2.2).contains(&speed) {
                        let ideal = if speed > 2.2 { horiz_dist / 1.35 } else { horiz_dist / 0.9 };
                        issues.push(DoctorIssue {
                            severity: IssueSeverity::Warning,
                            code: "FOOT_SLIDING_SPEED".into(),
                            shot_id: Some(shot.id.clone()),
                            message: format!(
                                "Actor '{actor_name}' moves at {:.2} m/s with '{}', which may look unnatural (ideal walk: 0.4-2.2 m/s).",
                                speed, mv.anim
                            ),
                            fix_hint: Some(format!(
                                "Adjust shot duration to ~{:.1}s, shorten path distance, or switch anim to 'run_panic'.",
                                ideal.clamp(1.0, 12.0)
                            )),
                        });
                    } else if anim_lower.starts_with("run") && !(2.0..=6.5).contains(&speed) {
                        issues.push(DoctorIssue {
                            severity: IssueSeverity::Warning,
                            code: "FOOT_SLIDING_SPEED".into(),
                            shot_id: Some(shot.id.clone()),
                            message: format!(
                                "Actor '{actor_name}' moves at {:.2} m/s with '{}' (ideal run: 2.0-6.5 m/s).",
                                speed, mv.anim
                            ),
                            fix_hint: Some("Adjust shot duration or switch anim to 'walk_cautious'.".into()),
                        });
                    }
                }
            }
        }

        // AABB horizontal collision check between distinct actors at start/mid/end.
        for i in 0..actor_keys.len() {
            for j in (i + 1)..actor_keys.len() {
                let a_name = actor_keys[i];
                let b_name = actor_keys[j];
                let a_act = &shot.actors[a_name];
                let b_act = &shot.actors[b_name];
                for &u in &[0.0f32, 0.5, 1.0] {
                    let pa = sample_actor_pos(a_act, u);
                    let pb = sample_actor_pos(b_act, u);
                    let horiz = Vec3::new(pa.x - pb.x, 0.0, pa.z - pb.z).length();
                    if horiz < 0.42 {
                        issues.push(DoctorIssue {
                            severity: IssueSeverity::Warning,
                            code: "ACTOR_COLLISION".into(),
                            shot_id: Some(shot.id.clone()),
                            message: format!(
                                "Actors '{a_name}' and '{b_name}' overlap ({:.2}m apart) at t={:.0}%.",
                                horiz,
                                u * 100.0
                            ),
                            fix_hint: Some("Separate actor positions by at least 0.6m horizontally.".into()),
                        });
                        break;
                    }
                }
            }
        }

        // Indoor camera wall occlusion check
        if let Some(env_file) = &shot.environment {
            let e_lower = env_file.to_ascii_lowercase();
            let is_indoor = e_lower.contains("hallway")
                || e_lower.contains("elevator")
                || e_lower.contains("security")
                || e_lower.contains("subway");
            if is_indoor {
                if let Some(&(bmin, bmax)) = env_bounds_cache.get(env_file) {
                    for &u in &[0.0f32, 0.5, 1.0] {
                        let (cam_pos, _) = compute_camera_pose(&shot.camera, shot, &cast_heights, u);
                        if cam_pos.x < bmin[0] - 0.18
                            || cam_pos.x > bmax[0] + 0.18
                            || cam_pos.z < bmin[2] - 0.18
                            || cam_pos.z > bmax[2] + 0.18
                        {
                            issues.push(DoctorIssue {
                                severity: IssueSeverity::Warning,
                                code: "CAMERA_OCCLUDED".into(),
                                shot_id: Some(shot.id.clone()),
                                message: format!(
                                    "Camera position ({:.2}, {:.2}, {:.2}) exits enclosed environment '{}' bounds at t={:.0}%.",
                                    cam_pos.x, cam_pos.y, cam_pos.z, env_file, u * 100.0
                                ),
                                fix_hint: Some("Reduce camera offset, clear out-of-bounds keyframes, or run `auto_fix_story`.".into()),
                            });
                            break;
                        }
                    }
                }
            }
        }

        // Camera target & 9:16 frustum + Shorts Safe-Zone check.
        if !shot.actors.contains_key(&shot.camera.target) {
            issues.push(DoctorIssue {
                severity: IssueSeverity::Error,
                code: "INVALID_CAMERA_TARGET".into(),
                shot_id: Some(shot.id.clone()),
                message: format!(
                    "Camera target '{}' is not present in shot '{}' actors.",
                    shot.camera.target, shot.id
                ),
                fix_hint: Some("Set `camera.target` to one of the actor keys in this shot.".into()),
            });
        } else if shot.camera.preset != "first_person_pov" {
            let target_act = &shot.actors[&shot.camera.target];
            let h = cast_heights.get(&shot.camera.target).copied().unwrap_or(1.75);
            for &u in &[0.0f32, 0.5, 1.0] {
                let (cam_pos, cam_look, eff_fov) =
                    compute_camera_pose_and_fov(&shot.camera, shot, &cast_heights, u);
                let actor_base = sample_actor_pos(target_act, u);
                let head = actor_base + Vec3::Y * (h * 0.90);
                let chest = actor_base + Vec3::Y * (h * 0.65);
                match project_to_screen_uv(chest, cam_pos, cam_look, eff_fov, aspect) {
                    None => {
                        issues.push(DoctorIssue {
                            severity: IssueSeverity::Warning,
                            code: "ACTOR_OUT_OF_FRAME".into(),
                            shot_id: Some(shot.id.clone()),
                            message: format!(
                                "Target '{}' is behind the camera at t={:.0}%.",
                                shot.camera.target,
                                u * 100.0
                            ),
                            fix_hint: Some("Change camera preset, increase fov, or add camera offset.".into()),
                        });
                        break;
                    }
                    Some((cx, cy)) => {
                        if !(0.02..=0.98).contains(&cx) || !(0.02..=0.98).contains(&cy) {
                            issues.push(DoctorIssue {
                                severity: IssueSeverity::Warning,
                                code: "ACTOR_OUT_OF_FRAME".into(),
                                shot_id: Some(shot.id.clone()),
                                message: format!(
                                    "Target '{}' chest projects outside 9:16 frame (uv={:.2},{:.2}) at t={:.0}%.",
                                    shot.camera.target, cx, cy, u * 100.0
                                ),
                                fix_hint: Some("Increase `camera.fov` (e.g. 46) or pull camera offset back.".into()),
                            });
                            break;
                        }
                        if cx > 0.85 || cy > 0.80 {
                            issues.push(DoctorIssue {
                                severity: IssueSeverity::Warning,
                                code: "OBSCURED_BY_SHORTS_UI_BUTTONS".into(),
                                shot_id: Some(shot.id.clone()),
                                message: format!(
                                    "Target '{}' overlaps YouTube Shorts UI rail/caption zone (uv={:.2},{:.2}) at t={:.0}%.",
                                    shot.camera.target, cx, cy, u * 100.0
                                ),
                                fix_hint: Some("Reframe actor toward center-left (x < 0.82, y < 0.78).".into()),
                            });
                            break;
                        }
                    }
                }
                if let Some((_hx, hy)) =
                    project_to_screen_uv(head, cam_pos, cam_look, eff_fov, aspect)
                {
                    if hy < 0.04 {
                        issues.push(DoctorIssue {
                            severity: IssueSeverity::Warning,
                            code: "HEAD_CLIPPED_TOP".into(),
                            shot_id: Some(shot.id.clone()),
                            message: format!(
                                "Target '{}' head clips near top edge (y={:.2}) at t={:.0}%.",
                                shot.camera.target, hy, u * 100.0
                            ),
                            fix_hint: Some("Increase `camera.fov` or shift camera offset slightly back/up.".into()),
                        });
                        break;
                    }
                }
            }
        }

        // Validate SFX cues
        for cue in &shot.sfx {
            let p = project_dir.join(&cue.file);
            if !p.exists() {
                issues.push(DoctorIssue {
                    severity: IssueSeverity::Error,
                    code: "MISSING_SFX_FILE".into(),
                    shot_id: Some(shot.id.clone()),
                    message: format!("SFX file not found: {}", cue.file),
                    fix_hint: Some("Use a valid .wav/.mp3 path relative to the project folder.".into()),
                });
            }
            if cue.at < 0.0 || cue.at > shot.duration {
                issues.push(DoctorIssue {
                    severity: IssueSeverity::Warning,
                    code: "SFX_OUTSIDE_SHOT".into(),
                    shot_id: Some(shot.id.clone()),
                    message: format!(
                        "SFX '{}' starts at {:.2}s, outside shot duration {:.2}s.",
                        cue.file, cue.at, shot.duration
                    ),
                    fix_hint: Some("Set `at` within [0.0, shot.duration].".into()),
                });
            }
        }

        // Peak VRAM check (Shot-by-Shot streaming means we only hold ONE shot in VRAM!)
        peak_vram_mb = peak_vram_mb.max(shot_vram);
        if shot_vram > story.vram_budget_mb as f32 {
            issues.push(DoctorIssue {
                severity: IssueSeverity::Error,
                code: "VRAM_BUDGET_EXCEEDED".into(),
                shot_id: Some(shot.id.clone()),
                message: format!(
                    "Shot '{}' estimates {:.1} MB VRAM, exceeding 2GB-safe budget of {} MB.",
                    shot.id, shot_vram, story.vram_budget_mb
                ),
                fix_hint: Some("Run `fastermilender optimize-glb <model> --max-dim 1024` or reduce active actors in this shot.".into()),
            });
        }

        shot_summaries.push(ShotSummary {
            id: shot.id.clone(),
            start_secs: (cursor * 100.0).round() / 100.0,
            duration_secs: shot.duration,
            estimated_vram_mb: (shot_vram * 10.0).round() / 10.0,
            camera_preset: shot.camera.preset.clone(),
            sfx_count: shot.sfx.len(),
        });
        cursor += shot.duration.max(0.0);
    }

    // Seamless viral loop seam check (final frame vs first frame)
    if story.loop_seamless && !story.shots.is_empty() {
        let first = &story.shots[0];
        let last = story.shots.last().unwrap();
        let (cam_start, _) = compute_camera_pose(&first.camera, first, &cast_heights, 0.0);
        let (cam_end, _) = compute_camera_pose(&last.camera, last, &cast_heights, 1.0);
        let cam_gap = (cam_start - cam_end).length();
        let actor_gap = if first.camera.target == last.camera.target {
            match (
                first.actors.get(&first.camera.target),
                last.actors.get(&last.camera.target),
            ) {
                (Some(a0), Some(a1)) => (sample_actor_pos(a0, 0.0) - sample_actor_pos(a1, 1.0)).length(),
                _ => 0.0,
            }
        } else {
            0.0
        };
        if first.environment != last.environment
            || first.transition.as_deref() == Some("fade_black")
            || cam_gap > 0.65
            || actor_gap > 0.55
        {
            issues.push(DoctorIssue {
                severity: IssueSeverity::Warning,
                code: "LOOP_SEAM_MISMATCH".into(),
                shot_id: Some(last.id.clone()),
                message: format!(
                    "Seamless loop seam mismatch (env_match={}, cam_gap={:.2}m, actor_gap={:.2}m, shot1_transition={:?}).",
                    first.environment == last.environment,
                    cam_gap,
                    actor_gap,
                    first.transition
                ),
                fix_hint: Some("Run `auto_fix_story` to align final shot camera/actor/environment with Shot 1 start.".into()),
            });
        }
    }

    let ok = !issues.iter().any(|i| i.severity == IssueSeverity::Error);
    DoctorReport {
        ok,
        title: story.title.clone(),
        resolution: story.resolution,
        fps: story.fps,
        total_duration_secs: (story.total_duration_secs() * 100.0).round() / 100.0,
        total_frames: story.total_frames(),
        vram_budget_mb: story.vram_budget_mb,
        peak_vram_mb: (peak_vram_mb * 10.0).round() / 10.0,
        shots: shot_summaries,
        issues,
    }
}
