use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use studio_core::bootstrap::init_project;
use tempfile::tempdir;

#[test]
fn mcp_stdio_server_supports_all_16_tools_cleanly() {
    let dir = tempdir().unwrap();
    init_project(dir.path(), Some("MCP Test Story")).unwrap();

    let bin = env!("CARGO_BIN_EXE_fastermilender");
    let mut child = Command::new(bin)
        .args([
            "mcp",
            "--project",
            dir.path().to_str().unwrap(),
            // Unused port so render_storyboard & render_thumbnail hit deterministic headless fallback cleanly
            "--bridge-port",
            "19999",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fastermilender mcp");

    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    let send_rpc = |stdin: &mut std::process::ChildStdin,
                    reader: &mut BufReader<std::process::ChildStdout>,
                    val: Value|
     -> Value {
        writeln!(stdin, "{}", serde_json::to_string(&val).unwrap()).unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        let n = reader.read_line(&mut line).expect("read json-rpc line");
        assert!(n > 0, "MCP stdout closed prematurely");
        serde_json::from_str::<Value>(line.trim())
            .unwrap_or_else(|e| panic!("Non-JSON output on MCP stdout: {line:?} ({e})"))
    };

    // 1. initialize
    let init = send_rpc(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2024-11-05" }
        }),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "fastermilender-mcp");

    // 2. notifications/initialized (expects NO response!)
    writeln!(
        stdin,
        "{}",
        serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))
        .unwrap()
    )
    .unwrap();
    stdin.flush().unwrap();

    // 3. tools/list -> assert 16 tools
    let list = send_rpc(
        &mut stdin,
        &mut reader,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    );
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 16, "Expected 16 MCP tools, got {}", tools.len());
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for required in [
        "get_story_schema",
        "list_project_assets",
        "validate_story",
        "auto_fix_story",
        "upsert_shot",
        "delete_shot",
        "apply_story_template",
        "inspect_glb",
        "optimize_glb_textures",
        "render_storyboard",
        "analyze_exposure",
        "synthesize_sfx",
        "import_and_normalize_glb",
        "generate_hook_variants",
        "render_thumbnail",
        "render_video",
    ] {
        assert!(names.contains(&required), "Missing MCP tool: {required}");
    }

    // 4. list_project_assets
    let assets_resp = send_rpc(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "list_project_assets", "arguments": {} }
        }),
    );
    assert_eq!(assets_resp["result"]["isError"], false);
    let assets_json: Value =
        serde_json::from_str(assets_resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(assets_json["characters"].as_array().unwrap().len(), 3);
    assert_eq!(assets_json["environments"].as_array().unwrap().len(), 6);
    assert!(assets_json["sfx"].as_array().unwrap().len() >= 18);

    // 5. apply_story_template -> abandoned_subway (seamless loop template)
    let tpl_resp = send_rpc(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "apply_story_template", "arguments": { "template": "abandoned_subway" } }
        }),
    );
    assert_eq!(tpl_resp["result"]["isError"], false);

    // 6. validate_story
    let val_resp = send_rpc(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "validate_story", "arguments": {} }
        }),
    );
    let val_json: Value =
        serde_json::from_str(val_resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(val_json["ok"], true);
    assert!(val_json["peak_vram_mb"].as_f64().unwrap() < 220.0);

    // 7. auto_fix_story
    let fix_resp = send_rpc(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": { "name": "auto_fix_story", "arguments": {} }
        }),
    );
    assert_eq!(fix_resp["result"]["isError"], false);

    // 8. render_storyboard (headless fallback PNG + ExposureDoctor payload)
    let sb_resp = send_rpc(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "render_storyboard",
                "arguments": { "output_file": "previews/mcp_sb.png", "safe_zones": true }
            }
        }),
    );
    let sb_json: Value =
        serde_json::from_str(sb_resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(sb_json["ok"], true);
    assert_eq!(sb_json["renderer"], "headless_blocking_fallback");
    assert!(sb_json["exposure"].is_object());
    assert!(dir.path().join("previews/mcp_sb.png").exists());

    // 9. analyze_exposure
    let exp_resp = send_rpc(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "analyze_exposure",
                "arguments": { "image_path": "previews/mcp_sb.png" }
            }
        }),
    );
    assert_eq!(exp_resp["result"]["isError"], false);
    let exp_json: Value =
        serde_json::from_str(exp_resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(exp_json["ok"], true);
    assert_eq!(exp_json["shots"].as_array().unwrap().len(), 3);

    // 10. synthesize_sfx
    let synth_resp = send_rpc(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "synthesize_sfx",
                "arguments": {
                    "preset": "metal_scrape",
                    "output_file": "sfx/custom_scrape.wav",
                    "duration_secs": 0.6
                }
            }
        }),
    );
    assert_eq!(synth_resp["result"]["isError"], false);
    assert!(dir.path().join("sfx/custom_scrape.wav").exists());

    // 11. import_and_normalize_glb
    let norm_resp = send_rpc(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "import_and_normalize_glb",
                "arguments": {
                    "input": "characters/marcus_humanoid.glb",
                    "output": "characters/marcus_norm.glb",
                    "target_height_meters": 1.80,
                    "max_dim": 512
                }
            }
        }),
    );
    assert_eq!(norm_resp["result"]["isError"], false);
    assert!(dir.path().join("characters/marcus_norm.glb").exists());

    // 12. generate_hook_variants
    let hooks_resp = send_rpc(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "generate_hook_variants",
                "arguments": { "out_dir": "variants" }
            }
        }),
    );
    assert_eq!(hooks_resp["result"]["isError"], false);
    let hooks_json: Value =
        serde_json::from_str(hooks_resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(hooks_json["ok"], true);
    assert_eq!(hooks_json["variants"].as_array().unwrap().len(), 3);

    // 13. render_thumbnail
    let thumb_resp = send_rpc(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "render_thumbnail",
                "arguments": {
                    "output_file": "previews/mcp_thumb.png",
                    "headline": "3:00 AM SUBWAY"
                }
            }
        }),
    );
    assert_eq!(thumb_resp["result"]["isError"], false);
    let thumb_json: Value =
        serde_json::from_str(thumb_resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(thumb_json["ok"], true);
    assert_eq!(thumb_json["renderer"], "headless_poster_fallback");
    assert!(dir.path().join("previews/mcp_thumb.png").exists());

    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success());
}
