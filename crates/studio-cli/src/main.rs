mod mcp;

use clap::{Parser, Subcommand};
use serde_json::json;
use std::path::PathBuf;
use studio_core::assets::scan_project_assets;
use studio_core::autofix::auto_fix_story;
use studio_core::bootstrap::{init_project, story_template};
use studio_core::bridge::{run_bridge_server, DEFAULT_BRIDGE_PORT};
use studio_core::doctor::validate_story;
use studio_core::exporter::{detect_best_h264_encoder, render_headless_blocking_storyboard};
use studio_core::glb_tools::{inspect_glb, optimize_glb_textures};
use studio_core::schema::{story_json_schema, Story};

#[derive(Parser)]
#[command(
    name = "fastermilender",
    version,
    about = "Lightweight 3D silent/SFX YouTube Shorts engine & 17-tool Claude Code MCP server (v4)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Initialize a complete FasterMilender v4 project (3 characters, 6 envs, mocap, 20 WAV SFX/BGM, story.json, .mcp.json, skill)
    Init {
        #[arg(default_value = ".")]
        dir: PathBuf,
        #[arg(long)]
        title: Option<String>,
    },
    /// List project characters, environments, external mocap clips, SFX, and BGM
    Assets {
        #[arg(default_value = ".")]
        project: PathBuf,
    },
    /// Run Scene Doctor (frustum, Shorts Safe-Zone, spline foot-sliding, collisions, occlusion, loop seam, 2GB VRAM)
    Check {
        #[arg(default_value = ".")]
        project: PathBuf,
        #[arg(long)]
        story: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Automatically repair foot-sliding, collisions, SFX bounds, framing, occluded cameras, loop seams, and textures
    Autofix {
        #[arg(default_value = ".")]
        project: PathBuf,
    },
    /// Apply a built-in story template ('locked_basement', 'midnight_alley', 'last_elevator', 'abandoned_subway', 'security_room', 'cabin_porch')
    Template {
        name: String,
        #[arg(default_value = ".")]
        project: PathBuf,
    },
    /// Inspect a .glb/.gltf model's dimensions, bones, node names, animations, textures, and VRAM usage
    InspectGlb { path: PathBuf },
    /// Downscale oversized embedded PNG/JPEG textures inside a binary .glb to fit a 2GB VRAM budget
    OptimizeGlb {
        input: PathBuf,
        #[arg(long)]
        output: Option<PathBuf>,
        #[arg(long, default_value_t = 1024)]
        max_dim: u32,
    },
    /// Normalize an external .glb (scale height, ground min_y=0, center XZ) and optimize embedded textures
    NormalizeGlb {
        input: PathBuf,
        #[arg(long)]
        output: Option<PathBuf>,
        #[arg(long)]
        target_height: Option<f32>,
        #[arg(long, default_value_t = true)]
        ground: bool,
        #[arg(long, default_value_t = true)]
        center_xz: bool,
        #[arg(long, default_value_t = 1024)]
        max_dim: u32,
    },
    /// Synthesize a custom horror/thriller WAV SFX using Rust parametric PCM DSP
    SynthesizeSfx {
        preset: String,
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long)]
        out: Option<String>,
        #[arg(long)]
        duration: Option<f32>,
        #[arg(long, default_value_t = 1.0)]
        intensity: f32,
        #[arg(long, default_value_t = 1.0)]
        pitch: f32,
    },
    /// Add a narration recording with word-by-word captions to story.json (needs Python with faster-whisper)
    Voice {
        input: PathBuf,
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// Text file with the narration script; its spelling is used in captions
        #[arg(long)]
        script: Option<PathBuf>,
        /// Comma separated words to draw in yellow
        #[arg(long, value_delimiter = ',')]
        emphasis: Vec<String>,
    },
    /// Generate 3 auto-fixed A/B opening hook story variants under `variants/`
    Hooks {
        #[arg(default_value = ".")]
        project: PathBuf,
        #[arg(long, default_value = "variants")]
        out_dir: String,
    },
    /// Render a peak-tension 1080x1920 Shorts poster thumbnail PNG
    Thumbnail {
        #[arg(default_value = ".")]
        project: PathBuf,
        #[arg(long, default_value = "previews/thumbnail.png")]
        out: PathBuf,
        #[arg(long)]
        time: Option<f32>,
        #[arg(long)]
        headline: Option<String>,
    },
    /// Batch-validate, auto-fix, storyboard, exposure-check, and thumbnail all *.json stories in a directory
    Batch {
        dir: PathBuf,
        #[arg(long, default_value = ".")]
        project: PathBuf,
    },
    /// Probe hardware H.264 encoders (QuickSync, NVENC, AMF, libx264)
    Doctor,
    /// Print the JSON Schema for fastermilender.story.v1
    Schema,
    /// Render a headless CPU blocking storyboard contact sheet PNG with red YouTube Shorts Safe-Zones
    RenderFallback {
        #[arg(default_value = ".")]
        project: PathBuf,
        #[arg(long, default_value = "previews/storyboard.png")]
        out: PathBuf,
        #[arg(long, default_value_t = true)]
        safe_zones: bool,
    },
    /// Run Rec.709 luminance exposure analysis on a storyboard PNG
    CheckExposure {
        image_path: PathBuf,
        #[arg(long, default_value_t = 3)]
        shots: usize,
    },
    /// Start the localhost HTTP/SSE bridge server for browser/Vite/WebView2 preview & export
    Serve {
        #[arg(default_value = ".")]
        project: PathBuf,
        #[arg(long, default_value_t = DEFAULT_BRIDGE_PORT)]
        port: u16,
    },
    /// Run the Claude Code 17-tool MCP JSON-RPC 2.0 server over stdio
    Mcp {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long, default_value_t = DEFAULT_BRIDGE_PORT)]
        bridge_port: u16,
    },
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let res = run(cli).await;
    if let Err(err) = res {
        eprintln!("fastermilender error: {err}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    match cli.command {
        Commands::Init { dir, title } => {
            let created = init_project(&dir, title.as_deref())?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "ok": true,
                    "project_dir": dir.display().to_string(),
                    "created": created
                }))?
            );
        }
        Commands::Assets { project } => {
            let catalog = scan_project_assets(&project);
            println!("{}", serde_json::to_string_pretty(&catalog)?);
        }
        Commands::Check {
            project,
            story,
            json: as_json,
        } => {
            let story_path = story.unwrap_or_else(|| project.join("story.json"));
            let loaded = Story::load(&story_path)?;
            let report = validate_story(&loaded, &project);
            if as_json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "FasterMilender Scene Doctor — '{}' ({}x{} @ {}fps, {:.2}s, peak VRAM {:.1}/{} MB)",
                    report.title,
                    report.resolution[0],
                    report.resolution[1],
                    report.fps,
                    report.total_duration_secs,
                    report.peak_vram_mb,
                    report.vram_budget_mb
                );
                if report.issues.is_empty() {
                    println!("OK: No issues detected.");
                } else {
                    for issue in &report.issues {
                        let shot = issue.shot_id.as_deref().unwrap_or("global");
                        println!(
                            "  [{:?}] {} ({shot}): {}",
                            issue.severity, issue.code, issue.message
                        );
                        if let Some(hint) = &issue.fix_hint {
                            println!("      hint: {hint}");
                        }
                    }
                }
            }
            if !report.ok {
                std::process::exit(2);
            }
        }
        Commands::Autofix { project } => {
            let story_path = project.join("story.json");
            let mut story = Story::load(&story_path)?;
            let report = auto_fix_story(&mut story, &project);
            story.save(&story_path)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Commands::Template { name, project } => {
            let story = story_template(&name)?;
            story.save(&project.join("story.json"))?;
            let report = validate_story(&story, &project);
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "ok": report.ok,
                    "template": name,
                    "doctor": report
                }))?
            );
        }
        Commands::InspectGlb { path } => {
            let report = inspect_glb(&path)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Commands::OptimizeGlb {
            input,
            output,
            max_dim,
        } => {
            let out = output.unwrap_or_else(|| input.clone());
            let rep = optimize_glb_textures(&input, &out, max_dim)?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
        }
        Commands::NormalizeGlb {
            input,
            output,
            target_height,
            ground,
            center_xz,
            max_dim,
        } => {
            let out = output.unwrap_or_else(|| input.clone());
            let rep = studio_core::glb_tools::normalize_and_optimize_glb(
                &input,
                &out,
                target_height,
                ground,
                center_xz,
                max_dim,
            )?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
        }
        Commands::SynthesizeSfx {
            preset,
            project,
            out,
            duration,
            intensity,
            pitch,
        } => {
            let rep = studio_core::audio_sfx::synthesize_parametric_sfx(
                &project,
                &preset,
                out.as_deref(),
                duration,
                intensity,
                pitch,
            )?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
        }
        Commands::Voice { input, project, script, emphasis } => {
            let story_path = project.join("story.json");
            let mut story = Story::load(&story_path)?;
            let script = script.map(std::fs::read_to_string).transpose()?;
            let rep = studio_core::voice::import_voice(&mut story, &project, &input, script.as_deref(), emphasis)?;
            story.save(&story_path)?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
        }
        Commands::Hooks { project, out_dir } => {
            let story = Story::load(&project.join("story.json"))?;
            let rep = studio_core::hooks::generate_hook_variants(&story, &project, &out_dir)?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
        }
        Commands::Thumbnail {
            project,
            out,
            time,
            headline,
        } => {
            let story = Story::load(&project.join("story.json"))?;
            let out_path = if out.is_absolute() {
                out
            } else {
                project.join(out)
            };
            let rep = studio_core::exporter::render_headless_thumbnail(
                &story,
                &out_path,
                time,
                headline.as_deref(),
            )?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
        }
        Commands::Batch { dir, project } => {
            let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)?
                .filter_map(|e| e.ok().map(|x| x.path()))
                .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
                .collect();
            files.sort();
            let mut results = Vec::new();
            for fp in files {
                let stem = fp
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "story".into());
                let mut story = Story::load(&fp)?;
                let fix = auto_fix_story(&mut story, &project);
                let sb_path = project.join("previews").join(format!("batch_{stem}_sb.png"));
                let thumb_path = project.join("previews").join(format!("batch_{stem}_thumb.png"));
                render_headless_blocking_storyboard(&story, &sb_path, true)?;
                let exp = studio_core::exposure::analyze_storyboard_png(&sb_path, story.shots.len())?;
                let thumb = studio_core::exporter::render_headless_thumbnail(&story, &thumb_path, None, None)?;
                results.push(json!({
                    "story": fp.display().to_string(),
                    "doctor_ok": fix.doctor_after.ok,
                    "fixes_applied": fix.fixes_applied.len(),
                    "peak_vram_mb": fix.doctor_after.peak_vram_mb,
                    "storyboard": sb_path.display().to_string(),
                    "exposure_ok": exp.ok,
                    "thumbnail": thumb.output_path,
                }));
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "ok": true,
                    "processed": results.len(),
                    "results": results
                }))?
            );
        }
        Commands::Doctor => {
            let probe = detect_best_h264_encoder();
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "ok": !probe.available_candidates.is_empty(),
                    "ffmpeg_encoder": probe
                }))?
            );
        }
        Commands::Schema => {
            println!("{}", serde_json::to_string_pretty(&story_json_schema())?);
        }
        Commands::RenderFallback {
            project,
            out,
            safe_zones,
        } => {
            let story = Story::load(&project.join("story.json"))?;
            let out_path = if out.is_absolute() {
                out
            } else {
                project.join(out)
            };
            let saved = render_headless_blocking_storyboard(&story, &out_path, safe_zones)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "ok": true,
                    "renderer": "headless_blocking_fallback",
                    "output_path": saved.display().to_string()
                }))?
            );
        }
        Commands::CheckExposure { image_path, shots } => {
            let report = studio_core::exposure::analyze_storyboard_png(&image_path, shots)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            if !report.ok {
                std::process::exit(2);
            }
        }
        Commands::Serve { project, port } => {
            if !project.join("story.json").exists() {
                eprintln!(
                    "[fastermilender] Initializing new project at {} ...",
                    project.display()
                );
                init_project(&project, Some("The Locked Basement"))?;
            }
            eprintln!(
                "[fastermilender] Serving bridge on http://127.0.0.1:{port} for {}",
                project.display()
            );
            run_bridge_server(&project, port).await?;
        }
        Commands::Mcp {
            project,
            bridge_port,
        } => {
            mcp::run_mcp_stdio(&project, bridge_port).await?;
        }
    }
    Ok(())
}
