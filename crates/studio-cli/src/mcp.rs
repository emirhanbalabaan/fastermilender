use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use studio_core::assets::scan_project_assets;
use studio_core::audio_sfx::{available_sfx_synth_presets, synthesize_parametric_sfx};
use studio_core::autofix::auto_fix_story;
use studio_core::bootstrap::{available_templates, story_template};
use studio_core::bridge::DEFAULT_BRIDGE_PORT;
use studio_core::doctor::validate_story;
use studio_core::exporter::{render_headless_blocking_storyboard, render_headless_thumbnail};
use studio_core::exposure::analyze_storyboard_png;
use studio_core::glb_tools::{inspect_glb, normalize_and_optimize_glb, optimize_glb_textures};
use studio_core::hooks::generate_hook_variants;
use studio_core::schema::{story_json_schema, Shot, Story};
use studio_core::voice::import_voice;

fn write_json_line(out: &mut impl Write, val: &Value) -> io::Result<()> {
    let line = serde_json::to_string(val)?;
    out.write_all(line.as_bytes())?;
    out.write_all(b"\n")?;
    out.flush()
}

fn tool_text_result(id: Value, payload: Value, is_error: bool) -> Value {
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [{ "type": "text", "text": text }],
            "isError": is_error
        }
    })
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "get_story_schema",
            "description": "Returns the JSON Schema for fastermilender.story.v1 plus supported camera, atmosphere, expression, weather, particle, prop, animation, SFX synth, and template presets.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "list_project_assets",
            "description": "Lists all characters/*.glb, envs/*.glb, animations/*.glb, sfx/*.wav, and audio/*.wav inside the project with VRAM estimates and WAV durations.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "validate_story",
            "description": "Runs Scene Doctor on story.json: validates asset paths, 9:16 camera frustum visibility, YouTube Shorts UI safe-zone overlap, actor collisions, spline foot-sliding speeds, CAMERA_OCCLUDED, LOOP_SEAM_MISMATCH, and peak per-shot 2GB VRAM budget.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "story_file": { "type": "string", "description": "Optional path to story.json relative to project dir." }
                }
            }
        },
        {
            "name": "auto_fix_story",
            "description": "Automatically repairs foot-sliding speeds, actor collisions, out-of-bounds SFX cues, clipped/unsafe 9:16 camera framing, occluded indoor cameras, seamless loop seams, and oversized embedded GLB textures, then writes story.json.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "story_file": { "type": "string" }
                }
            }
        },
        {
            "name": "upsert_shot",
            "description": "Inserts a new Shot or replaces an existing Shot matching `shot.id` in story.json, validates it with Scene Doctor, and saves.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "shot": { "type": "object", "description": "Complete Shot object matching fastermilender.story.v1." },
                    "index": { "type": "integer", "description": "Optional insertion index when adding a new shot." }
                },
                "required": ["shot"]
            }
        },
        {
            "name": "delete_shot",
            "description": "Deletes a shot by `shot_id` from story.json and saves.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "shot_id": { "type": "string" }
                },
                "required": ["shot_id"]
            }
        },
        {
            "name": "apply_story_template",
            "description": "Applies one of the 6 built-in English silent/SFX story templates to story.json.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "template": {
                        "type": "string",
                        "enum": [
                            "locked_basement",
                            "midnight_alley",
                            "last_elevator",
                            "abandoned_subway",
                            "security_room",
                            "cabin_porch"
                        ]
                    }
                },
                "required": ["template"]
            }
        },
        {
            "name": "inspect_glb",
            "description": "Inspects a .glb/.gltf model: dimensions in meters, ground Y offset, triangle count, humanoid rig bones, node names, embedded animations, texture sizes, and estimated VRAM usage.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to .glb/.gltf relative to project dir." }
                },
                "required": ["path"]
            }
        },
        {
            "name": "optimize_glb_textures",
            "description": "Downscales oversized embedded PNG/JPEG textures inside a binary .glb (e.g., 4K -> 1K or 512px) to stay safely inside a 2GB VRAM budget.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "input": { "type": "string" },
                    "output": { "type": "string" },
                    "max_dim": { "type": "integer", "default": 1024 }
                },
                "required": ["input"]
            }
        },
        {
            "name": "render_storyboard",
            "description": "Renders a Rows = Shots x 3 Columns (START, MID, END) 9:16 contact sheet PNG with red YouTube Shorts Safe-Zone boundaries and automatic Rec.709 exposure analysis. Uses live Three.js GPU viewport if connected, else CPU blocking fallback.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "output_file": { "type": "string", "default": "previews/storyboard.png" },
                    "safe_zones": { "type": "boolean", "default": true }
                }
            }
        },
        {
            "name": "analyze_exposure",
            "description": "Analyzes a storyboard PNG contact sheet with Rec.709 luminance histogram metrics, flagging UNDEREXPOSED_DARK_SHOT, OVEREXPOSED_BLOWN_SHOT, or FLAT_LOW_CONTRAST per shot.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "image_path": { "type": "string", "default": "previews/storyboard.png" },
                    "shots": { "type": "integer", "description": "Optional shot count override; defaults to story.json shot count." }
                }
            }
        },
        {
            "name": "synthesize_sfx",
            "description": "Synthesizes a custom deterministic thriller/horror WAV sound effect inside the project using Rust PCM DSP.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "preset": {
                        "type": "string",
                        "enum": [
                            "clock_ticking",
                            "heavy_breathing",
                            "metal_scrape",
                            "glass_shatter",
                            "fluorescent_buzz",
                            "sub_drop"
                        ]
                    },
                    "output_file": { "type": "string" },
                    "duration_secs": { "type": "number" },
                    "intensity": { "type": "number", "default": 1.0 },
                    "pitch_scale": { "type": "number", "default": 1.0 }
                },
                "required": ["preset"]
            }
        },
        {
            "name": "import_and_normalize_glb",
            "description": "Imports an external .glb (e.g. Mixamo/ReadyPlayerMe/Sketchfab), scales to target height, grounds min_y=0, centers XZ, and downscales textures for 2GB VRAM safety.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "input": { "type": "string" },
                    "output": { "type": "string" },
                    "category": { "type": "string", "enum": ["characters", "envs"], "default": "characters" },
                    "target_height_meters": { "type": "number" },
                    "ground_to_zero": { "type": "boolean", "default": true },
                    "center_xz": { "type": "boolean", "default": true },
                    "max_dim": { "type": "integer", "default": 1024 }
                },
                "required": ["input"]
            }
        },
        {
            "name": "generate_hook_variants",
            "description": "Creates 3 auto-fixed A/B opening hook story variants (close-up flash, POV glitch, dolly shock) under `variants/` for viral retention testing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "out_dir": { "type": "string", "default": "variants" }
                }
            }
        },
        {
            "name": "render_thumbnail",
            "description": "Renders a high-contrast 1080x1920 Shorts poster thumbnail PNG from the peak-tension moment (or custom timestamp). Uses live GPU viewport if connected, else CPU poster fallback.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "output_file": { "type": "string", "default": "previews/thumbnail.png" },
                    "time_secs": { "type": "number" },
                    "headline": { "type": "string" }
                }
            }
        },
        {
            "name": "import_voice",
            "description": "Adds a narration recording to the story: removes only the dead silence at both ends (tempo and pauses stay), times every word with Whisper, corrects the spelling from the script, and turns on one-word captions with BGM ducking. Returns duration, words per minute and every place where the recording differs from the script.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "input": { "type": "string", "description": "Audio file, absolute or relative to the project." },
                    "script": { "type": "string", "description": "The narration text exactly as it should appear in captions." },
                    "emphasis": { "type": "array", "items": { "type": "string" }, "description": "Words to draw in yellow." }
                },
                "required": ["input"]
            }
        },
        {
            "name": "render_video",
            "description": "Renders final 1080x1920 H.264 + auto-ducked BGM + 3D spatial stereo/muffled/reverbed multi-SFX + -14 LUFS loudnorm AAC MP4 via the live FasterMilender GPU window.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "output_file": { "type": "string", "default": "renders/final.mp4" }
                }
            }
        }
    ])
}

async fn try_bridge_post(port: u16, endpoint: &str, body: Value) -> Option<Value> {
    let url = format!("http://127.0.0.1:{port}{endpoint}");
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(if endpoint == "/api/mcp/video" {
            3660
        } else {
            120
        }))
        .build()
        .ok()?;
    let resp = client.post(&url).json(&body).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json::<Value>().await.ok()
}

fn resolve_project_path(project_dir: &Path, rel: &str) -> PathBuf {
    let p = PathBuf::from(rel);
    if p.is_absolute() {
        p
    } else {
        project_dir.join(p)
    }
}

async fn handle_tool_call(
    id: Value,
    name: &str,
    args: &Value,
    project_dir: &Path,
    bridge_port: u16,
) -> Value {
    match name {
        "get_story_schema" => tool_text_result(
            id,
            json!({
                "schema": story_json_schema(),
                "templates": available_templates(),
                "sfx_synth_presets": available_sfx_synth_presets(),
                "camera_presets": [
                    "follow_behind_low",
                    "close_up_tension",
                    "over_the_shoulder",
                    "low_angle_reveal",
                    "first_person_pov",
                    "dolly_zoom_shock",
                    "orbit_dramatic",
                    "custom_spline"
                ],
                "atmosphere_presets": [
                    "cold_night",
                    "warm_noir",
                    "fluorescent_liminal",
                    "moonlit_fog",
                    "emergency_red",
                    "real_day",
                    "real_gold"
                ],
                "expressions": [
                    "neutral",
                    "fear_wide",
                    "suspicious_squint",
                    "shock_gasp",
                    "relief"
                ],
                "weather_events": [
                    "lightning_flash",
                    "power_cut",
                    "emergency_strobe"
                ],
                "particles": ["none", "dust_motes", "rain", "embers"],
                "props": ["flashlight", "phone_glow", "props/<name>.glb"],
                "grips": ["carry", "shoulder", "dig"],
                "motion_blur_modes": ["auto", "all", "off"],
                "animations": [
                    "idle_tense",
                    "walk_cautious",
                    "walk_normal",
                    "run_panic",
                    "look_around",
                    "step_back_shock",
                    "kneel_inspect",
                    "reach_out"
                ]
            }),
            false,
        ),
        "list_project_assets" => {
            let catalog = scan_project_assets(project_dir);
            tool_text_result(id, serde_json::to_value(catalog).unwrap(), false)
        }
        "validate_story" => {
            let story_rel = args
                .get("story_file")
                .and_then(Value::as_str)
                .unwrap_or("story.json");
            let story_path = resolve_project_path(project_dir, story_rel);
            match Story::load(&story_path) {
                Ok(story) => {
                    let report = validate_story(&story, project_dir);
                    tool_text_result(id, serde_json::to_value(report).unwrap(), false)
                }
                Err(e) => tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true),
            }
        }
        "auto_fix_story" => {
            let story_rel = args
                .get("story_file")
                .and_then(Value::as_str)
                .unwrap_or("story.json");
            let story_path = resolve_project_path(project_dir, story_rel);
            match Story::load(&story_path) {
                Ok(mut story) => {
                    let report = auto_fix_story(&mut story, project_dir);
                    if let Err(e) = story.save(&story_path) {
                        return tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true);
                    }
                    tool_text_result(id, serde_json::to_value(report).unwrap(), false)
                }
                Err(e) => tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true),
            }
        }
        "upsert_shot" => {
            let Some(shot_val) = args.get("shot") else {
                return tool_text_result(id, json!({ "ok": false, "error": "Missing required `shot`" }), true);
            };
            let shot: Shot = match serde_json::from_value(shot_val.clone()) {
                Ok(s) => s,
                Err(e) => {
                    return tool_text_result(id, json!({ "ok": false, "error": format!("Invalid Shot JSON: {e}") }), true)
                }
            };
            let story_path = project_dir.join("story.json");
            let mut story = match Story::load(&story_path) {
                Ok(s) => s,
                Err(e) => return tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true),
            };
            if let Some(pos) = story.shots.iter().position(|s| s.id == shot.id) {
                story.shots[pos] = shot;
            } else if let Some(idx) = args.get("index").and_then(Value::as_u64) {
                let i = (idx as usize).min(story.shots.len());
                story.shots.insert(i, shot);
            } else {
                story.shots.push(shot);
            }
            if let Err(e) = story.save(&story_path) {
                return tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true);
            }
            let report = validate_story(&story, project_dir);
            tool_text_result(id, json!({ "ok": true, "doctor": report }), false)
        }
        "delete_shot" => {
            let Some(shot_id) = args.get("shot_id").and_then(Value::as_str) else {
                return tool_text_result(id, json!({ "ok": false, "error": "Missing required `shot_id`" }), true);
            };
            let story_path = project_dir.join("story.json");
            let mut story = match Story::load(&story_path) {
                Ok(s) => s,
                Err(e) => return tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true),
            };
            let before = story.shots.len();
            story.shots.retain(|s| s.id != shot_id);
            if story.shots.len() == before {
                return tool_text_result(id, json!({ "ok": false, "error": format!("Shot '{shot_id}' not found") }), true);
            }
            if let Err(e) = story.save(&story_path) {
                return tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true);
            }
            let report = validate_story(&story, project_dir);
            tool_text_result(id, json!({ "ok": true, "doctor": report }), false)
        }
        "apply_story_template" => {
            let Some(tpl) = args.get("template").and_then(Value::as_str) else {
                return tool_text_result(id, json!({ "ok": false, "error": "Missing required `template`" }), true);
            };
            let story = match story_template(tpl) {
                Ok(s) => s,
                Err(e) => return tool_text_result(id, json!({ "ok": false, "error": e }), true),
            };
            let story_path = project_dir.join("story.json");
            if let Err(e) = story.save(&story_path) {
                return tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true);
            }
            let report = validate_story(&story, project_dir);
            tool_text_result(id, json!({ "ok": true, "template": tpl, "doctor": report }), false)
        }
        "inspect_glb" => {
            let Some(rel) = args.get("path").and_then(Value::as_str) else {
                return tool_text_result(id, json!({ "error": "Missing required `path`" }), true);
            };
            let path = resolve_project_path(project_dir, rel);
            match inspect_glb(&path) {
                Ok(rep) => tool_text_result(id, serde_json::to_value(rep).unwrap(), false),
                Err(e) => tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true),
            }
        }
        "optimize_glb_textures" => {
            let Some(input_rel) = args.get("input").and_then(Value::as_str) else {
                return tool_text_result(id, json!({ "error": "Missing required `input`" }), true);
            };
            let output_rel = args
                .get("output")
                .and_then(Value::as_str)
                .unwrap_or(input_rel);
            let max_dim = args
                .get("max_dim")
                .and_then(Value::as_u64)
                .unwrap_or(1024) as u32;
            let inp = resolve_project_path(project_dir, input_rel);
            let out = resolve_project_path(project_dir, output_rel);
            match optimize_glb_textures(&inp, &out, max_dim) {
                Ok(rep) => tool_text_result(id, serde_json::to_value(rep).unwrap(), false),
                Err(e) => tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true),
            }
        }
        "render_storyboard" => {
            let output_file = args
                .get("output_file")
                .and_then(Value::as_str)
                .unwrap_or("previews/storyboard.png");
            let safe_zones = args
                .get("safe_zones")
                .and_then(Value::as_bool)
                .unwrap_or(true);

            if let Some(gpu_resp) = try_bridge_post(
                bridge_port,
                "/api/mcp/storyboard",
                json!({ "output_file": output_file, "safe_zones": safe_zones }),
            )
            .await
            {
                return tool_text_result(id, gpu_resp, false);
            }

            let story_path = project_dir.join("story.json");
            let out_path = resolve_project_path(project_dir, output_file);
            match Story::load(&story_path) {
                Ok(story) => match render_headless_blocking_storyboard(&story, &out_path, safe_zones) {
                    Ok(saved) => {
                        let exposure = analyze_storyboard_png(&saved, story.shots.len()).ok();
                        tool_text_result(
                            id,
                            json!({
                                "ok": true,
                                "renderer": "headless_blocking_fallback",
                                "note": "Studio GUI viewport not connected; rendered 3-column (START/MID/END) perspective silhouette storyboard with Shorts Safe-Zone overlay.",
                                "output_path": saved.display().to_string(),
                                "safe_zones": safe_zones,
                                "exposure": exposure
                            }),
                            false,
                        )
                    }
                    Err(e) => tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true),
                },
                Err(e) => tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true),
            }
        }
        "analyze_exposure" => {
            let rel = args
                .get("image_path")
                .and_then(Value::as_str)
                .unwrap_or("previews/storyboard.png");
            let img_path = resolve_project_path(project_dir, rel);
            let shot_count = args
                .get("shots")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .or_else(|| Story::load(&project_dir.join("story.json")).ok().map(|s| s.shots.len()))
                .unwrap_or(1);
            match analyze_storyboard_png(&img_path, shot_count) {
                Ok(rep) => tool_text_result(id, serde_json::to_value(rep).unwrap(), false),
                Err(e) => tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true),
            }
        }
        "synthesize_sfx" => {
            let Some(preset) = args.get("preset").and_then(Value::as_str) else {
                return tool_text_result(id, json!({ "ok": false, "error": "Missing required `preset`" }), true);
            };
            let out_rel = args.get("output_file").and_then(Value::as_str);
            let dur = args.get("duration_secs").and_then(Value::as_f64).map(|v| v as f32);
            let intensity = args.get("intensity").and_then(Value::as_f64).unwrap_or(1.0) as f32;
            let pitch = args.get("pitch_scale").and_then(Value::as_f64).unwrap_or(1.0) as f32;
            match synthesize_parametric_sfx(project_dir, preset, out_rel, dur, intensity, pitch) {
                Ok(rep) => tool_text_result(id, serde_json::to_value(rep).unwrap(), false),
                Err(e) => tool_text_result(id, json!({ "ok": false, "error": e }), true),
            }
        }
        "import_and_normalize_glb" => {
            let Some(input_rel) = args.get("input").and_then(Value::as_str) else {
                return tool_text_result(id, json!({ "ok": false, "error": "Missing required `input`" }), true);
            };
            let cat = args.get("category").and_then(Value::as_str).unwrap_or("characters");
            let output_rel = args
                .get("output")
                .and_then(Value::as_str)
                .unwrap_or(input_rel);
            let target_h = args
                .get("target_height_meters")
                .and_then(Value::as_f64)
                .map(|v| v as f32)
                .or(if cat == "characters" { Some(1.75) } else { None });
            let ground = args.get("ground_to_zero").and_then(Value::as_bool).unwrap_or(true);
            let center_xz = args.get("center_xz").and_then(Value::as_bool).unwrap_or(true);
            let max_dim = args.get("max_dim").and_then(Value::as_u64).unwrap_or(1024) as u32;
            let inp = resolve_project_path(project_dir, input_rel);
            let out = resolve_project_path(project_dir, output_rel);
            match normalize_and_optimize_glb(&inp, &out, target_h, ground, center_xz, max_dim) {
                Ok(rep) => tool_text_result(id, serde_json::to_value(rep).unwrap(), false),
                Err(e) => tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true),
            }
        }
        "generate_hook_variants" => {
            let out_dir = args.get("out_dir").and_then(Value::as_str).unwrap_or("variants");
            match Story::load(&project_dir.join("story.json")) {
                Ok(story) => match generate_hook_variants(&story, project_dir, out_dir) {
                    Ok(rep) => tool_text_result(id, serde_json::to_value(rep).unwrap(), false),
                    Err(e) => tool_text_result(id, json!({ "ok": false, "error": e }), true),
                },
                Err(e) => tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true),
            }
        }
        "render_thumbnail" => {
            let output_file = args
                .get("output_file")
                .and_then(Value::as_str)
                .unwrap_or("previews/thumbnail.png");
            let time_secs = args.get("time_secs").and_then(Value::as_f64).map(|v| v as f32);
            let headline = args.get("headline").and_then(Value::as_str);

            if let Some(gpu_resp) = try_bridge_post(
                bridge_port,
                "/api/mcp/thumbnail",
                json!({
                    "output_file": output_file,
                    "time_secs": time_secs,
                    "headline": headline
                }),
            )
            .await
            {
                return tool_text_result(id, gpu_resp, false);
            }

            let out_path = resolve_project_path(project_dir, output_file);
            match Story::load(&project_dir.join("story.json")) {
                Ok(story) => match render_headless_thumbnail(&story, &out_path, time_secs, headline) {
                    Ok(rep) => tool_text_result(id, serde_json::to_value(rep).unwrap(), false),
                    Err(e) => tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true),
                },
                Err(e) => tool_text_result(id, json!({ "ok": false, "error": e.to_string() }), true),
            }
        }
        "import_voice" => {
            let Some(input) = args.get("input").and_then(Value::as_str) else {
                return tool_text_result(id, json!({ "ok": false, "error": "Missing required `input`" }), true);
            };
            let emphasis = args
                .get("emphasis")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default();
            let story_path = project_dir.join("story.json");
            let result = Story::load(&story_path).map_err(|e| e.to_string()).and_then(|mut story| {
                let input = resolve_project_path(project_dir, input);
                let script = args.get("script").and_then(Value::as_str);
                let rep = import_voice(&mut story, project_dir, &input, script, emphasis)?;
                story.save(&story_path).map_err(|e| e.to_string())?;
                Ok(rep)
            });
            match result {
                Ok(rep) => tool_text_result(id, serde_json::to_value(rep).unwrap(), false),
                Err(e) => tool_text_result(id, json!({ "ok": false, "error": e }), true),
            }
        }
        "render_video" => {
            let output_file = args
                .get("output_file")
                .and_then(Value::as_str)
                .unwrap_or("renders/final.mp4");

            if let Some(gpu_resp) = try_bridge_post(
                bridge_port,
                "/api/mcp/video",
                json!({ "output_file": output_file }),
            )
            .await
            {
                return tool_text_result(id, gpu_resp, false);
            }
            tool_text_result(
                id,
                json!({
                    "ok": false,
                    "error": "FasterMilender desktop window is not connected on localhost:17420. Open FasterMilender (or run `fastermilender serve` + open the viewport) to render GPU 1080x1920 MP4."
                }),
                true,
            )
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Unknown tool: {name}") }
        }),
    }
}

/// Runs the MCP JSON-RPC 2.0 stdio server. NEVER writes non-JSON output to stdout!
pub async fn run_mcp_stdio(project_dir: &Path, bridge_port: u16) -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::BufWriter::new(io::stdout());

    for line_res in stdin.lock().lines() {
        let raw_line = line_res?;
        let trimmed = raw_line.trim_end_matches(&['\r', '\n'][..]).trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("[fastermilender-mcp] invalid JSON input: {e}");
                continue;
            }
        };

        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let id_opt = msg.get("id").cloned();

        let Some(id) = id_opt else {
            continue;
        };

        let response = match method {
            "initialize" => {
                let proto = msg
                    .get("params")
                    .and_then(|p| p.get("protocolVersion"))
                    .and_then(Value::as_str)
                    .unwrap_or("2024-11-05");
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": proto,
                        "capabilities": { "tools": {} },
                        "serverInfo": {
                            "name": "fastermilender-mcp",
                            "version": env!("CARGO_PKG_VERSION")
                        }
                    }
                })
            }
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_definitions() }
            }),
            "tools/call" => {
                let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                handle_tool_call(id, name, &args, project_dir, bridge_port).await
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            }),
        };

        write_json_line(&mut stdout, &response)?;
    }

    let _ = DEFAULT_BRIDGE_PORT;
    Ok(())
}
