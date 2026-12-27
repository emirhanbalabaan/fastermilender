pub mod assets;
pub mod audio_sfx;
pub mod autofix;
pub mod bootstrap;
pub mod bridge;
pub mod doctor;
pub mod exporter;
pub mod exposure;
pub mod glb_tools;
pub mod hooks;
pub mod schema;
pub mod voice;

pub use assets::{scan_project_assets, AudioAssetInfo, GlbAssetInfo, ProjectAssetCatalog};
pub use audio_sfx::{
    available_sfx_synth_presets, generate_auto_footstep_cues, synthesize_parametric_sfx,
    SynthesizedSfxReport,
};
pub use autofix::{auto_fix_story, AutoFixReport};
pub use doctor::{
    actor_path_length, compute_camera_pose_and_fov, sample_actor_tangent, validate_story,
    DoctorIssue, DoctorReport, IssueSeverity, ShotSummary,
};
pub use exporter::{
    find_peak_tension_moment, render_headless_thumbnail, ThumbnailReport,
};
pub use exposure::{analyze_storyboard_png, ExposureReport, ShotExposureMetrics};
pub use glb_tools::{
    generate_character_variant_glb, generate_sample_alley_glb, generate_sample_cabin_porch_glb,
    generate_sample_character_glb, generate_sample_elevator_glb, generate_sample_hallway_glb,
    generate_sample_mocap_glb, generate_sample_security_room_glb, generate_sample_subway_glb,
    inspect_glb, normalize_and_optimize_glb, optimize_glb_textures, GlbReport, NormalizeGlbReport,
    OptimizeReport,
};
pub use hooks::{generate_hook_variants, HookVariantInfo, HookVariantsReport};
pub use schema::{
    story_json_schema, ActorAction, ActorBeat, AtmosphereSpec, AudioTrack, CameraKeyframe,
    CameraSpec, CaptionSpec, CastMember, LookTarget, MotionBlurSpec, MoveSpec, SfxCue, Shot, StageAction, Story,
    VoiceTrack, WeatherEvent, WordTiming,
};
pub use voice::{import_voice, VoiceReport};
