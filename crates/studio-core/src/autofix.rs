use crate::doctor::{
    actor_path_length, compute_camera_pose, project_to_screen_uv, sample_actor_pos, validate_story,
    DoctorReport,
};
use crate::glb_tools::optimize_glb_textures;
use crate::schema::{ActorAction, Story};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoFixReport {
    pub fixes_applied: Vec<String>,
    pub doctor_before_issues: usize,
    pub doctor_after: DoctorReport,
}

/// Automatically repairs common AI-directed 9:16 scene issues:
/// - FOOT_SLIDING_SPEED (switches to run or adjusts shot duration using spline arc-length)
/// - ACTOR_COLLISION (separates overlapping actors horizontally)
/// - SFX_OUTSIDE_SHOT (clamps cue timestamp inside [0, duration])
/// - ACTOR_OUT_OF_FRAME / HEAD_CLIPPED_TOP / OBSCURED_BY_SHORTS_UI_BUTTONS (reframes FOV/offset)
/// - CAMERA_OCCLUDED (pulls camera back inside enclosed indoor environment bounds)
/// - LOOP_SEAM_MISMATCH (aligns final shot seam to Shot 1 start for seamless looping)
/// - VRAM_BUDGET_EXCEEDED (downscales embedded GLB textures to 1024px)
pub fn auto_fix_story(story: &mut Story, project_dir: &Path) -> AutoFixReport {
    let before = validate_story(story, project_dir);
    let doctor_before_issues = before.issues.len();
    let mut fixes = Vec::new();

    // 1. Optimize oversized GLB textures if VRAM budget exceeded
    if before
        .issues
        .iter()
        .any(|i| i.code == "VRAM_BUDGET_EXCEEDED" || i.code == "HIGH_VRAM_CHARACTER" || i.code == "HIGH_VRAM_ENV")
    {
        let mut candidates = Vec::new();
        for c in story.cast.values() {
            candidates.push(c.model.clone());
        }
        for s in &story.shots {
            if let Some(env) = &s.environment {
                candidates.push(env.clone());
            }
        }
        candidates.sort();
        candidates.dedup();
        for rel in candidates {
            let p = project_dir.join(&rel);
            if p.exists() {
                if let Ok(opt) = optimize_glb_textures(&p, &p, 1024) {
                    if opt.textures_resized > 0 {
                        fixes.push(format!(
                            "Downscaled {} texture(s) in {} ({:.1} -> {:.1} MB VRAM)",
                            opt.textures_resized, rel, opt.before_vram_mb, opt.after_vram_mb
                        ));
                    }
                }
            }
        }
    }

    let mut cast_heights = BTreeMap::new();
    for (k, v) in &story.cast {
        cast_heights.insert(k.clone(), v.height_meters.max(0.5));
    }
    let aspect = if story.resolution[1] > 0 {
        story.resolution[0] as f32 / story.resolution[1] as f32
    } else {
        9.0 / 16.0
    };

    for shot in &mut story.shots {
        if shot.duration < 0.2 {
            shot.duration = 2.0;
            fixes.push(format!("Shot '{}': raised invalid duration to 2.0s", shot.id));
        }

        // 2. Fix SFX cues outside shot bounds
        let max_at = (shot.duration - 0.05).max(0.0);
        for cue in &mut shot.sfx {
            if cue.at < 0.0 {
                cue.at = 0.0;
                fixes.push(format!("Shot '{}': clamped negative SFX '{}' start to 0.0s", shot.id, cue.file));
            } else if cue.at > shot.duration {
                cue.at = max_at;
                fixes.push(format!("Shot '{}': clamped SFX '{}' start to {:.2}s", shot.id, cue.file, max_at));
            }
        }

        // 3. Fix Foot-Sliding speeds using true Catmull-Rom arc-length distance
        let mut requested_duration: Option<f32> = None;
        for (actor_name, act) in &mut shot.actors {
            let dist = actor_path_length(act);
            if let Some(mv) = &mut act.move_path {
                if dist > 0.05 && shot.duration > 0.01 {
                    let speed = dist / shot.duration;
                    let anim_lower = mv.anim.to_ascii_lowercase();
                    if anim_lower.starts_with("walk") && speed > 2.2 {
                        if speed <= 5.5 {
                            mv.anim = "run_panic".to_string();
                            fixes.push(format!(
                                "Shot '{}': switched '{}' from walk to 'run_panic' ({:.2} m/s)",
                                shot.id, actor_name, speed
                            ));
                        } else {
                            let ideal = (dist / 1.35).clamp(1.2, 12.0);
                            requested_duration = Some(requested_duration.unwrap_or(0.0).max(ideal));
                            fixes.push(format!(
                                "Shot '{}': adjusted duration toward {:.1}s to match walk distance ({:.1}m)",
                                shot.id, ideal, dist
                            ));
                        }
                    } else if anim_lower.starts_with("walk") && speed < 0.4 {
                        let ideal = (dist / 0.85).clamp(1.2, 12.0);
                        requested_duration = Some(ideal);
                        fixes.push(format!(
                            "Shot '{}': tightened duration toward {:.1}s to eliminate slow walk slide ({:.2} m/s)",
                            shot.id, ideal, speed
                        ));
                    } else if anim_lower.starts_with("run") && speed < 2.0 {
                        mv.anim = "walk_normal".to_string();
                        fixes.push(format!(
                            "Shot '{}': switched '{}' from run to 'walk_normal' ({:.2} m/s)",
                            shot.id, actor_name, speed
                        ));
                    }
                }
            }
        }
        if let Some(new_dur) = requested_duration {
            shot.duration = (new_dur * 10.0).round() / 10.0;
            let cap = (shot.duration - 0.05).max(0.0);
            for cue in &mut shot.sfx {
                if cue.at > shot.duration {
                    cue.at = cap;
                }
            }
        }

        // 4. Separate colliding actors horizontally
        let keys: Vec<String> = shot.actors.keys().cloned().collect();
        for i in 0..keys.len() {
            for j in (i + 1)..keys.len() {
                let pa = sample_actor_pos(&shot.actors[&keys[i]], 0.5);
                let pb = sample_actor_pos(&shot.actors[&keys[j]], 0.5);
                let diff = Vec3::new(pb.x - pa.x, 0.0, pb.z - pa.z);
                let dist = diff.length();
                if dist < 0.45 {
                    let dir = if dist > 0.001 {
                        diff / dist
                    } else {
                        Vec3::X
                    };
                    let push = dir * (0.72 - dist);
                    let target_b = shot.actors.get_mut(&keys[j]).unwrap();
                    if let Some(mv) = &mut target_b.move_path {
                        mv.from[0] += push.x;
                        mv.from[2] += push.z;
                        mv.to[0] += push.x;
                        mv.to[2] += push.z;
                        for wp in &mut mv.waypoints {
                            wp[0] += push.x;
                            wp[2] += push.z;
                        }
                    } else if let Some(p) = &mut target_b.pos {
                        p[0] += push.x;
                        p[2] += push.z;
                    } else {
                        target_b.pos = Some([pa.x + push.x, pa.y, pa.z + push.z]);
                    }
                    fixes.push(format!(
                        "Shot '{}': separated colliding actors '{}' and '{}' to 0.72m",
                        shot.id, keys[i], keys[j]
                    ));
                }
            }
        }

        // 5. Fix camera occluded outside indoor room walls
        let was_occluded = before
            .issues
            .iter()
            .any(|i| i.code == "CAMERA_OCCLUDED" && i.shot_id.as_deref() == Some(shot.id.as_str()));
        if was_occluded {
            shot.camera.offset = Some([0.0, 0.0, 0.0]);
            shot.camera.keyframes.clear();
            if let Some(env_file) = &shot.environment {
                let p = project_dir.join(env_file);
                if let Ok(rep) = crate::glb_tools::inspect_glb(&p) {
                    let mut still_out = false;
                    for &u in &[0.0f32, 0.5, 1.0] {
                        let (cp, _) = compute_camera_pose(&shot.camera, shot, &cast_heights, u);
                        if cp.x < rep.bounds_min[0] - 0.18
                            || cp.x > rep.bounds_max[0] + 0.18
                            || cp.z < rep.bounds_min[2] - 0.18
                            || cp.z > rep.bounds_max[2] + 0.18
                        {
                            still_out = true;
                            break;
                        }
                    }
                    if still_out {
                        shot.camera.preset = "first_person_pov".to_string();
                    }
                }
            }
            fixes.push(format!(
                "Shot '{}': pulled occluded camera back inside indoor room bounds (preset='{}')",
                shot.id, shot.camera.preset
            ));
        }

        // 6. Reframe 9:16 camera if target is out of frame, clipped at top, or behind Shorts UI
        if shot.camera.preset != "first_person_pov" && shot.actors.contains_key(&shot.camera.target) {
            let mut needs_reframe = false;
            let h = cast_heights.get(&shot.camera.target).copied().unwrap_or(1.75);
            let act = &shot.actors[&shot.camera.target];
            for &u in &[0.0f32, 0.5, 1.0] {
                let (cam_pos, cam_look) =
                    compute_camera_pose(&shot.camera, shot, &cast_heights, u);
                let base = sample_actor_pos(act, u);
                let chest = base + Vec3::Y * (h * 0.65);
                let head = base + Vec3::Y * (h * 0.90);
                let c_uv = project_to_screen_uv(chest, cam_pos, cam_look, shot.camera.fov, aspect);
                let h_uv = project_to_screen_uv(head, cam_pos, cam_look, shot.camera.fov, aspect);
                if c_uv.is_none()
                    || h_uv.is_none()
                    || c_uv.map(|(x, y)| !(0.05..=0.83).contains(&x) || !(0.05..=0.78).contains(&y)).unwrap_or(true)
                    || h_uv.map(|(_x, y)| y < 0.06).unwrap_or(true)
                {
                    needs_reframe = true;
                    break;
                }
            }
            if needs_reframe {
                shot.camera.fov = shot.camera.fov.max(48.0).min(56.0);
                shot.camera.offset = Some([0.0, 0.0, 0.0]);
                let (cam_pos, cam_look) =
                    compute_camera_pose(&shot.camera, shot, &cast_heights, 0.5);
                let base = sample_actor_pos(act, 0.5);
                let chest = base + Vec3::Y * (h * 0.65);
                let c_uv = project_to_screen_uv(chest, cam_pos, cam_look, shot.camera.fov, aspect);
                if c_uv.map(|(x, y)| !(0.05..=0.84).contains(&x) || !(0.05..=0.79).contains(&y)).unwrap_or(true) {
                    shot.camera.fov = 52.0;
                    shot.camera.preset = "low_angle_reveal".to_string();
                }
                fixes.push(format!(
                    "Shot '{}': reframed camera (fov={:.0}, preset='{}') into Shorts Safe-Zone",
                    shot.id, shot.camera.fov, shot.camera.preset
                ));
            }
        }
    }

    // 7. Align final shot seam to Shot 1 start if loop_seamless mismatched
    if story.loop_seamless
        && !story.shots.is_empty()
        && before.issues.iter().any(|i| i.code == "LOOP_SEAM_MISMATCH")
    {
        story.shots[0].transition = Some("cut".to_string());
        let first_env = story.shots[0].environment.clone();
        let first_cam = story.shots[0].camera.clone();
        let lead = first_cam.target.clone();
        let start_pos = story.shots[0]
            .actors
            .get(&lead)
            .map(|a| sample_actor_pos(a, 0.0).to_array());
        let (first_pos, first_look, first_fov) =
            crate::doctor::compute_camera_pose_and_fov(&first_cam, &story.shots[0], &cast_heights, 0.0);

        if let Some(last) = story.shots.last_mut() {
            let (last_start_pos, last_start_look, last_start_fov) =
                crate::doctor::compute_camera_pose_and_fov(&last.camera, last, &cast_heights, 0.0);
            last.environment = first_env;
            last.camera = first_cam;
            if let Some(sp) = start_pos {
                if let Some(act) = last.actors.get_mut(&lead) {
                    if let Some(mv) = &mut act.move_path {
                        mv.to = sp;
                    } else {
                        act.pos = Some(sp);
                    }
                } else {
                    last.actors.insert(
                        lead,
                        ActorAction {
                            pos: Some(sp),
                            move_path: None,
                            anim: Some("idle_tense".to_string()),
                            prop: None,
                            grip: None,
                            auto_footsteps: None,
                            expression: None,
                            reach_target: None,
                            face_towards: None,
                            look_at: None,
                            beats: vec![],
                        },
                    );
                }
            }
            let (last_end_pos, _, _) =
                crate::doctor::compute_camera_pose_and_fov(&last.camera, last, &cast_heights, 1.0);
            if (last_end_pos - first_pos).length() > 0.35 {
                last.camera.preset = "custom_spline".to_string();
                last.camera.offset = Some([0.0, 0.0, 0.0]);
                last.camera.keyframes = vec![
                    crate::schema::CameraKeyframe {
                        at_u: 0.0,
                        pos: last_start_pos.to_array(),
                        look: last_start_look.to_array(),
                        fov: Some(last_start_fov),
                    },
                    crate::schema::CameraKeyframe {
                        at_u: 1.0,
                        pos: first_pos.to_array(),
                        look: first_look.to_array(),
                        fov: Some(first_fov),
                    },
                ];
            }
        }
        fixes.push("Aligned final shot seam to Shot 1 for loop_seamless".to_string());
    }

    let doctor_after = validate_story(story, project_dir);
    AutoFixReport {
        fixes_applied: fixes,
        doctor_before_issues,
        doctor_after,
    }
}
