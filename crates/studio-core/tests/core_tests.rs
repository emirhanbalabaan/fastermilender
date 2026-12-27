use image::{ImageFormat, Rgba, RgbaImage};
use serde_json::{json, Value};
use std::fs;
use std::io::Cursor;
use std::path::Path;
use std::process::Command;
use studio_core::bootstrap::{init_project, sample_story};
use studio_core::doctor::{validate_story, IssueSeverity};
use studio_core::exporter::{
    detect_best_h264_encoder, render_headless_blocking_storyboard, ExportSession, FramePixelFormat,
};
use studio_core::exposure::analyze_storyboard_png;
use studio_core::glb_tools::{inspect_glb, optimize_glb_textures};
use studio_core::schema::{LookTarget, MoveSpec, StageAction};
use tempfile::tempdir;

fn make_glb_with_embedded_png(path: &Path, img_size: u32) {
    // Generate a colorful test PNG embedded inside a valid GLB v2 bufferView
    let mut img = RgbaImage::new(img_size, img_size);
    for (x, y, p) in img.enumerate_pixels_mut() {
        *p = Rgba([(x % 255) as u8, (y % 255) as u8, ((x + y) % 255) as u8, 255]);
    }
    let mut png_bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .unwrap();

    // Minimal triangle geometry (3 vertices)
    let positions: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.5, 1.0, 0.0];
    let mut bin = Vec::new();
    for f in &positions {
        bin.extend_from_slice(&f.to_le_bytes());
    }
    let pos_len = bin.len();
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let img_off = bin.len();
    bin.extend_from_slice(&png_bytes);
    let img_len = png_bytes.len();
    while bin.len() % 4 != 0 {
        bin.push(0);
    }

    let doc = json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "name": "Hips", "mesh": 0 }],
        "meshes": [{
            "primitives": [{
                "attributes": { "POSITION": 0 },
                "material": 0
            }]
        }],
        "materials": [{
            "pbrMetallicRoughness": {
                "baseColorTexture": { "index": 0 }
            }
        }],
        "textures": [{ "source": 0 }],
        "images": [{ "bufferView": 1, "mimeType": "image/png", "name": "oversized_skin" }],
        "accessors": [{
            "bufferView": 0,
            "componentType": 5126,
            "count": 3,
            "type": "VEC3",
            "min": [0.0, 0.0, 0.0],
            "max": [1.0, 1.0, 0.0]
        }],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": pos_len, "target": 34962 },
            { "buffer": 0, "byteOffset": img_off, "byteLength": img_len }
        ],
        "buffers": [{ "byteLength": bin.len() }]
    });

    let mut json_bytes = serde_json::to_vec(&doc).unwrap();
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(&0x4654_6C67u32.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total_len as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    out.extend_from_slice(&bin);
    fs::write(path, out).unwrap();
}

#[test]
fn init_project_and_scene_doctor_pass() {
    let dir = tempdir().unwrap();
    let created = init_project(dir.path(), Some("The Locked Basement")).unwrap();
    assert!(created.contains(&"story.json".to_string()));
    assert!(dir.path().join(".mcp.json").exists());
    assert!(dir.path().join("CLAUDE.md").exists());
    assert!(dir
        .path()
        .join(".claude/skills/fastermilender-director/SKILL.md")
        .exists());

    // Verify v3 sculpted hallway hinge nodes and mocap GLB clips
    let hallway = inspect_glb(&dir.path().join("envs/dim_hallway.glb")).unwrap();
    assert!(hallway.node_names.contains(&"BasementDoorHinge".to_string()));
    assert!(hallway.node_names.contains(&"BasementDoor".to_string()));
    assert!(hallway.node_names.contains(&"DoorHandle".to_string()));

    let mocap = inspect_glb(&dir.path().join("animations/humanoid_mocap.glb")).unwrap();
    assert!(mocap.animations.contains(&"idle_subtle".to_string()));
    assert!(mocap.animations.contains(&"nervous_glance".to_string()));

    let story = studio_core::schema::Story::load(&dir.path().join("story.json")).unwrap();
    let report = validate_story(&story, dir.path());
    assert!(
        report.ok,
        "Sample story failed validation: {:?}",
        report.issues
    );
    assert!(
        report.peak_vram_mb < 200.0,
        "Sample story should use <200 MB VRAM, got {}",
        report.peak_vram_mb
    );

    // Check v3 3-column (START 8%, MID 50%, END 92%) storyboard PNG renders cleanly
    let sb = dir.path().join("previews/storyboard.png");
    render_headless_blocking_storyboard(&story, &sb, true).unwrap();
    let dims = image::image_dimensions(&sb).unwrap();
    let expected_w = 3 * 300 + 4 * 12;
    let rows = story.shots.len() as u32;
    let expected_h = rows * 533 + (rows + 1) * 12;
    assert_eq!(dims, (expected_w, expected_h));

    let exp = analyze_storyboard_png(&sb, story.shots.len()).unwrap();
    assert!(exp.ok, "Sample storyboard failed ExposureDoctor: {:?}", exp.warnings);
}

#[test]
fn scene_doctor_detects_foot_sliding_and_vram_and_framing() {
    let dir = tempdir().unwrap();
    init_project(dir.path(), None).unwrap();
    let mut story = sample_story("Doctor Test");

    // 1. Trigger foot-sliding warning (walking 8m in 1s = 8 m/s)
    story.shots[0].duration = 1.0;
    story.shots[0]
        .actors
        .get_mut("marcus")
        .unwrap()
        .move_path = Some(MoveSpec {
        from: [0.0, 0.0, 0.0],
        to: [0.0, 0.0, 8.0],
        anim: "walk_cautious".to_string(),
        waypoints: Vec::new(),
    });

    // 2. Trigger out-of-frame warning (ultra-tight telephoto fov=12 close-up clips chest below frame)
    story.shots[1].camera.fov = 12.0;
    story.shots[1].camera.offset = Some([0.0, 0.0, -0.5]);
    story.shots[1].actors.get_mut("marcus").unwrap().look_at = Some(LookTarget::Point([0.0, 1.5, 2.0]));

    // 3. Trigger VRAM budget exceeded
    story.vram_budget_mb = 50;

    let report = validate_story(&story, dir.path());
    assert!(!report.ok);
    let codes: Vec<&str> = report.issues.iter().map(|i| i.code.as_str()).collect();
    assert!(codes.contains(&"FOOT_SLIDING_SPEED"), "codes: {codes:?}");
    assert!(codes.contains(&"ACTOR_OUT_OF_FRAME"), "codes: {codes:?}");
    assert!(codes.contains(&"VRAM_BUDGET_EXCEEDED"), "codes: {codes:?}");
    assert!(report
        .issues
        .iter()
        .any(|i| i.severity == IssueSeverity::Error && i.code == "VRAM_BUDGET_EXCEEDED"));
}

#[test]
fn glb_texture_optimizer_downscales_oversized_embedded_png() {
    let dir = tempdir().unwrap();
    let raw_glb = dir.path().join("raw_2k.glb");
    let opt_glb = dir.path().join("opt_512.glb");
    make_glb_with_embedded_png(&raw_glb, 2048);

    let before = inspect_glb(&raw_glb).unwrap();
    assert_eq!(before.textures[0].width, 2048);

    let opt = optimize_glb_textures(&raw_glb, &opt_glb, 512).unwrap();
    assert_eq!(opt.textures_resized, 1);
    assert!(opt.after_vram_mb < opt.before_vram_mb);

    let after = inspect_glb(&opt_glb).unwrap();
    assert_eq!(after.textures[0].width, 512);
    assert_eq!(after.textures[0].height, 512);
}

#[test]
fn ffmpeg_mp4_multi_sfx_pipe_export_end_to_end() {
    let probe = detect_best_h264_encoder();
    assert!(!probe.available_candidates.is_empty(), "FFmpeg encoder required");

    let dir = tempdir().unwrap();
    init_project(dir.path(), Some("FFmpeg Pipe Test")).unwrap();
    let mut story = studio_core::schema::Story::load(&dir.path().join("story.json")).unwrap();
    // Keep test fast: 1 shot of 1.5s = 45 frames @ 30fps at 1080x1920
    story.shots.truncate(1);
    story.shots[0].duration = 1.5;
    story.loop_seamless = true;
    story.master_audio = true;
    if let Some(marcus) = story.shots[0].actors.get_mut("marcus") {
        marcus.move_path = Some(MoveSpec {
            from: [0.0, 0.0, -0.4],
            to: [0.0, 0.0, 1.8],
            anim: "walk_cautious".into(),
            waypoints: vec![[0.35, 0.0, 0.7]],
        });
        marcus.auto_footsteps = Some("wood".into());
    }
    story.shots[0].sfx = vec![
        studio_core::schema::SfxCue {
            at: 0.1,
            file: "sfx/footsteps_wood.wav".into(),
            volume: 0.9,
            spatial_pos: Some([-0.9, 0.0, 1.2]),
            muffled: false,
            reverb: Some("hallway".into()),
        },
        studio_core::schema::SfxCue {
            at: 0.5,
            file: "sfx/lock_click_echo.wav".into(),
            volume: 0.95,
            spatial_pos: Some([0.8, 0.0, 2.2]),
            muffled: true,
            reverb: Some("hallway".into()),
        },
        studio_core::schema::SfxCue {
            at: 0.9,
            file: "sfx/heartbeat_low.wav".into(),
            volume: 0.9,
            spatial_pos: None,
            muffled: false,
            reverb: Some("none".into()),
        },
    ];

    let out_mp4 = dir.path().join("renders/test_short.mp4");
    let mut session = ExportSession::start(
        &story,
        dir.path(),
        &out_mp4,
        FramePixelFormat::Mjpeg,
        Some("libx264"),
    )
    .unwrap();

    // Generate a 1080x1920 frame once and vary per frame cheaply as JPEG
    let mut base = RgbaImage::from_pixel(1080, 1920, Rgba([18, 26, 42, 255]));
    for y in 600..1100 {
        for x in 420..660 {
            base.put_pixel(x, y, Rgba([190, 145, 115, 255]));
        }
    }
    let mut jpg = Vec::new();
    let rgb = image::DynamicImage::ImageRgba8(base).to_rgb8();
    rgb.write_to(&mut Cursor::new(&mut jpg), ImageFormat::Jpeg)
        .unwrap();

    for _ in 0..45 {
        session.write_frame(&jpg).unwrap();
    }
    let final_path = session.finish().unwrap();
    assert!(final_path.exists());

    // Probe real output with ffprobe
    let ffprobe_out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration:stream=codec_type,codec_name,width,height,sample_rate",
            "-of",
            "json",
            final_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        ffprobe_out.status.success(),
        "ffprobe failed: {}",
        String::from_utf8_lossy(&ffprobe_out.stderr)
    );
    let info: Value = serde_json::from_slice(&ffprobe_out.stdout).unwrap();
    let streams = info["streams"].as_array().unwrap();
    let video = streams.iter().find(|s| s["codec_type"] == "video").unwrap();
    let audio = streams.iter().find(|s| s["codec_type"] == "audio").unwrap();

    assert_eq!(video["codec_name"], "h264");
    assert_eq!(video["width"], 1080);
    assert_eq!(video["height"], 1920);
    assert_eq!(audio["codec_name"], "aac");
    assert_eq!(audio["sample_rate"], "44100");

    let dur: f64 = info["format"]["duration"].as_str().unwrap().parse().unwrap();
    assert!(
        (1.35..=1.65).contains(&dur),
        "Expected ~1.50s duration, got {dur:.3}s"
    );
}

#[test]
fn all_six_templates_validate_under_220mb_vram() {
    let dir = tempdir().unwrap();
    init_project(dir.path(), None).unwrap();
    let catalog = studio_core::assets::scan_project_assets(dir.path());
    let templates = studio_core::bootstrap::available_templates();
    assert_eq!(templates.len(), 6);
    assert_eq!(catalog.characters.len(), 3);
    assert_eq!(catalog.environments.len(), 6);
    assert!(catalog.sfx.len() >= 18, "Expected >=18 SFX, got {}", catalog.sfx.len());
    assert!(catalog.audio.len() >= 2);

    for tpl in templates {
        let story = studio_core::bootstrap::story_template(tpl).unwrap();
        let report = validate_story(&story, dir.path());
        assert!(report.ok, "Template '{tpl}' failed: {:?}", report.issues);
        assert!(
            report.issues.is_empty(),
            "Template '{tpl}' had unexpected issues: {:?}",
            report.issues
        );
        assert!(
            report.peak_vram_mb < 220.0,
            "Template '{tpl}' exceeded 220 MB: {}",
            report.peak_vram_mb
        );
    }
}

#[test]
fn glb_normalizer_grounds_scales_and_downscales_external_model() {
    let dir = tempdir().unwrap();
    let raw_glb = dir.path().join("giant_ungrounded.glb");
    let norm_glb = dir.path().join("normalized.glb");

    let mut img = RgbaImage::new(2048, 2048);
    for (x, y, p) in img.enumerate_pixels_mut() {
        *p = Rgba([(x % 255) as u8, (y % 255) as u8, 128, 255]);
    }
    let mut png_bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .unwrap();

    // Ungrounded 175m tall triangle (min_y = -20.0, max_y = 155.0)
    let positions: [f32; 9] = [10.0, -20.0, 5.0, 60.0, -20.0, 5.0, 35.0, 155.0, 5.0];
    let mut bin = Vec::new();
    for f in &positions {
        bin.extend_from_slice(&f.to_le_bytes());
    }
    let pos_len = bin.len();
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let img_off = bin.len();
    bin.extend_from_slice(&png_bytes);
    let img_len = png_bytes.len();
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let doc = json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "name": "Hips", "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "material": 0 }] }],
        "materials": [{ "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } } }],
        "textures": [{ "source": 0 }],
        "images": [{ "bufferView": 1, "mimeType": "image/png", "name": "huge_skin" }],
        "accessors": [{
            "bufferView": 0,
            "componentType": 5126,
            "count": 3,
            "type": "VEC3",
            "min": [10.0, -20.0, 5.0],
            "max": [60.0, 155.0, 5.0]
        }],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": pos_len, "target": 34962 },
            { "buffer": 0, "byteOffset": img_off, "byteLength": img_len }
        ],
        "buffers": [{ "byteLength": bin.len() }]
    });
    let mut json_bytes = serde_json::to_vec(&doc).unwrap();
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(&0x4654_6C67u32.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total_len as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    out.extend_from_slice(&bin);
    fs::write(&raw_glb, out).unwrap();

    let norm_rep =
        studio_core::glb_tools::normalize_and_optimize_glb(&raw_glb, &norm_glb, Some(1.75), true, true, 512)
            .unwrap();
    assert!(norm_rep.textures_resized == 1);

    let after = inspect_glb(&norm_glb).unwrap();
    assert!(
        (after.dimensions_meters[1] - 1.75).abs() < 0.02,
        "Expected height ~1.75m, got {}",
        after.dimensions_meters[1]
    );
    assert!(
        after.bounds_min[1].abs() < 0.02,
        "Expected grounded min_y ~0.0, got {}",
        after.bounds_min[1]
    );
    assert_eq!(after.textures[0].width, 512);
}

#[test]
fn parametric_sfx_synth_hooks_and_thumbnail_work_end_to_end() {
    let dir = tempdir().unwrap();
    init_project(dir.path(), Some("Viral Suite Test")).unwrap();

    for preset in studio_core::audio_sfx::available_sfx_synth_presets() {
        let rep = studio_core::audio_sfx::synthesize_parametric_sfx(
            dir.path(),
            preset,
            None,
            Some(0.8),
            1.0,
            1.0,
        )
        .unwrap();
        let full = std::path::PathBuf::from(&rep.output_path);
        assert!(full.exists(), "Missing synthesized preset {preset} ({})", rep.relative_path);
        assert!(
            fs::metadata(&full).unwrap().len() > 4000,
            "Synthesized WAV too small for {preset}"
        );
    }

    let story = studio_core::schema::Story::load(&dir.path().join("story.json")).unwrap();
    let hooks = studio_core::hooks::generate_hook_variants(&story, dir.path(), "variants").unwrap();
    assert!(hooks.ok, "Hook variants failed: {:?}", hooks.variants);
    assert_eq!(hooks.variants.len(), 3);
    for v in &hooks.variants {
        assert!(dir.path().join(&v.path).exists(), "Missing variant {}", v.path);
    }

    let thumb_path = dir.path().join("previews/thumb.png");
    let thumb_rep = studio_core::exporter::render_headless_thumbnail(
        &story,
        &thumb_path,
        None,
        Some("DON'T OPEN IT"),
    )
    .unwrap();
    assert!(thumb_rep.ok);
    assert!(thumb_path.exists());
    assert_eq!(image::image_dimensions(&thumb_path).unwrap(), (1080, 1920));
}

#[test]
fn scene_doctor_and_autofix_handle_camera_occlusion_and_loop_seam() {
    let dir = tempdir().unwrap();
    init_project(dir.path(), None).unwrap();
    let mut story = studio_core::bootstrap::story_template("locked_basement").unwrap();
    story.loop_seamless = true;
    story.shots[0].transition = Some("fade_black".into());
    story.shots[0].camera.offset = Some([9.0, 0.0, 9.0]);

    let before = validate_story(&story, dir.path());
    let before_codes: Vec<&str> = before.issues.iter().map(|i| i.code.as_str()).collect();
    assert!(
        before_codes.contains(&"CAMERA_OCCLUDED"),
        "Expected CAMERA_OCCLUDED in {before_codes:?}"
    );
    assert!(
        before_codes.contains(&"LOOP_SEAM_MISMATCH"),
        "Expected LOOP_SEAM_MISMATCH in {before_codes:?}"
    );

    let report = studio_core::autofix::auto_fix_story(&mut story, dir.path());
    let after_codes: Vec<&str> = report
        .doctor_after
        .issues
        .iter()
        .map(|i| i.code.as_str())
        .collect();
    assert!(
        !after_codes.contains(&"CAMERA_OCCLUDED"),
        "CAMERA_OCCLUDED persisted after autofix: {after_codes:?}"
    );
    assert!(
        !after_codes.contains(&"LOOP_SEAM_MISMATCH"),
        "LOOP_SEAM_MISMATCH persisted after autofix: {after_codes:?}"
    );
}

#[test]
fn auto_fix_story_repairs_foot_sliding_collision_sfx_and_framing() {
    let dir = tempdir().unwrap();
    init_project(dir.path(), None).unwrap();
    let mut story = studio_core::bootstrap::story_template("midnight_alley").unwrap();

    // Introduce foot sliding, actor collision, out-of-bounds SFX, and tight clipped FOV
    story.shots[0].duration = 1.0;
    story.shots[0].actors.get_mut("elena").unwrap().move_path = Some(MoveSpec {
        from: [0.0, 0.0, 0.0],
        to: [0.0, 0.0, 8.0],
        anim: "walk_cautious".to_string(),
        waypoints: Vec::new(),
    });
    story.shots[0].sfx[0].at = 9.5;
    story.shots[1].actors.get_mut("elena").unwrap().pos = Some([0.1, 0.0, 1.8]);
    story.shots[1].actors.get_mut("stranger").unwrap().move_path = None;
    story.shots[1].actors.get_mut("stranger").unwrap().pos = Some([0.12, 0.0, 1.82]);
    story.shots[1].camera.fov = 12.0;

    let report = studio_core::autofix::auto_fix_story(&mut story, dir.path());
    assert!(!report.fixes_applied.is_empty(), "Expected fixes to be applied");
    assert!(report.doctor_after.ok);
    assert!(
        report.doctor_after.issues.len() < report.doctor_before_issues,
        "Expected fewer issues after autofix: before={}, after={:?}",
        report.doctor_before_issues,
        report.doctor_after.issues
    );
}

#[test]
fn scene_doctor_detects_unknown_stage_node_and_exposure_doctor_flags_dark_shot() {
    let dir = tempdir().unwrap();
    init_project(dir.path(), None).unwrap();
    let mut story = sample_story("Stage & Exposure Test");
    story.shots[0].stage_actions.push(StageAction {
        node: "NonExistentDoor".to_string(),
        rotate_deg: Some(([0.0, 0.0, 0.0], [0.0, -70.0, 0.0])),
        translate: None,
        emissive_pulse: None,
        from: 0.2,
        to: Some(1.4),
        easing: "ease_in_out".to_string(),
    });
    let report = validate_story(&story, dir.path());
    let codes: Vec<&str> = report.issues.iter().map(|i| i.code.as_str()).collect();
    assert!(
        codes.contains(&"UNKNOWN_STAGE_NODE"),
        "Expected UNKNOWN_STAGE_NODE in {codes:?}"
    );

    // Solid dark PNG should trigger underexposed warning
    let dark_path = dir.path().join("previews/dark.png");
    fs::create_dir_all(dark_path.parent().unwrap()).unwrap();
    let dark_img = RgbaImage::from_pixel(948, 557, Rgba([6, 8, 10, 255]));
    dark_img.save(&dark_path).unwrap();
    let dark_exp = analyze_storyboard_png(&dark_path, 1).unwrap();
    assert!(!dark_exp.ok);
    assert_eq!(dark_exp.shots[0].status, "underexposed");

    // Heavy fog_density > 0.35 in headless render should also be flagged as underexposed
    story.shots.truncate(1);
    story.shots[0].atmosphere.fog_density = 0.8;
    let fog_sb = dir.path().join("previews/foggy.png");
    render_headless_blocking_storyboard(&story, &fog_sb, false).unwrap();
    let fog_exp = analyze_storyboard_png(&fog_sb, 1).unwrap();
    assert!(
        !fog_exp.ok,
        "Expected foggy dark shot to trigger ExposureDoctor warning: {:?}",
        fog_exp
    );
}


#[test]
fn voice_track_mixes_over_bgm_and_doctor_checks_it() {
    let dir = tempdir().unwrap();
    init_project(dir.path(), Some("Voice Test")).unwrap();
    let mut story = studio_core::schema::Story::load(&dir.path().join("story.json")).unwrap();
    story.shots.truncate(1);
    story.shots[0].duration = 1.2;
    let voice = |file: &str| studio_core::schema::VoiceTrack {
        file: file.into(),
        volume: 1.0,
        at: 0.2,
        captions: true,
        emphasis: vec![],
        words: vec![studio_core::schema::WordTiming { w: "Hello".into(), s: 0.0, e: 0.4 }],
    };

    story.voice = Some(voice("audio/missing.wav"));
    let codes = |s: &studio_core::schema::Story| -> Vec<String> {
        studio_core::validate_story(s, dir.path()).issues.into_iter().map(|i| i.code).collect()
    };
    assert!(codes(&story).contains(&"MISSING_VOICE_FILE".to_string()));

    // An 8 s pad stands in for a recording that is longer than the story
    story.voice = Some(voice("audio/tense_pulse.wav"));
    assert!(codes(&story).contains(&"VOICE_LONGER_THAN_STORY".to_string()));
    assert!(story.bgm.is_some());

    let mut jpg = Vec::new();
    image::DynamicImage::new_rgb8(1080, 1920)
        .write_to(&mut Cursor::new(&mut jpg), ImageFormat::Jpeg)
        .unwrap();
    let out = dir.path().join("renders/voice.mp4");
    let mut session =
        ExportSession::start(&story, dir.path(), &out, FramePixelFormat::Mjpeg, Some("libx264")).unwrap();
    for _ in 0..36 {
        session.write_frame(&jpg).unwrap();
    }
    assert!(session.finish().unwrap().exists());
}