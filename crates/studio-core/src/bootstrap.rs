use crate::audio_sfx::generate_sample_sfx_pack;
use crate::glb_tools::{
    generate_character_variant_glb, generate_sample_alley_glb, generate_sample_cabin_porch_glb,
    generate_sample_elevator_glb, generate_sample_hallway_glb, generate_sample_mocap_glb,
    generate_sample_security_room_glb, generate_sample_subway_glb,
};
use crate::schema::{
    ActorAction, ActorBeat, AtmosphereSpec, AudioTrack, CameraSpec, CaptionSpec, CastMember,
    LookTarget, MoveSpec, SfxCue, Shot, StageAction, Story, WeatherEvent, STORY_SCHEMA_ID,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum BootstrapError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("GLB generation error: {0}")]
    Glb(#[from] crate::glb_tools::GlbError),
    #[error("Schema error: {0}")]
    Schema(#[from] crate::schema::SchemaError),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

pub fn available_templates() -> &'static [&'static str] {
    &[
        "locked_basement",
        "midnight_alley",
        "last_elevator",
        "abandoned_subway",
        "security_room",
        "cabin_porch",
    ]
}

fn default_cam(
    preset: &str,
    target: &str,
    secondary_target: Option<&str>,
    fov: f32,
    shake: f32,
) -> CameraSpec {
    CameraSpec {
        preset: preset.to_string(),
        target: target.to_string(),
        secondary_target: secondary_target.map(str::to_string),
        fov,
        shake,
        offset: None,
        focus_target: None,
        focus_target_end: None,
        bokeh: 0.0,
        keyframes: vec![],
    }
}

pub fn sample_story(title: &str) -> Story {
    let mut cast = BTreeMap::new();
    cast.insert(
        "marcus".to_string(),
        CastMember {
            model: "characters/marcus_humanoid.glb".to_string(),
            height_meters: 1.78,
            tint: Some("#c28f73".to_string()),
        },
    );

    let mut animations = BTreeMap::new();
    animations.insert("idle_subtle".to_string(), "animations/humanoid_mocap.glb".to_string());

    let mut s1 = BTreeMap::new();
    s1.insert(
        "marcus".to_string(),
        ActorAction {
            pos: None,
            move_path: Some(MoveSpec {
                from: [0.0, 0.0, -2.4],
                to: [0.0, 0.0, 0.9],
                anim: "walk_cautious".to_string(),
                waypoints: vec![[-0.22, 0.0, -0.8]],
            }),
            anim: None,
            prop: Some("flashlight".to_string()),
            grip: None,
            auto_footsteps: Some("wood".to_string()),
            expression: Some("suspicious_squint".to_string()),
            reach_target: None,
            face_towards: None,
            look_at: Some(LookTarget::Point([0.38, 1.02, 2.40])),
            beats: vec![],
        },
    );

    let mut s2 = BTreeMap::new();
    s2.insert(
        "marcus".to_string(),
        ActorAction {
            pos: Some([0.0, 0.0, 1.05]),
            move_path: None,
            anim: Some("look_around".to_string()),
            prop: Some("flashlight".to_string()),
            grip: None,
            auto_footsteps: None,
            expression: Some("suspicious_squint".to_string()),
            reach_target: Some(LookTarget::Actor("DoorHandle".to_string())),
            face_towards: Some(LookTarget::Point([0.0, 1.4, 2.5])),
            look_at: Some(LookTarget::Point([0.42, 1.22, 2.38])),
            beats: vec![ActorBeat {
                at: 1.1,
                anim: "idle_tense".to_string(),
                look_at: Some(LookTarget::Point([0.0, 1.05, 2.48])),
                expression: Some("shock_gasp".to_string()),
                reach_target: None,
            }],
        },
    );

    let mut s3 = BTreeMap::new();
    s3.insert(
        "marcus".to_string(),
        ActorAction {
            pos: None,
            move_path: Some(MoveSpec {
                from: [0.0, 0.0, 1.15],
                to: [0.0, 0.0, 0.45],
                anim: "step_back_shock".to_string(),
                waypoints: vec![],
            }),
            anim: None,
            prop: Some("flashlight".to_string()),
            grip: None,
            auto_footsteps: None,
            expression: Some("fear_wide".to_string()),
            reach_target: None,
            face_towards: Some(LookTarget::Point([0.0, 1.2, 2.5])),
            look_at: Some(LookTarget::Point([0.38, 1.02, 2.40])),
            beats: vec![],
        },
    );

    Story {
        schema: STORY_SCHEMA_ID.to_string(),
        title: title.to_string(),
        fps: 30,
        resolution: [1080, 1920],
        vram_budget_mb: 650,
        loop_seamless: false,
        master_audio: true,
        voice: None,
        motion_blur: None,
        bgm: Some(AudioTrack {
            file: "audio/dark_ambient.wav".to_string(),
            volume: 0.28,
        }),
        animations,
        cast,
        shots: vec![
            Shot {
                id: "shot_1_hallway".to_string(),
                duration: 3.4,
                environment: Some("envs/dim_hallway.glb".to_string()),
                transition: Some("fade_black".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "cold_night".to_string(),
                    fog_density: 0.075,
                    light_beams: true,
                    particles: "dust_motes".to_string(),
                    weather_events: vec![],
                },
                camera: default_cam("follow_behind_low", "marcus", None, 46.0, 0.08),
                actors: s1,
                stage_actions: vec![StageAction {
                    node: "HallwayLamp".to_string(),
                    rotate_deg: None,
                    translate: None,
                    emissive_pulse: Some([0.75, 1.35]),
                    from: 0.0,
                    to: Some(3.4),
                    easing: "flicker".to_string(),
                }],
                sfx: vec![SfxCue {
                    at: 0.05,
                    file: "sfx/flashlight_click.wav".to_string(),
                    volume: 0.78,
                    spatial_pos: Some([0.2, 1.2, -2.0]),
                    muffled: false,
                    reverb: Some("hallway".to_string()),
                }],
                caption: Some(CaptionSpec {
                    text: "3:00 AM.".to_string(),
                    subtext: Some("THE BASEMENT LOCK MOVED.".to_string()),
                    style: "hook_banner".to_string(),
                    safe_zone: true,
                    from: Some(0.1),
                    to: Some(3.2),
                }),
            },
            Shot {
                id: "shot_2_lock_click".to_string(),
                duration: 2.6,
                environment: Some("envs/dim_hallway.glb".to_string()),
                transition: Some("cut".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "warm_noir".to_string(),
                    fog_density: 0.06,
                    light_beams: true,
                    particles: "dust_motes".to_string(),
                    weather_events: vec![],
                },
                camera: CameraSpec {
                    preset: "close_up_tension".to_string(),
                    target: "marcus".to_string(),
                    secondary_target: None,
                    fov: 44.0,
                    shake: 0.12,
                    offset: None,
                    focus_target: Some(LookTarget::Actor("marcus".to_string())),
                    focus_target_end: Some(LookTarget::Actor("DoorHandle".to_string())),
                    bokeh: 1.8,
                    keyframes: vec![],
                },
                actors: s2,
                stage_actions: vec![StageAction {
                    node: "DoorHandle".to_string(),
                    rotate_deg: Some(([0.0, 0.0, 0.0], [0.0, 0.0, -32.0])),
                    translate: None,
                    emissive_pulse: None,
                    from: 0.3,
                    to: Some(0.95),
                    easing: "ease_out_back".to_string(),
                }],
                sfx: vec![
                    SfxCue {
                        at: 0.35,
                        file: "sfx/lock_click_echo.wav".to_string(),
                        volume: 1.0,
                        spatial_pos: Some([0.45, 1.05, 2.42]),
                        muffled: true,
                        reverb: Some("hallway".to_string()),
                    },
                    SfxCue {
                        at: 0.55,
                        file: "sfx/heartbeat_low.wav".to_string(),
                        volume: 0.82,
                        spatial_pos: Some([0.0, 1.4, 1.05]),
                        muffled: false,
                        reverb: Some("none".to_string()),
                    },
                ],
                caption: Some(CaptionSpec {
                    text: "NOBODY ELSE".to_string(),
                    subtext: Some("LIVES IN THIS HOUSE.".to_string()),
                    style: "english_shorts_bold".to_string(),
                    safe_zone: true,
                    from: Some(0.1),
                    to: Some(2.4),
                }),
            },
            Shot {
                id: "shot_3_door_reveal".to_string(),
                duration: 3.0,
                environment: Some("envs/dim_hallway.glb".to_string()),
                transition: Some("flash_cut".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "emergency_red".to_string(),
                    fog_density: 0.09,
                    light_beams: true,
                    particles: "embers".to_string(),
                    weather_events: vec![],
                },
                camera: default_cam("low_angle_reveal", "marcus", None, 48.0, 0.18),
                actors: s3,
                stage_actions: vec![
                    StageAction {
                        node: "BasementDoorHinge".to_string(),
                        rotate_deg: Some(([0.0, 0.0, 0.0], [0.0, -38.0, 0.0])),
                        translate: None,
                        emissive_pulse: None,
                        from: 0.25,
                        to: Some(2.4),
                        easing: "ease_in_out".to_string(),
                    },
                    StageAction {
                        node: "HallwayLamp".to_string(),
                        rotate_deg: None,
                        translate: None,
                        emissive_pulse: Some([0.2, 1.6]),
                        from: 0.0,
                        to: Some(3.0),
                        easing: "flicker".to_string(),
                    },
                ],
                sfx: vec![
                    SfxCue {
                        at: 0.25,
                        file: "sfx/door_creak.wav".to_string(),
                        volume: 0.95,
                        spatial_pos: Some([-0.3, 1.1, 2.48]),
                        muffled: false,
                        reverb: Some("hallway".to_string()),
                    },
                    SfxCue {
                        at: 0.85,
                        file: "sfx/door_slam_heavy.wav".to_string(),
                        volume: 0.95,
                        spatial_pos: Some([0.25, 1.2, 2.85]),
                        muffled: true,
                        reverb: Some("hallway".to_string()),
                    },
                ],
                caption: Some(CaptionSpec {
                    text: "IT UNLOCKED".to_string(),
                    subtext: Some("FROM THE INSIDE.".to_string()),
                    style: "english_shorts_bold".to_string(),
                    safe_zone: true,
                    from: Some(0.15),
                    to: Some(2.85),
                }),
            },
        ],
    }
}

fn template_midnight_alley() -> Story {
    let mut cast = BTreeMap::new();
    cast.insert(
        "elena".to_string(),
        CastMember {
            model: "characters/elena_humanoid.glb".to_string(),
            height_meters: 1.68,
            tint: Some("#cfa38c".to_string()),
        },
    );
    cast.insert(
        "stranger".to_string(),
        CastMember {
            model: "characters/stranger_trench.glb".to_string(),
            height_meters: 1.88,
            tint: Some("#8f7c72".to_string()),
        },
    );

    let mut s1 = BTreeMap::new();
    s1.insert(
        "elena".to_string(),
        ActorAction {
            pos: None,
            move_path: Some(MoveSpec {
                from: [0.0, 0.0, -3.0],
                to: [0.0, 0.0, 0.2],
                anim: "walk_normal".to_string(),
                waypoints: vec![],
            }),
            anim: None,
            prop: Some("phone_glow".to_string()),
            grip: None,
            auto_footsteps: Some("wet".to_string()),
            expression: Some("suspicious_squint".to_string()),
            reach_target: None,
            face_towards: None,
            look_at: Some(LookTarget::Point([0.0, 1.5, 4.0])),
            beats: vec![],
        },
    );
    s1.insert(
        "stranger".to_string(),
        ActorAction {
            pos: Some([0.25, 0.0, 3.6]),
            move_path: None,
            anim: Some("idle_tense".to_string()),
            prop: None,
            grip: None,
            auto_footsteps: None,
            expression: Some("neutral".to_string()),
            reach_target: None,
            face_towards: Some(LookTarget::Actor("elena".to_string())),
            look_at: Some(LookTarget::Actor("elena".to_string())),
            beats: vec![],
        },
    );

    let mut s2 = BTreeMap::new();
    s2.insert(
        "elena".to_string(),
        ActorAction {
            pos: Some([0.0, 0.0, 0.2]),
            move_path: None,
            anim: Some("look_around".to_string()),
            prop: Some("phone_glow".to_string()),
            grip: None,
            auto_footsteps: None,
            expression: Some("fear_wide".to_string()),
            reach_target: None,
            face_towards: Some(LookTarget::Actor("stranger".to_string())),
            look_at: Some(LookTarget::Actor("stranger".to_string())),
            beats: vec![ActorBeat {
                at: 1.2,
                anim: "idle_tense".to_string(),
                look_at: Some(LookTarget::Actor("stranger".to_string())),
                expression: Some("shock_gasp".to_string()),
                reach_target: None,
            }],
        },
    );
    s2.insert(
        "stranger".to_string(),
        ActorAction {
            pos: None,
            move_path: Some(MoveSpec {
                from: [0.2, 0.0, 3.5],
                to: [0.1, 0.0, 1.8],
                anim: "walk_cautious".to_string(),
                waypoints: vec![],
            }),
            anim: None,
            prop: None,
            grip: None,
            auto_footsteps: Some("wet".to_string()),
            expression: None,
            reach_target: None,
            face_towards: Some(LookTarget::Actor("elena".to_string())),
            look_at: Some(LookTarget::Actor("elena".to_string())),
            beats: vec![],
        },
    );

    let mut s3 = BTreeMap::new();
    s3.insert(
        "elena".to_string(),
        ActorAction {
            pos: None,
            move_path: Some(MoveSpec {
                from: [0.0, 0.0, 0.2],
                to: [-0.2, 0.0, -2.5],
                anim: "run_panic".to_string(),
                waypoints: vec![],
            }),
            anim: None,
            prop: Some("phone_glow".to_string()),
            grip: None,
            auto_footsteps: Some("wet".to_string()),
            expression: Some("fear_wide".to_string()),
            reach_target: None,
            face_towards: None,
            look_at: None,
            beats: vec![],
        },
    );
    s3.insert(
        "stranger".to_string(),
        ActorAction {
            pos: Some([0.1, 0.0, 1.8]),
            move_path: None,
            anim: Some("reach_out".to_string()),
            prop: None,
            grip: None,
            auto_footsteps: None,
            expression: None,
            reach_target: None,
            face_towards: Some(LookTarget::Actor("elena".to_string())),
            look_at: Some(LookTarget::Actor("elena".to_string())),
            beats: vec![],
        },
    );

    Story {
        schema: STORY_SCHEMA_ID.to_string(),
        title: "Midnight Alley".to_string(),
        fps: 30,
        resolution: [1080, 1920],
        vram_budget_mb: 650,
        loop_seamless: false,
        master_audio: true,
        voice: None,
        motion_blur: None,
        bgm: Some(AudioTrack {
            file: "audio/tense_pulse.wav".to_string(),
            volume: 0.25,
        }),
        animations: BTreeMap::new(),
        cast,
        shots: vec![
            Shot {
                id: "alley_1_approach".to_string(),
                duration: 3.0,
                environment: Some("envs/wet_alley_lamp.glb".to_string()),
                transition: Some("fade_black".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "moonlit_fog".to_string(),
                    fog_density: 0.07,
                    light_beams: true,
                    particles: "rain".to_string(),
                    weather_events: vec![],
                },
                camera: default_cam("follow_behind_low", "elena", None, 48.0, 0.08),
                actors: s1,
                stage_actions: vec![StageAction {
                    node: "StreetLamp".to_string(),
                    rotate_deg: None,
                    translate: None,
                    emissive_pulse: Some([0.65, 1.25]),
                    from: 0.0,
                    to: Some(3.0),
                    easing: "flicker".to_string(),
                }],
                sfx: vec![SfxCue {
                    at: 0.0,
                    file: "sfx/rain_loop.wav".to_string(),
                    volume: 0.55,
                    spatial_pos: None,
                    muffled: false,
                    reverb: Some("alley".to_string()),
                }],
                caption: Some(CaptionSpec {
                    text: "SHORTCUT HOME.".to_string(),
                    subtext: Some("BIGGEST MISTAKE.".to_string()),
                    style: "hook_banner".to_string(),
                    safe_zone: true,
                    from: Some(0.1),
                    to: Some(2.8),
                }),
            },
            Shot {
                id: "alley_2_spotted".to_string(),
                duration: 2.8,
                environment: Some("envs/wet_alley_lamp.glb".to_string()),
                transition: Some("flash_cut".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "warm_noir".to_string(),
                    fog_density: 0.065,
                    light_beams: true,
                    particles: "rain".to_string(),
                    weather_events: vec![WeatherEvent {
                        kind: "lightning_flash".to_string(),
                        at: 0.15,
                        duration: 0.45,
                        intensity: 1.15,
                    }],
                },
                camera: default_cam("over_the_shoulder", "stranger", Some("elena"), 46.0, 0.12),
                actors: s2,
                stage_actions: vec![StageAction {
                    node: "StreetLamp".to_string(),
                    rotate_deg: None,
                    translate: None,
                    emissive_pulse: Some([0.35, 1.5]),
                    from: 0.2,
                    to: Some(2.8),
                    easing: "flicker".to_string(),
                }],
                sfx: vec![
                    SfxCue {
                        at: 0.0,
                        file: "sfx/rain_loop.wav".to_string(),
                        volume: 0.5,
                        spatial_pos: None,
                        muffled: false,
                        reverb: Some("alley".to_string()),
                    },
                    SfxCue {
                        at: 0.25,
                        file: "sfx/distant_thunder.wav".to_string(),
                        volume: 0.9,
                        spatial_pos: Some([-1.8, 3.8, 4.5]),
                        muffled: false,
                        reverb: Some("alley".to_string()),
                    },
                ],
                caption: Some(CaptionSpec {
                    text: "HE STOPPED".to_string(),
                    subtext: Some("UNDER THE ONLY LAMP.".to_string()),
                    style: "english_shorts_bold".to_string(),
                    safe_zone: true,
                    from: Some(0.1),
                    to: Some(2.6),
                }),
            },
            Shot {
                id: "alley_3_run".to_string(),
                duration: 1.2,
                environment: Some("envs/wet_alley_lamp.glb".to_string()),
                transition: Some("glitch_cut".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "emergency_red".to_string(),
                    fog_density: 0.08,
                    light_beams: true,
                    particles: "rain".to_string(),
                    weather_events: vec![],
                },
                camera: default_cam("dolly_zoom_shock", "stranger", None, 46.0, 0.22),
                actors: s3,
                stage_actions: vec![],
                sfx: vec![
                    SfxCue {
                        at: 0.0,
                        file: "sfx/suspense_riser.wav".to_string(),
                        volume: 0.85,
                        spatial_pos: None,
                        muffled: false,
                        reverb: Some("none".to_string()),
                    },
                    SfxCue {
                        at: 0.8,
                        file: "sfx/bass_impact_hit.wav".to_string(),
                        volume: 1.0,
                        spatial_pos: None,
                        muffled: false,
                        reverb: Some("none".to_string()),
                    },
                ],
                caption: Some(CaptionSpec {
                    text: "DON'T LOOK BACK.".to_string(),
                    subtext: None,
                    style: "english_shorts_bold".to_string(),
                    safe_zone: true,
                    from: Some(0.1),
                    to: Some(1.15),
                }),
            },
        ],
    }
}

fn template_last_elevator() -> Story {
    let mut cast = BTreeMap::new();
    cast.insert(
        "marcus".to_string(),
        CastMember {
            model: "characters/marcus_humanoid.glb".to_string(),
            height_meters: 1.78,
            tint: Some("#c28f73".to_string()),
        },
    );
    cast.insert(
        "stranger".to_string(),
        CastMember {
            model: "characters/stranger_trench.glb".to_string(),
            height_meters: 1.88,
            tint: Some("#908078".to_string()),
        },
    );

    let mut s1 = BTreeMap::new();
    s1.insert(
        "marcus".to_string(),
        ActorAction {
            pos: Some([0.0, 0.0, -0.55]),
            move_path: None,
            anim: Some("idle_tense".to_string()),
            prop: Some("phone_glow".to_string()),
            grip: None,
            auto_footsteps: None,
            expression: Some("suspicious_squint".to_string()),
            reach_target: None,
            face_towards: Some(LookTarget::Point([0.0, 1.3, 1.5])),
            look_at: Some(LookTarget::Point([0.0, 1.3, 1.5])),
            beats: vec![],
        },
    );

    let mut s2 = BTreeMap::new();
    s2.insert(
        "marcus".to_string(),
        ActorAction {
            pos: Some([-0.38, 0.0, -0.5]),
            move_path: None,
            anim: Some("look_around".to_string()),
            prop: Some("phone_glow".to_string()),
            grip: None,
            auto_footsteps: None,
            expression: Some("fear_wide".to_string()),
            reach_target: None,
            face_towards: Some(LookTarget::Point([0.35, 1.5, 0.5])),
            look_at: Some(LookTarget::Actor("stranger".to_string())),
            beats: vec![],
        },
    );
    s2.insert(
        "stranger".to_string(),
        ActorAction {
            pos: Some([0.45, 0.0, 0.35]),
            move_path: None,
            anim: Some("idle_tense".to_string()),
            prop: None,
            grip: None,
            auto_footsteps: None,
            expression: None,
            reach_target: None,
            face_towards: Some(LookTarget::Actor("marcus".to_string())),
            look_at: Some(LookTarget::Actor("marcus".to_string())),
            beats: vec![],
        },
    );

    let mut s3 = BTreeMap::new();
    s3.insert(
        "stranger".to_string(),
        ActorAction {
            pos: Some([0.0, 0.0, 0.15]),
            move_path: None,
            anim: Some("reach_out".to_string()),
            prop: None,
            grip: None,
            auto_footsteps: None,
            expression: Some("shock_gasp".to_string()),
            reach_target: None,
            face_towards: Some(LookTarget::Point([0.0, 1.2, -1.0])),
            look_at: Some(LookTarget::Point([0.0, 1.5, -1.0])),
            beats: vec![],
        },
    );

    Story {
        schema: STORY_SCHEMA_ID.to_string(),
        title: "Last Elevator".to_string(),
        fps: 30,
        resolution: [1080, 1920],
        vram_budget_mb: 650,
        loop_seamless: false,
        master_audio: true,
        voice: None,
        motion_blur: None,
        bgm: Some(AudioTrack {
            file: "audio/dark_ambient.wav".to_string(),
            volume: 0.3,
        }),
        animations: BTreeMap::new(),
        cast,
        shots: vec![
            Shot {
                id: "elev_1_pov".to_string(),
                duration: 2.5,
                environment: Some("envs/elevator_cabin.glb".to_string()),
                transition: Some("fade_black".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "fluorescent_liminal".to_string(),
                    fog_density: 0.055,
                    light_beams: true,
                    particles: "dust_motes".to_string(),
                    weather_events: vec![],
                },
                camera: default_cam("first_person_pov", "marcus", None, 54.0, 0.1),
                actors: s1,
                stage_actions: vec![
                    StageAction {
                        node: "DoorLeft".to_string(),
                        rotate_deg: None,
                        translate: Some(([0.0, 0.0, 0.0], [-0.28, 0.0, 0.0])),
                        emissive_pulse: None,
                        from: 0.3,
                        to: Some(1.6),
                        easing: "ease_in_out".to_string(),
                    },
                    StageAction {
                        node: "DoorRight".to_string(),
                        rotate_deg: None,
                        translate: Some(([0.0, 0.0, 0.0], [0.28, 0.0, 0.0])),
                        emissive_pulse: None,
                        from: 0.3,
                        to: Some(1.6),
                        easing: "ease_in_out".to_string(),
                    },
                ],
                sfx: vec![SfxCue {
                    at: 0.3,
                    file: "sfx/elevator_ding_glitch.wav".to_string(),
                    volume: 0.9,
                    spatial_pos: Some([0.0, 2.2, 1.35]),
                    muffled: false,
                    reverb: Some("elevator".to_string()),
                }],
                caption: Some(CaptionSpec {
                    text: "FLOOR -1.".to_string(),
                    subtext: Some("THE BUTTON WASN'T PRESSED.".to_string()),
                    style: "hook_banner".to_string(),
                    safe_zone: true,
                    from: Some(0.1),
                    to: Some(2.3),
                }),
            },
            Shot {
                id: "elev_2_tension".to_string(),
                duration: 2.6,
                environment: Some("envs/elevator_cabin.glb".to_string()),
                transition: Some("glitch_cut".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "emergency_red".to_string(),
                    fog_density: 0.06,
                    light_beams: true,
                    particles: "embers".to_string(),
                    weather_events: vec![WeatherEvent {
                        kind: "emergency_strobe".to_string(),
                        at: 0.2,
                        duration: 2.2,
                        intensity: 0.9,
                    }],
                },
                camera: default_cam("first_person_pov", "marcus", None, 54.0, 0.14),
                actors: s2,
                stage_actions: vec![StageAction {
                    node: "EmergencyStrip".to_string(),
                    rotate_deg: None,
                    translate: None,
                    emissive_pulse: Some([0.2, 1.9]),
                    from: 0.0,
                    to: Some(2.6),
                    easing: "flicker".to_string(),
                }],
                sfx: vec![SfxCue {
                    at: 0.2,
                    file: "sfx/heartbeat_low.wav".to_string(),
                    volume: 0.95,
                    spatial_pos: Some([-0.38, 1.3, -0.5]),
                    muffled: false,
                    reverb: Some("none".to_string()),
                }],
                caption: Some(CaptionSpec {
                    text: "I GOT ON".to_string(),
                    subtext: Some("COMPLETELY ALONE.".to_string()),
                    style: "english_shorts_bold".to_string(),
                    safe_zone: true,
                    from: Some(0.1),
                    to: Some(2.4),
                }),
            },
            Shot {
                id: "elev_3_blackout".to_string(),
                duration: 2.4,
                environment: Some("envs/elevator_cabin.glb".to_string()),
                transition: Some("flash_cut".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "emergency_red".to_string(),
                    fog_density: 0.085,
                    light_beams: true,
                    particles: "embers".to_string(),
                    weather_events: vec![],
                },
                camera: default_cam("first_person_pov", "stranger", None, 56.0, 0.22),
                actors: s3,
                stage_actions: vec![
                    StageAction {
                        node: "DoorLeft".to_string(),
                        rotate_deg: None,
                        translate: Some(([-0.28, 0.0, 0.0], [0.22, 0.0, 0.0])),
                        emissive_pulse: None,
                        from: 1.0,
                        to: Some(1.6),
                        easing: "ease_in_out".to_string(),
                    },
                    StageAction {
                        node: "DoorRight".to_string(),
                        rotate_deg: None,
                        translate: Some(([0.28, 0.0, 0.0], [-0.22, 0.0, 0.0])),
                        emissive_pulse: None,
                        from: 1.0,
                        to: Some(1.6),
                        easing: "ease_in_out".to_string(),
                    },
                ],
                sfx: vec![
                    SfxCue {
                        at: 0.1,
                        file: "sfx/suspense_riser.wav".to_string(),
                        volume: 0.85,
                        spatial_pos: None,
                        muffled: false,
                        reverb: Some("elevator".to_string()),
                    },
                    SfxCue {
                        at: 1.5,
                        file: "sfx/bass_impact_hit.wav".to_string(),
                        volume: 1.0,
                        spatial_pos: Some([0.0, 1.2, 1.36]),
                        muffled: true,
                        reverb: Some("elevator".to_string()),
                    },
                ],
                caption: Some(CaptionSpec {
                    text: "DOORS CLOSING.".to_string(),
                    subtext: None,
                    style: "english_shorts_bold".to_string(),
                    safe_zone: true,
                    from: Some(0.1),
                    to: Some(2.2),
                }),
            },
        ],
    }
}

fn template_abandoned_subway() -> Story {
    let mut cast = BTreeMap::new();
    cast.insert(
        "marcus".to_string(),
        CastMember {
            model: "characters/marcus_humanoid.glb".to_string(),
            height_meters: 1.78,
            tint: Some("#c28f73".to_string()),
        },
    );

    let mut s1 = BTreeMap::new();
    s1.insert(
        "marcus".to_string(),
        ActorAction {
            pos: None,
            move_path: Some(MoveSpec {
                from: [0.0, 0.0, -2.5],
                to: [0.0, 0.0, 0.4],
                anim: "walk_cautious".to_string(),
                waypoints: vec![],
            }),
            anim: None,
            prop: Some("flashlight".to_string()),
            grip: None,
            auto_footsteps: Some("metal".to_string()),
            expression: Some("suspicious_squint".to_string()),
            reach_target: None,
            face_towards: None,
            look_at: Some(LookTarget::Point([1.4, 1.35, 5.8])),
            beats: vec![],
        },
    );

    let mut s2 = BTreeMap::new();
    s2.insert(
        "marcus".to_string(),
        ActorAction {
            pos: None,
            move_path: Some(MoveSpec {
                from: [0.0, 0.0, 0.4],
                to: [0.35, 0.0, 2.5],
                anim: "walk_normal".to_string(),
                waypoints: vec![[-0.3, 0.0, 1.4]],
            }),
            anim: None,
            prop: Some("flashlight".to_string()),
            grip: None,
            auto_footsteps: Some("metal".to_string()),
            expression: Some("fear_wide".to_string()),
            reach_target: None,
            face_towards: None,
            look_at: Some(LookTarget::Point([1.4, 1.35, 5.8])),
            beats: vec![ActorBeat {
                at: 1.2,
                anim: "look_around".to_string(),
                look_at: Some(LookTarget::Point([1.4, 1.35, 5.8])),
                expression: Some("shock_gasp".to_string()),
                reach_target: None,
            }],
        },
    );

    let mut s3 = BTreeMap::new();
    s3.insert(
        "marcus".to_string(),
        ActorAction {
            pos: Some([0.0, 0.0, -2.5]),
            move_path: None,
            anim: Some("idle_tense".to_string()),
            prop: Some("flashlight".to_string()),
            grip: None,
            auto_footsteps: None,
            expression: Some("fear_wide".to_string()),
            reach_target: None,
            face_towards: Some(LookTarget::Point([0.0, 1.2, 1.0])),
            look_at: Some(LookTarget::Point([1.4, 1.35, 5.8])),
            beats: vec![],
        },
    );

    Story {
        schema: STORY_SCHEMA_ID.to_string(),
        title: "Last Train Loop".to_string(),
        fps: 30,
        resolution: [1080, 1920],
        vram_budget_mb: 650,
        loop_seamless: true,
        master_audio: true,
        voice: None,
        motion_blur: None,
        bgm: Some(AudioTrack {
            file: "audio/tense_pulse.wav".to_string(),
            volume: 0.24,
        }),
        animations: BTreeMap::new(),
        cast,
        shots: vec![
            Shot {
                id: "sub_1_platform".to_string(),
                duration: 2.8,
                environment: Some("envs/abandoned_subway.glb".to_string()),
                transition: Some("cut".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "fluorescent_liminal".to_string(),
                    fog_density: 0.055,
                    light_beams: true,
                    particles: "dust_motes".to_string(),
                    weather_events: vec![],
                },
                camera: default_cam("follow_behind_low", "marcus", None, 48.0, 0.08),
                actors: s1,
                stage_actions: vec![StageAction {
                    node: "SubwaySign".to_string(),
                    rotate_deg: None,
                    translate: None,
                    emissive_pulse: Some([0.4, 1.5]),
                    from: 0.0,
                    to: Some(2.8),
                    easing: "flicker".to_string(),
                }],
                sfx: vec![SfxCue {
                    at: 0.1,
                    file: "sfx/clock_ticking.wav".to_string(),
                    volume: 0.78,
                    spatial_pos: Some([0.0, 2.8, 2.6]),
                    muffled: false,
                    reverb: Some("hallway".to_string()),
                }],
                caption: Some(CaptionSpec {
                    text: "PLATFORM 4.".to_string(),
                    subtext: Some("CLOSED SINCE 2009.".to_string()),
                    style: "hook_banner".to_string(),
                    safe_zone: true,
                    from: Some(0.1),
                    to: Some(2.6),
                }),
            },
            Shot {
                id: "sub_2_headlight".to_string(),
                duration: 2.6,
                environment: Some("envs/abandoned_subway.glb".to_string()),
                transition: Some("glitch_cut".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "cold_night".to_string(),
                    fog_density: 0.065,
                    light_beams: true,
                    particles: "embers".to_string(),
                    weather_events: vec![WeatherEvent {
                        kind: "power_cut".to_string(),
                        at: 1.3,
                        duration: 0.9,
                        intensity: 1.0,
                    }],
                },
                camera: default_cam("close_up_tension", "marcus", None, 48.0, 0.14),
                actors: s2,
                stage_actions: vec![StageAction {
                    node: "TrainHeadlight".to_string(),
                    rotate_deg: None,
                    translate: Some(([0.0, 0.0, 0.0], [0.0, 0.0, -3.2])),
                    emissive_pulse: Some([0.5, 2.2]),
                    from: 0.2,
                    to: Some(2.4),
                    easing: "ease_in_out".to_string(),
                }],
                sfx: vec![SfxCue {
                    at: 1.3,
                    file: "sfx/sub_drop.wav".to_string(),
                    volume: 0.96,
                    spatial_pos: Some([1.4, 1.3, 4.0]),
                    muffled: false,
                    reverb: Some("hallway".to_string()),
                }],
                caption: Some(CaptionSpec {
                    text: "THEN I HEARD".to_string(),
                    subtext: Some("THE HEADLIGHT HUM.".to_string()),
                    style: "english_shorts_bold".to_string(),
                    safe_zone: true,
                    from: Some(0.1),
                    to: Some(2.4),
                }),
            },
            Shot {
                id: "sub_3_loop_reset".to_string(),
                duration: 2.0,
                environment: Some("envs/abandoned_subway.glb".to_string()),
                transition: Some("flash_cut".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "fluorescent_liminal".to_string(),
                    fog_density: 0.055,
                    light_beams: true,
                    particles: "dust_motes".to_string(),
                    weather_events: vec![],
                },
                camera: default_cam("follow_behind_low", "marcus", None, 48.0, 0.08),
                actors: s3,
                stage_actions: vec![],
                sfx: vec![SfxCue {
                    at: 0.15,
                    file: "sfx/heavy_breathing.wav".to_string(),
                    volume: 0.85,
                    spatial_pos: Some([0.0, 1.5, -2.5]),
                    muffled: false,
                    reverb: Some("hallway".to_string()),
                }],
                caption: Some(CaptionSpec {
                    text: "BACK AT START.".to_string(),
                    subtext: None,
                    style: "english_shorts_bold".to_string(),
                    safe_zone: true,
                    from: Some(0.1),
                    to: Some(1.8),
                }),
            },
        ],
    }
}

fn template_security_room() -> Story {
    let mut cast = BTreeMap::new();
    cast.insert(
        "elena".to_string(),
        CastMember {
            model: "characters/elena_humanoid.glb".to_string(),
            height_meters: 1.68,
            tint: Some("#cfa38c".to_string()),
        },
    );

    let mut s1 = BTreeMap::new();
    s1.insert(
        "elena".to_string(),
        ActorAction {
            pos: Some([0.0, 0.0, 0.2]),
            move_path: None,
            anim: Some("look_around".to_string()),
            prop: Some("phone_glow".to_string()),
            grip: None,
            auto_footsteps: None,
            expression: Some("suspicious_squint".to_string()),
            reach_target: Some(LookTarget::Actor("MonitorCenter".to_string())),
            face_towards: Some(LookTarget::Point([0.0, 1.2, 2.2])),
            look_at: Some(LookTarget::Actor("MonitorCenter".to_string())),
            beats: vec![ActorBeat {
                at: 1.4,
                anim: "idle_tense".to_string(),
                look_at: Some(LookTarget::Actor("SecurityDoorHinge".to_string())),
                expression: Some("shock_gasp".to_string()),
                reach_target: None,
            }],
        },
    );

    let mut s2 = BTreeMap::new();
    s2.insert(
        "elena".to_string(),
        ActorAction {
            pos: Some([0.0, 0.0, -0.2]),
            move_path: None,
            anim: Some("step_back_shock".to_string()),
            prop: Some("phone_glow".to_string()),
            grip: None,
            auto_footsteps: None,
            expression: Some("fear_wide".to_string()),
            reach_target: None,
            face_towards: Some(LookTarget::Point([-1.75, 1.1, 0.8])),
            look_at: Some(LookTarget::Actor("SecurityDoorHinge".to_string())),
            beats: vec![],
        },
    );

    Story {
        schema: STORY_SCHEMA_ID.to_string(),
        title: "Camera 03".to_string(),
        fps: 30,
        resolution: [1080, 1920],
        vram_budget_mb: 650,
        loop_seamless: false,
        master_audio: true,
        voice: None,
        motion_blur: None,
        bgm: Some(AudioTrack {
            file: "audio/dark_ambient.wav".to_string(),
            volume: 0.28,
        }),
        animations: BTreeMap::new(),
        cast,
        shots: vec![
            Shot {
                id: "sec_1_monitors".to_string(),
                duration: 3.0,
                environment: Some("envs/security_room.glb".to_string()),
                transition: Some("fade_black".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "cold_night".to_string(),
                    fog_density: 0.055,
                    light_beams: true,
                    particles: "dust_motes".to_string(),
                    weather_events: vec![WeatherEvent {
                        kind: "power_cut".to_string(),
                        at: 1.8,
                        duration: 0.9,
                        intensity: 1.0,
                    }],
                },
                camera: CameraSpec {
                    preset: "first_person_pov".to_string(),
                    target: "elena".to_string(),
                    secondary_target: None,
                    fov: 54.0,
                    shake: 0.1,
                    offset: None,
                    focus_target: Some(LookTarget::Actor("MonitorCenter".to_string())),
                    focus_target_end: None,
                    bokeh: 1.5,
                    keyframes: vec![],
                },
                actors: s1,
                stage_actions: vec![StageAction {
                    node: "MonitorCenter".to_string(),
                    rotate_deg: None,
                    translate: None,
                    emissive_pulse: Some([0.2, 2.0]),
                    from: 0.0,
                    to: Some(3.0),
                    easing: "flicker".to_string(),
                }],
                sfx: vec![SfxCue {
                    at: 0.2,
                    file: "sfx/clock_ticking.wav".to_string(),
                    volume: 0.72,
                    spatial_pos: Some([0.0, 1.2, 2.1]),
                    muffled: false,
                    reverb: Some("elevator".to_string()),
                }],
                caption: Some(CaptionSpec {
                    text: "NIGHT SHIFT.".to_string(),
                    subtext: Some("CAM 03 IS MY DOOR.".to_string()),
                    style: "hook_banner".to_string(),
                    safe_zone: true,
                    from: Some(0.1),
                    to: Some(2.8),
                }),
            },
            Shot {
                id: "sec_2_breach".to_string(),
                duration: 2.6,
                environment: Some("envs/security_room.glb".to_string()),
                transition: Some("glitch_cut".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "emergency_red".to_string(),
                    fog_density: 0.06,
                    light_beams: true,
                    particles: "embers".to_string(),
                    weather_events: vec![WeatherEvent {
                        kind: "emergency_strobe".to_string(),
                        at: 0.0,
                        duration: 2.6,
                        intensity: 1.0,
                    }],
                },
                camera: default_cam("first_person_pov", "elena", None, 56.0, 0.2),
                actors: s2,
                stage_actions: vec![StageAction {
                    node: "SecurityDoorHinge".to_string(),
                    rotate_deg: Some(([0.0, 0.0, 0.0], [0.0, -48.0, 0.0])),
                    translate: None,
                    emissive_pulse: None,
                    from: 0.3,
                    to: Some(2.0),
                    easing: "ease_out_back".to_string(),
                }],
                sfx: vec![SfxCue {
                    at: 0.4,
                    file: "sfx/sub_drop.wav".to_string(),
                    volume: 0.95,
                    spatial_pos: Some([-1.7, 1.1, 0.8]),
                    muffled: true,
                    reverb: Some("elevator".to_string()),
                }],
                caption: Some(CaptionSpec {
                    text: "IT'S UNLOCKING.".to_string(),
                    subtext: None,
                    style: "english_shorts_bold".to_string(),
                    safe_zone: true,
                    from: Some(0.1),
                    to: Some(2.4),
                }),
            },
        ],
    }
}

fn template_cabin_porch() -> Story {
    let mut cast = BTreeMap::new();
    cast.insert(
        "marcus".to_string(),
        CastMember {
            model: "characters/marcus_humanoid.glb".to_string(),
            height_meters: 1.78,
            tint: Some("#c28f73".to_string()),
        },
    );

    let mut s1 = BTreeMap::new();
    s1.insert(
        "marcus".to_string(),
        ActorAction {
            pos: None,
            move_path: Some(MoveSpec {
                from: [0.0, 0.0, -1.8],
                to: [0.0, 0.0, 0.9],
                anim: "walk_cautious".to_string(),
                waypoints: vec![[0.28, 0.0, -0.4]],
            }),
            anim: None,
            prop: Some("flashlight".to_string()),
            grip: None,
            auto_footsteps: Some("wood".to_string()),
            expression: Some("suspicious_squint".to_string()),
            reach_target: None,
            face_towards: None,
            look_at: Some(LookTarget::Actor("CabinDoorHinge".to_string())),
            beats: vec![],
        },
    );

    let mut s2 = BTreeMap::new();
    s2.insert(
        "marcus".to_string(),
        ActorAction {
            pos: Some([0.0, 0.0, 0.9]),
            move_path: None,
            anim: Some("step_back_shock".to_string()),
            prop: Some("flashlight".to_string()),
            grip: None,
            auto_footsteps: None,
            expression: Some("shock_gasp".to_string()),
            reach_target: Some(LookTarget::Actor("CabinHandle".to_string())),
            face_towards: Some(LookTarget::Point([0.0, 1.2, 2.4])),
            look_at: Some(LookTarget::Actor("CabinDoorHinge".to_string())),
            beats: vec![],
        },
    );

    Story {
        schema: STORY_SCHEMA_ID.to_string(),
        title: "Cabin Knock".to_string(),
        fps: 30,
        resolution: [1080, 1920],
        vram_budget_mb: 650,
        loop_seamless: false,
        master_audio: true,
        voice: None,
        motion_blur: None,
        bgm: Some(AudioTrack {
            file: "audio/dark_ambient.wav".to_string(),
            volume: 0.25,
        }),
        animations: BTreeMap::new(),
        cast,
        shots: vec![
            Shot {
                id: "cabin_1_approach".to_string(),
                duration: 3.0,
                environment: Some("envs/woods_cabin_porch.glb".to_string()),
                transition: Some("fade_black".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "moonlit_fog".to_string(),
                    fog_density: 0.075,
                    light_beams: true,
                    particles: "rain".to_string(),
                    weather_events: vec![WeatherEvent {
                        kind: "lightning_flash".to_string(),
                        at: 0.9,
                        duration: 0.45,
                        intensity: 1.2,
                    }],
                },
                camera: default_cam("follow_behind_low", "marcus", None, 48.0, 0.1),
                actors: s1,
                stage_actions: vec![StageAction {
                    node: "PorchLantern".to_string(),
                    rotate_deg: None,
                    translate: None,
                    emissive_pulse: Some([0.6, 1.4]),
                    from: 0.0,
                    to: Some(3.0),
                    easing: "flicker".to_string(),
                }],
                sfx: vec![
                    SfxCue {
                        at: 0.0,
                        file: "sfx/rain_loop.wav".to_string(),
                        volume: 0.55,
                        spatial_pos: None,
                        muffled: false,
                        reverb: Some("alley".to_string()),
                    },
                    SfxCue {
                        at: 1.05,
                        file: "sfx/distant_thunder.wav".to_string(),
                        volume: 0.92,
                        spatial_pos: Some([-2.2, 4.0, 3.0]),
                        muffled: false,
                        reverb: Some("alley".to_string()),
                    },
                ],
                caption: Some(CaptionSpec {
                    text: "MILE 14.".to_string(),
                    subtext: Some("THE LANTERN WAS LIT.".to_string()),
                    style: "hook_banner".to_string(),
                    safe_zone: true,
                    from: Some(0.1),
                    to: Some(2.8),
                }),
            },
            Shot {
                id: "cabin_2_door".to_string(),
                duration: 2.8,
                environment: Some("envs/woods_cabin_porch.glb".to_string()),
                transition: Some("flash_cut".to_string()),
                atmosphere: AtmosphereSpec {
                    preset: "warm_noir".to_string(),
                    fog_density: 0.065,
                    light_beams: true,
                    particles: "rain".to_string(),
                    weather_events: vec![],
                },
                camera: default_cam("low_angle_reveal", "marcus", None, 50.0, 0.16),
                actors: s2,
                stage_actions: vec![StageAction {
                    node: "CabinDoorHinge".to_string(),
                    rotate_deg: Some(([0.0, 0.0, 0.0], [0.0, -42.0, 0.0])),
                    translate: None,
                    emissive_pulse: None,
                    from: 0.35,
                    to: Some(2.2),
                    easing: "ease_in_out".to_string(),
                }],
                sfx: vec![
                    SfxCue {
                        at: 0.35,
                        file: "sfx/door_creak.wav".to_string(),
                        volume: 0.92,
                        spatial_pos: Some([0.0, 1.1, 2.35]),
                        muffled: false,
                        reverb: Some("alley".to_string()),
                    },
                    SfxCue {
                        at: 0.9,
                        file: "sfx/heavy_breathing.wav".to_string(),
                        volume: 0.85,
                        spatial_pos: Some([0.0, 1.4, 0.9]),
                        muffled: false,
                        reverb: Some("none".to_string()),
                    },
                ],
                caption: Some(CaptionSpec {
                    text: "WE LEFT IT".to_string(),
                    subtext: Some("BOARDED UP.".to_string()),
                    style: "english_shorts_bold".to_string(),
                    safe_zone: true,
                    from: Some(0.1),
                    to: Some(2.6),
                }),
            },
        ],
    }
}

pub fn story_template(template_id: &str) -> Result<Story, String> {
    match template_id {
        "locked_basement" | "the_locked_basement" => Ok(sample_story("The Locked Basement")),
        "midnight_alley" => Ok(template_midnight_alley()),
        "last_elevator" => Ok(template_last_elevator()),
        "abandoned_subway" => Ok(template_abandoned_subway()),
        "security_room" => Ok(template_security_room()),
        "cabin_porch" => Ok(template_cabin_porch()),
        other => Err(format!(
            "Unknown template '{other}'. Available: {}",
            available_templates().join(", ")
        )),
    }
}

pub fn init_project(project_dir: &Path, title: Option<&str>) -> Result<Vec<String>, BootstrapError> {
    fs::create_dir_all(project_dir.join("characters"))?;
    fs::create_dir_all(project_dir.join("envs"))?;
    fs::create_dir_all(project_dir.join("animations"))?;
    fs::create_dir_all(project_dir.join("previews"))?;
    fs::create_dir_all(project_dir.join("renders"))?;
    fs::create_dir_all(project_dir.join("variants"))?;
    fs::create_dir_all(project_dir.join(".claude/skills/fastermilender-director"))?;

    let mut created = Vec::new();

    // 3 sculpted, UV-mapped humanoid GLB characters (with brows, jaw, and 2-bone elbow forearms)
    generate_character_variant_glb(
        &project_dir.join("characters/marcus_humanoid.glb"),
        [0.14, 0.18, 0.25],
        [0.76, 0.56, 0.45],
        [0.07, 0.05, 0.04],
        1.0,
    )?;
    created.push("characters/marcus_humanoid.glb".to_string());

    generate_character_variant_glb(
        &project_dir.join("characters/elena_humanoid.glb"),
        [0.42, 0.12, 0.16],
        [0.82, 0.64, 0.54],
        [0.12, 0.07, 0.05],
        0.94,
    )?;
    created.push("characters/elena_humanoid.glb".to_string());

    generate_character_variant_glb(
        &project_dir.join("characters/stranger_trench.glb"),
        [0.08, 0.08, 0.10],
        [0.58, 0.48, 0.43],
        [0.04, 0.04, 0.05],
        1.06,
    )?;
    created.push("characters/stranger_trench.glb".to_string());

    // 6 UV-mapped thriller environments with animated pivot nodes
    generate_sample_hallway_glb(&project_dir.join("envs/dim_hallway.glb"))?;
    created.push("envs/dim_hallway.glb".to_string());

    generate_sample_alley_glb(&project_dir.join("envs/wet_alley_lamp.glb"))?;
    created.push("envs/wet_alley_lamp.glb".to_string());

    generate_sample_elevator_glb(&project_dir.join("envs/elevator_cabin.glb"))?;
    created.push("envs/elevator_cabin.glb".to_string());

    generate_sample_subway_glb(&project_dir.join("envs/abandoned_subway.glb"))?;
    created.push("envs/abandoned_subway.glb".to_string());

    generate_sample_security_room_glb(&project_dir.join("envs/security_room.glb"))?;
    created.push("envs/security_room.glb".to_string());

    generate_sample_cabin_porch_glb(&project_dir.join("envs/woods_cabin_porch.glb"))?;
    created.push("envs/woods_cabin_porch.glb".to_string());

    // Real glTF keyframe mocap clip pack
    generate_sample_mocap_glb(&project_dir.join("animations/humanoid_mocap.glb"))?;
    created.push("animations/humanoid_mocap.glb".to_string());

    // 20 procedural CC0 WAV SFX + BGM pads (incl. single-step wood/wet/metal + parametric synth staples)
    created.extend(generate_sample_sfx_pack(project_dir)?);

    // Default story.json
    let story = sample_story(title.unwrap_or("The Locked Basement"));
    story.save(&project_dir.join("story.json"))?;
    created.push("story.json".to_string());

    // .mcp.json for Claude Code
    let mcp_json = json!({
        "mcpServers": {
            "fastermilender": {
                "command": "fastermilender",
                "args": ["mcp", "--project", "."]
            }
        }
    });
    fs::write(
        project_dir.join(".mcp.json"),
        serde_json::to_string_pretty(&mcp_json)?,
    )?;
    created.push(".mcp.json".to_string());

    // CLAUDE.md
    let claude_md = r#"# FasterMilender v4 Project (English Silent/SFX 9:16 YouTube Shorts)

This folder is powered by **FasterMilender v4** (`fastermilender.story.v1`), a lightweight Rust + Three.js 3D video engine engineered for **16 GB RAM / 2 GB VRAM** Windows machines.

## 17-Tool Claude Code MCP Suite
- `list_project_assets` — Inventory 3 sculpted characters, 6 thriller environments, mocap `.glb`, and 20 `.wav` SFX/BGM files.
- `get_story_schema` — Inspect full v4 schema + presets (incl. facial `expression`, `reach_target` 2-bone IK, `waypoints`, `weather_events`, `bokeh` rack focus, `keyframes`, `loop_seamless`).
- `apply_story_template` — Load `locked_basement`, `midnight_alley`, `last_elevator`, `abandoned_subway`, `security_room`, or `cabin_porch`.
- `upsert_shot` / `delete_shot` — Safely add, replace, or remove shots in `story.json`.
- `validate_story` — Run Scene Doctor (frustum, Shorts safe-zone, spline foot-sliding, collisions, `UNKNOWN_STAGE_NODE`, `CAMERA_OCCLUDED`, `LOOP_SEAM_MISMATCH`, 2GB VRAM).
- `auto_fix_story` — Auto-repair foot-sliding, collisions, SFX bounds, framing, occluded cameras, loop seams, and oversized textures.
- `inspect_glb` / `optimize_glb_textures` — Inspect node names/bounds or downscale `.glb` assets.
- `import_and_normalize_glb` — Smart external `.glb` importer (scales height, grounds `min_y = 0`, centers XZ, compresses textures).
- `synthesize_sfx` — Generate custom horror/thriller WAVs (`clock_ticking`, `heavy_breathing`, `metal_scrape`, `glass_shatter`, `fluorescent_buzz`, `sub_drop`).
- `render_storyboard` — Render `Rows = Shots × 3 Columns (START, MID, END)` contact sheet PNG + Rec.709 `exposure` report.
- `analyze_exposure` — Check storyboard exposure/contrast (`UNDEREXPOSED_DARK_SHOT`, `OVEREXPOSED_BLOWN_SHOT`, `FLAT_LOW_CONTRAST`).
- `generate_hook_variants` — Create 3 auto-fixed A/B opening hook story variants under `variants/`.
- `render_thumbnail` — Render a peak-tension `1080x1920` Shorts poster thumbnail PNG.
- `import_voice` — Clean a narration recording, time every word against the script, and add it to the story with one-word captions.
- `render_video` — Export `renders/final.mp4` (`1080x1920`, H.264 + auto-ducked BGM + 3D spatial SFX + `-14 LUFS` `loudnorm` AAC audio).
"#;
    fs::write(project_dir.join("CLAUDE.md"), claude_md)?;
    created.push("CLAUDE.md".to_string());

    // .claude/skills/fastermilender-director/SKILL.md
    let skill_md = r#"---
name: fastermilender-director
description: Direct viral silent/SFX 9:16 English YouTube Shorts in FasterMilender v4 using facial expressions, 2-bone arm IK, curved spline waypoints, half-res Rack Focus DoF, lightning/power-cut weather events, seamless looping, -14 LUFS audio mastering, A/B hooks, thumbnails, and the 17-tool MCP suite.
---

# FasterMilender v4 Director Skill

## Silent Acting (0 MB VRAM)
- `expression`: `"neutral"` | `"fear_wide"` | `"suspicious_squint"` | `"shock_gasp"` | `"relief"` (supported on `actor` and `beats[]`)
- `reach_target`: `"DoorHandle"` | `"CabinHandle"` | `"MonitorCenter"` | `[x, y, z]` (2-bone analytical elbow IK)
- `move.waypoints`: `[[x, y, z], ...]` (Catmull-Rom arc-length path with zero foot-sliding)

## Lens & Weather Events
- `camera.bokeh`: `1.5–3.0` (half-res DepthOfField, +3.5 MB VRAM), optional `focus_target` -> `focus_target_end` rack focus
- `camera.keyframes`: `[{ "at_u": 0.0, "pos": [...], "look": [...], "fov": 46 }]`
- `atmosphere.weather_events`: `{ "kind": "lightning_flash" | "power_cut" | "emergency_strobe", "at": 0.2, "duration": 0.45, "intensity": 1.0 }`

## Viral Retention & Audio Mastering
- `story.loop_seamless: true` locks final shot seam check (`LOOP_SEAM_MISMATCH`) and skips BGM fade-out.
- `story.master_audio: true` enables auto BGM ducking + FFmpeg `loudnorm=I=-14:TP=-1.0:LRA=11`.
- Use `synthesize_sfx`, `import_and_normalize_glb`, `generate_hook_variants`, and `render_thumbnail` before calling `render_video`.
"#;
    fs::write(
        project_dir.join(".claude/skills/fastermilender-director/SKILL.md"),
        skill_md,
    )?;
    created.push(".claude/skills/fastermilender-director/SKILL.md".to_string());

    Ok(created)
}
