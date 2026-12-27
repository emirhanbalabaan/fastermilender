use schemars::{schema_for, JsonSchema};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use thiserror::Error;

pub const STORY_SCHEMA_ID: &str = "fastermilender.story.v1";

#[derive(Debug, Error)]
pub enum SchemaError {
    #[error("Failed to read story file {0}: {1}")]
    Io(String, #[source] std::io::Error),
    #[error("Failed to parse story JSON: {0}")]
    Json(#[from] serde_json::Error),
}

fn default_schema() -> String {
    STORY_SCHEMA_ID.to_string()
}

fn default_fps() -> u32 {
    30
}

fn default_resolution() -> [u32; 2] {
    [1080, 1920]
}

fn default_vram_budget() -> u32 {
    650
}

fn default_volume() -> f32 {
    0.35
}

fn default_height_meters() -> f32 {
    1.75
}

fn default_fov() -> f32 {
    40.0
}

fn default_atmosphere_preset() -> String {
    "cold_night".to_string()
}

fn default_fog_density() -> f32 {
    0.075
}

fn default_particles() -> String {
    "dust_motes".to_string()
}

fn default_true() -> bool {
    true
}

fn default_caption_style() -> String {
    "english_shorts_bold".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Story {
    #[serde(default = "default_schema")]
    pub schema: String,
    pub title: String,
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default = "default_resolution")]
    pub resolution: [u32; 2],
    #[serde(default = "default_vram_budget")]
    pub vram_budget_mb: u32,
    #[serde(default)]
    pub loop_seamless: bool,
    #[serde(default = "default_true")]
    pub master_audio: bool,
    #[serde(default)]
    pub bgm: Option<AudioTrack>,
    /// Voiceover with word timings. Written by the `import_voice` tool; BGM ducks under it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<VoiceTrack>,
    /// Export motion blur. Unset means "auto" for `real_*` atmospheres and "off" for the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion_blur: Option<MotionBlurSpec>,
    #[serde(default)]
    pub animations: BTreeMap<String, String>,
    pub cast: BTreeMap<String, CastMember>,
    pub shots: Vec<Shot>,
}

impl Story {
    pub fn load(path: &Path) -> Result<Self, SchemaError> {
        let raw = fs::read_to_string(path)
            .map_err(|e| SchemaError::Io(path.display().to_string(), e))?;
        let story: Self = serde_json::from_str(&raw)?;
        Ok(story)
    }

    pub fn save(&self, path: &Path) -> Result<(), SchemaError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| SchemaError::Io(parent.display().to_string(), e))?;
        }
        let json = serde_json::to_string_pretty(self)?;
        fs::write(path, json).map_err(|e| SchemaError::Io(path.display().to_string(), e))?;
        Ok(())
    }

    pub fn total_duration_secs(&self) -> f32 {
        self.shots.iter().map(|s| s.duration.max(0.0)).sum()
    }

    pub fn total_frames(&self) -> u32 {
        ((self.total_duration_secs() * self.fps as f32).round() as u32).max(1)
    }

    pub fn shot_start_time(&self, shot_index: usize) -> f32 {
        self.shots
            .iter()
            .take(shot_index)
            .map(|s| s.duration.max(0.0))
            .sum()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AudioTrack {
    pub file: String,
    #[serde(default = "default_volume")]
    pub volume: f32,
}

fn default_voice_volume() -> f32 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WordTiming {
    pub w: String,
    /// Start in seconds from the beginning of the voice file
    pub s: f32,
    pub e: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VoiceTrack {
    pub file: String,
    #[serde(default = "default_voice_volume")]
    pub volume: f32,
    /// Second of the video at which the voice starts
    #[serde(default)]
    pub at: f32,
    /// Show one big word at a time
    #[serde(default = "default_true")]
    pub captions: bool,
    /// Words drawn in yellow
    #[serde(default)]
    pub emphasis: Vec<String>,
    #[serde(default)]
    pub words: Vec<WordTiming>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MotionBlurSpec {
    /// "auto" (only frames where the camera or an actor moves fast), "all" or "off"
    pub mode: String,
    /// Shot ids that always get full blur, for fast limbs or stage objects "auto" cannot see
    #[serde(default)]
    pub full_shots: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CastMember {
    pub model: String,
    #[serde(default = "default_height_meters")]
    pub height_meters: f32,
    #[serde(default)]
    pub tint: Option<String>,
}

fn default_easing() -> String {
    "ease_in_out".to_string()
}

fn default_weather_duration() -> f32 {
    0.45
}

fn default_weather_intensity() -> f32 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WeatherEvent {
    /// Supported kinds: "lightning_flash", "power_cut", "emergency_strobe"
    pub kind: String,
    pub at: f32,
    #[serde(default = "default_weather_duration")]
    pub duration: f32,
    #[serde(default = "default_weather_intensity")]
    pub intensity: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CameraKeyframe {
    pub at_u: f32,
    pub pos: [f32; 3],
    pub look: [f32; 3],
    #[serde(default)]
    pub fov: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StageAction {
    pub node: String,
    #[serde(default)]
    pub rotate_deg: Option<([f32; 3], [f32; 3])>,
    #[serde(default)]
    pub translate: Option<([f32; 3], [f32; 3])>,
    #[serde(default)]
    pub emissive_pulse: Option<[f32; 2]>,
    #[serde(default)]
    pub from: f32,
    #[serde(default)]
    pub to: Option<f32>,
    /// Supported easings: "ease_in_out", "linear", "ease_out_back", "flicker"
    #[serde(default = "default_easing")]
    pub easing: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Shot {
    pub id: String,
    pub duration: f32,
    #[serde(default)]
    pub environment: Option<String>,
    /// Supported transitions: "cut", "fade_black", "flash_cut", "glitch_cut"
    #[serde(default)]
    pub transition: Option<String>,
    #[serde(default)]
    pub atmosphere: AtmosphereSpec,
    pub camera: CameraSpec,
    pub actors: BTreeMap<String, ActorAction>,
    #[serde(default)]
    pub stage_actions: Vec<StageAction>,
    #[serde(default)]
    pub sfx: Vec<SfxCue>,
    #[serde(default)]
    pub caption: Option<CaptionSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AtmosphereSpec {
    /// Supported presets: "cold_night", "warm_noir", "fluorescent_liminal", "moonlit_fog", "emergency_red",
    /// and the realistic outdoor looks "real_day", "real_gold" (need the matching file in `hdri/`)
    #[serde(default = "default_atmosphere_preset")]
    pub preset: String,
    #[serde(default = "default_fog_density")]
    pub fog_density: f32,
    #[serde(default = "default_true")]
    pub light_beams: bool,
    /// Supported particle overlays: "none", "dust_motes", "rain", "embers"
    #[serde(default = "default_particles")]
    pub particles: String,
    /// Deterministic weather / lighting events ("lightning_flash", "power_cut", "emergency_strobe")
    #[serde(default)]
    pub weather_events: Vec<WeatherEvent>,
}

impl Default for AtmosphereSpec {
    fn default() -> Self {
        Self {
            preset: default_atmosphere_preset(),
            fog_density: default_fog_density(),
            light_beams: true,
            particles: default_particles(),
            weather_events: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CameraSpec {
    /// Supported presets: "follow_behind_low", "close_up_tension", "over_the_shoulder", "low_angle_reveal", "first_person_pov", "dolly_zoom_shock", "orbit_dramatic", "custom_spline"
    pub preset: String,
    pub target: String,
    #[serde(default)]
    pub secondary_target: Option<String>,
    #[serde(default = "default_fov")]
    pub fov: f32,
    #[serde(default)]
    pub shake: f32,
    #[serde(default)]
    pub offset: Option<[f32; 3]>,
    /// Optional start focus target for half-res DepthOfField rack focus
    #[serde(default)]
    pub focus_target: Option<LookTarget>,
    /// Optional end focus target to smoothly pull focus toward over shot duration
    #[serde(default)]
    pub focus_target_end: Option<LookTarget>,
    /// Half-resolution bokeh blur intensity (0.0 disables DoF)
    #[serde(default)]
    pub bokeh: f32,
    /// Optional custom camera spline keyframes overriding preset positioning
    #[serde(default)]
    pub keyframes: Vec<CameraKeyframe>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ActorBeat {
    pub at: f32,
    pub anim: String,
    #[serde(default)]
    pub look_at: Option<LookTarget>,
    /// Facial expression: "neutral", "fear_wide", "suspicious_squint", "shock_gasp", "relief"
    #[serde(default)]
    pub expression: Option<String>,
    /// Optional 2-bone IK hand reach target (actor name, stage node name, or [x, y, z])
    #[serde(default)]
    pub reach_target: Option<LookTarget>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ActorAction {
    #[serde(default)]
    pub pos: Option<[f32; 3]>,
    #[serde(default, rename = "move")]
    pub move_path: Option<MoveSpec>,
    /// Supported animations: "idle_tense", "walk_cautious", "walk_normal", "run_panic", "look_around", "step_back_shock", "kneel_inspect", "reach_out"
    #[serde(default)]
    pub anim: Option<String>,
    /// Supported hand props: "flashlight", "phone_glow", or a prop model such as "props/shovel.glb"
    #[serde(default)]
    pub prop: Option<String>,
    /// How a prop model is held: "carry", "shoulder" or "dig". Unset picks one from the prop's shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grip: Option<String>,
    /// Automatic stride-locked single-footstep SFX: "wood", "wet", "metal"
    #[serde(default)]
    pub auto_footsteps: Option<String>,
    /// Facial expression: "neutral", "fear_wide", "suspicious_squint", "shock_gasp", "relief"
    #[serde(default)]
    pub expression: Option<String>,
    /// Optional 2-bone IK hand reach target (actor name, stage node name, or [x, y, z])
    #[serde(default)]
    pub reach_target: Option<LookTarget>,
    #[serde(default)]
    pub face_towards: Option<LookTarget>,
    #[serde(default)]
    pub look_at: Option<LookTarget>,
    /// Sub-shot timed reaction beats synced to SFX hits
    #[serde(default)]
    pub beats: Vec<ActorBeat>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MoveSpec {
    pub from: [f32; 3],
    pub to: [f32; 3],
    pub anim: String,
    /// Optional intermediate world-space waypoints interpolated via arc-length Catmull-Rom spline
    #[serde(default)]
    pub waypoints: Vec<[f32; 3]>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum LookTarget {
    Point([f32; 3]),
    Actor(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SfxCue {
    pub at: f32,
    pub file: String,
    #[serde(default = "default_sfx_volume")]
    pub volume: f32,
    /// Optional 3D world position for equal-power stereo panning
    #[serde(default)]
    pub spatial_pos: Option<[f32; 3]>,
    /// Apply lowpass filter (620 Hz) for muffled behind-door occlusion
    #[serde(default)]
    pub muffled: bool,
    /// Optional room reverb profile: "hallway", "alley", "elevator", "none"
    #[serde(default)]
    pub reverb: Option<String>,
}

fn default_sfx_volume() -> f32 {
    0.85
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CaptionSpec {
    pub text: String,
    #[serde(default)]
    pub subtext: Option<String>,
    /// Supported styles: "english_shorts_bold", "hook_banner", "minimal_cinema"
    #[serde(default = "default_caption_style")]
    pub style: String,
    #[serde(default = "default_true")]
    pub safe_zone: bool,
    #[serde(default)]
    pub from: Option<f32>,
    #[serde(default)]
    pub to: Option<f32>,
}

pub fn story_json_schema() -> serde_json::Value {
    serde_json::to_value(schema_for!(Story)).expect("Story JSON Schema must serialize")
}
