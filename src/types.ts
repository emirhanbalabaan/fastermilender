export interface AudioTrack {
  file: string;
  volume: number;
}

export interface WordTiming {
  w: string;
  s: number;
  e: number;
}

export interface VoiceTrack {
  file: string;
  volume?: number;
  at?: number;
  captions?: boolean;
  emphasis?: string[];
  words?: WordTiming[];
}

export interface MotionBlurSpec {
  mode: 'auto' | 'all' | 'off' | string;
  full_shots?: string[];
}

export interface CastMember {
  model: string;
  height_meters: number;
  tint?: string | null;
}

export interface StageAction {
  node: string;
  rotate_deg?: [[number, number, number], [number, number, number]] | null;
  translate?: [[number, number, number], [number, number, number]] | null;
  emissive_pulse?: [number, number] | null;
  from: number;
  to?: number | null;
  easing: string;
}

export interface WeatherEvent {
  kind: 'lightning_flash' | 'power_cut' | 'emergency_strobe' | string;
  at: number;
  duration?: number;
  intensity?: number;
}

export interface CameraKeyframe {
  at_u: number;
  pos: [number, number, number];
  look: [number, number, number];
  fov?: number | null;
}

export interface AtmosphereSpec {
  preset: string;
  fog_density: number;
  light_beams: boolean;
  particles?: 'none' | 'dust_motes' | 'rain' | 'embers' | string;
  weather_events?: WeatherEvent[];
}

export interface CameraSpec {
  preset: string;
  target: string;
  secondary_target?: string | null;
  fov: number;
  shake: number;
  offset?: [number, number, number] | null;
  focus_target?: LookTarget | null;
  focus_target_end?: LookTarget | null;
  bokeh?: number;
  keyframes?: CameraKeyframe[];
}

export interface MoveSpec {
  from: [number, number, number];
  to: [number, number, number];
  anim: string;
  waypoints?: Array<[number, number, number]>;
}

export type LookTarget = [number, number, number] | string;

export interface ActorBeat {
  at: number;
  anim: string;
  look_at?: LookTarget | null;
  expression?: 'neutral' | 'fear_wide' | 'suspicious_squint' | 'shock_gasp' | 'relief' | string | null;
  reach_target?: LookTarget | null;
}

export interface ActorAction {
  pos?: [number, number, number] | null;
  move?: MoveSpec | null;
  anim?: string | null;
  prop?: 'flashlight' | 'phone_glow' | string | null;
  grip?: 'carry' | 'shoulder' | 'dig' | string | null;
  auto_footsteps?: 'wood' | 'wet' | 'metal' | string | null;
  expression?: 'neutral' | 'fear_wide' | 'suspicious_squint' | 'shock_gasp' | 'relief' | string | null;
  reach_target?: LookTarget | null;
  face_towards?: LookTarget | null;
  look_at?: LookTarget | null;
  beats?: ActorBeat[];
}

export interface SfxCue {
  at: number;
  file: string;
  volume: number;
  spatial_pos?: [number, number, number] | null;
  muffled?: boolean;
  reverb?: string | null;
}

export interface CaptionSpec {
  text: string;
  subtext?: string | null;
  style: string;
  safe_zone: boolean;
  from?: number | null;
  to?: number | null;
}

export interface Shot {
  id: string;
  duration: number;
  environment?: string | null;
  transition?: 'cut' | 'fade_black' | 'flash_cut' | 'glitch_cut' | string | null;
  atmosphere: AtmosphereSpec;
  camera: CameraSpec;
  actors: Record<string, ActorAction>;
  stage_actions?: StageAction[];
  sfx: SfxCue[];
  caption?: CaptionSpec | null;
}

export interface Story {
  schema: string;
  title: string;
  fps: number;
  resolution: [number, number];
  vram_budget_mb: number;
  loop_seamless?: boolean;
  master_audio?: boolean;
  bgm?: AudioTrack | null;
  voice?: VoiceTrack | null;
  motion_blur?: MotionBlurSpec | null;
  animations?: Record<string, string>;
  cast: Record<string, CastMember>;
  shots: Shot[];
}

export interface DoctorIssue {
  severity: 'info' | 'warning' | 'error';
  code: string;
  shot_id?: string | null;
  message: string;
  fix_hint?: string | null;
}

export interface ShotSummary {
  id: string;
  start_secs: number;
  duration_secs: number;
  estimated_vram_mb: number;
  camera_preset: string;
  sfx_count: number;
}

export interface DoctorReport {
  ok: boolean;
  title: string;
  resolution: [number, number];
  fps: number;
  total_duration_secs: number;
  total_frames: number;
  vram_budget_mb: number;
  peak_vram_mb: number;
  shots: ShotSummary[];
  issues: DoctorIssue[];
}

export interface ShotExposureMetrics {
  shot_index: number;
  mean_luminance: number;
  dark_pixel_pct: number;
  bright_pixel_pct: number;
  contrast_p95_p05: number;
  status: 'ok' | 'underexposed' | 'overexposed' | 'low_contrast' | string;
  recommendation?: string | null;
}

export interface ExposureReport {
  ok: boolean;
  image_path: string;
  width: number;
  height: number;
  shots: ShotExposureMetrics[];
  warnings: string[];
}

export interface BridgeHealth {
  ok: boolean;
  service: string;
  project_dir: string;
  viewport_connected: boolean;
  encoder: {
    encoder: string;
    hardware_accelerated: boolean;
    available_candidates: string[];
  };
}

export interface AssetCatalog {
  characters: Array<{ path: string; estimated_vram_mb: number; humanoid_rig_detected: boolean }>;
  environments: Array<{ path: string; estimated_vram_mb: number }>;
  animations: Array<{ path: string; animations: string[] }>;
  sfx: Array<{ path: string; duration_secs?: number | null }>;
  audio: Array<{ path: string; duration_secs?: number | null }>;
}

export type PostFxMode = 'cinematic' | 'n8ao' | 'raw_ultra_low';
export type CameraControlMode = 'director' | 'free_orbit';
