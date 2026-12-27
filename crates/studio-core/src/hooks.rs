use crate::autofix::auto_fix_story;
use crate::schema::{ActorBeat, CaptionSpec, Story};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookVariantInfo {
    pub id: String,
    pub path: String,
    pub hook_strategy: String,
    pub doctor_ok: bool,
    pub remaining_issues: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookVariantsReport {
    pub ok: bool,
    pub out_dir: String,
    pub variants: Vec<HookVariantInfo>,
}

/// Generates 3 distinct A/B opening hook story variants (first ~2s) from a base `story.json`,
/// runs Scene Doctor auto-fix on each, and saves them under `<project_dir>/<out_subdir>/`.
pub fn generate_hook_variants(
    base_story: &Story,
    project_dir: &Path,
    out_subdir: &str,
) -> Result<HookVariantsReport, String> {
    if base_story.shots.is_empty() {
        return Err("Cannot generate hook variants from a story with zero shots.".to_string());
    }
    let out_dir = project_dir.join(out_subdir);
    fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;

    let specs: [(&str, &str, &str, &str, &str, f32); 3] = [
        (
            "hook_a_closeup_flash",
            "close_up_tension",
            "flash_cut",
            "WAIT. DID IT MOVE?",
            "WATCH THE SHADOW.",
            0.16,
        ),
        (
            "hook_b_pov_glitch",
            "first_person_pov",
            "glitch_cut",
            "DON'T BLINK.",
            "3:00 AM FOOTAGE.",
            0.18,
        ),
        (
            "hook_c_dolly_shock",
            "dolly_zoom_shock",
            "cut",
            "I HEARD IT TWICE.",
            "NOBODY WAS THERE.",
            0.22,
        ),
    ];

    let mut variants = Vec::new();
    for (id, preset, transition, headline, subtext, shake) in specs {
        let mut v = base_story.clone();
        v.title = format!("{} ({id})", base_story.title);
        let shot0 = &mut v.shots[0];
        shot0.camera.preset = preset.to_string();
        shot0.camera.shake = shake;
        shot0.camera.fov = if preset == "first_person_pov" { 54.0 } else { 46.0 };
        shot0.transition = Some(transition.to_string());
        shot0.caption = Some(CaptionSpec {
            text: headline.to_string(),
            subtext: Some(subtext.to_string()),
            style: "hook_banner".to_string(),
            safe_zone: true,
            from: Some(0.05),
            to: Some((shot0.duration - 0.15).max(0.5)),
        });

        if id == "hook_c_dolly_shock" {
            let lead = shot0.camera.target.clone();
            if let Some(act) = shot0.actors.get_mut(&lead) {
                act.expression = Some("fear_wide".to_string());
                act.beats.push(ActorBeat {
                    at: (shot0.duration * 0.45).min(1.2),
                    anim: "look_around".to_string(),
                    look_at: act.look_at.clone(),
                    expression: Some("shock_gasp".to_string()),
                    reach_target: None,
                });
            }
        }

        let fix_rep = auto_fix_story(&mut v, project_dir);
        let rel = format!("{}/{id}.json", out_subdir.trim_end_matches('/'));
        let full = project_dir.join(&rel);
        v.save(&full).map_err(|e| e.to_string())?;

        variants.push(HookVariantInfo {
            id: id.to_string(),
            path: rel,
            hook_strategy: format!("{preset} + {transition}"),
            doctor_ok: fix_rep.doctor_after.ok,
            remaining_issues: fix_rep.doctor_after.issues.len(),
        });
    }

    Ok(HookVariantsReport {
        ok: variants.iter().all(|v| v.doctor_ok),
        out_dir: out_dir.display().to_string(),
        variants,
    })
}
