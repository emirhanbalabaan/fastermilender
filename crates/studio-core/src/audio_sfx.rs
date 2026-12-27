use std::f32::consts::TAU;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

const SAMPLE_RATE: u32 = 44_100;

/// Simple deterministic PRNG (xorshift64) so procedural SFX are reproducible without extra crates.
struct Rng(u64);

impl Rng {
    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 32) as u32
    }

    fn next_f32(&mut self) -> f32 {
        (self.next_u32() as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

fn write_wav_mono(path: &Path, samples: &[f32]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut f = File::create(path)?;
    let num_samples = samples.len() as u32;
    let data_bytes = num_samples * 2;
    let file_size_minus_8 = 36 + data_bytes;

    f.write_all(b"RIFF")?;
    f.write_all(&file_size_minus_8.to_le_bytes())?;
    f.write_all(b"WAVE")?;

    // fmt chunk
    f.write_all(b"fmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?; // PCM
    f.write_all(&1u16.to_le_bytes())?; // mono
    f.write_all(&SAMPLE_RATE.to_le_bytes())?;
    f.write_all(&(SAMPLE_RATE * 2).to_le_bytes())?; // byte rate
    f.write_all(&2u16.to_le_bytes())?; // block align
    f.write_all(&16u16.to_le_bytes())?; // bits per sample

    // data chunk
    f.write_all(b"data")?;
    f.write_all(&data_bytes.to_le_bytes())?;
    for &s in samples {
        let clamped = s.clamp(-1.0, 1.0);
        let pcm = (clamped * i16::MAX as f32) as i16;
        f.write_all(&pcm.to_le_bytes())?;
    }
    Ok(())
}

/// Reads duration in seconds from a standard uncompressed PCM WAV header.
pub fn wav_duration_secs(path: &Path) -> Option<f32> {
    let mut f = File::open(path).ok()?;
    let mut header = [0u8; 44];
    f.read_exact(&mut header).ok()?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return None;
    }
    let byte_rate = u32::from_le_bytes([header[28], header[29], header[30], header[31]]);
    if byte_rate == 0 {
        return None;
    }
    // Walk chunks to find "data" chunk size reliably.
    let mut pos = 12u64;
    let total_len = f.metadata().ok()?.len();
    while pos + 8 <= total_len {
        use std::io::{Seek, SeekFrom};
        f.seek(SeekFrom::Start(pos)).ok()?;
        let mut ch = [0u8; 8];
        if f.read_exact(&mut ch).is_err() {
            break;
        }
        let size = u32::from_le_bytes([ch[4], ch[5], ch[6], ch[7]]) as u64;
        if &ch[0..4] == b"data" {
            return Some(size as f32 / byte_rate as f32);
        }
        pos += 8 + size + (size % 2);
    }
    None
}

/// Generates 5 procedural CC0 atmospheric WAV files into `<project_dir>/sfx/` and `<project_dir>/audio/`.
pub fn generate_sample_sfx_pack(project_dir: &Path) -> io::Result<Vec<String>> {
    let mut created = Vec::new();

    // 1. sfx/footsteps_wood.wav (4 hollow wooden footsteps over 2.6s)
    {
        let dur = 2.6;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        let mut rng = Rng(0xA1B2_C3D4_E5F6_0708);
        let steps = [0.08f32, 0.72, 1.38, 2.02];
        for (idx, &t0) in steps.iter().enumerate() {
            let pitch = if idx % 2 == 0 { 92.0 } else { 84.0 };
            let start = (t0 * SAMPLE_RATE as f32) as usize;
            let hit_len = (0.24 * SAMPLE_RATE as f32) as usize;
            let mut lp = 0.0f32;
            for i in 0..hit_len {
                if start + i >= len {
                    break;
                }
                let t = i as f32 / SAMPLE_RATE as f32;
                let thud = (TAU * (pitch + 55.0 * (-t * 28.0).exp()) * t).sin() * (-t * 16.0).exp();
                let wood_mode = (TAU * 215.0 * t).sin() * (-t * 26.0).exp() * 0.35;
                let n = rng.next_f32();
                lp = lp * 0.86 + n * 0.14;
                let scrape = lp * (-t * 22.0).exp() * 0.55;
                out[start + i] += (thud * 0.75 + wood_mode + scrape) * 0.78;
            }
        }
        let p = project_dir.join("sfx/footsteps_wood.wav");
        write_wav_mono(&p, &out)?;
        created.push("sfx/footsteps_wood.wav".to_string());
    }

    // 2. sfx/lock_click_echo.wav (sharp metallic latch transient + hallway echo taps)
    {
        let dur = 1.6;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        let mut rng = Rng(0x1337_C0DE_CAFE_BEEF);
        for &(offset, amp) in &[(0.04f32, 0.95f32), (0.14, 0.7), (0.38, 0.25), (0.64, 0.11)] {
            let start = (offset * SAMPLE_RATE as f32) as usize;
            let burst = (0.18 * SAMPLE_RATE as f32) as usize;
            for i in 0..burst {
                if start + i >= len {
                    break;
                }
                let t = i as f32 / SAMPLE_RATE as f32;
                let metal = (TAU * 1950.0 * t).sin() * (-t * 75.0).exp()
                    + (TAU * 3420.0 * t).sin() * (-t * 110.0).exp() * 0.6
                    + (TAU * 720.0 * t).sin() * (-t * 40.0).exp() * 0.5;
                let click = rng.next_f32() * (-t * 180.0).exp();
                out[start + i] += (metal * 0.42 + click * 0.6) * amp;
            }
        }
        let p = project_dir.join("sfx/lock_click_echo.wav");
        write_wav_mono(&p, &out)?;
        created.push("sfx/lock_click_echo.wav".to_string());
    }

    // 3. sfx/door_creak.wav (FM wooden hinge friction sweep)
    {
        let dur = 2.1;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        let mut phase = 0.0f32;
        let mut mod_phase = 0.0f32;
        for i in 0..len {
            let t = i as f32 / SAMPLE_RATE as f32;
            let norm = t / dur;
            let env = (norm * std::f32::consts::PI).sin().powf(0.8);
            let f_base = 175.0 + 110.0 * (norm * 4.2).sin().abs() - 45.0 * norm;
            let f_mod = 28.0 + 18.0 * (norm * 6.5).sin();
            mod_phase += TAU * f_mod / SAMPLE_RATE as f32;
            let grain = (mod_phase.sin() * 0.5 + 0.5).powf(2.2);
            phase += TAU * (f_base + 52.0 * mod_phase.sin()) / SAMPLE_RATE as f32;
            let tone = (phase.sin() + 0.45 * (phase * 2.02).sin() + 0.25 * (phase * 3.1).sin()) * 0.42;
            out[i] = tone * env * (0.35 + 0.65 * grain) * 0.72;
        }
        let p = project_dir.join("sfx/door_creak.wav");
        write_wav_mono(&p, &out)?;
        created.push("sfx/door_creak.wav".to_string());
    }

    // 4. sfx/heartbeat_low.wav (deep sub-bass lub-dub pulse x2)
    {
        let dur = 2.0;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        for &(t0, freq, amp) in &[
            (0.08f32, 54.0f32, 0.95f32),
            (0.32, 46.0, 0.65),
            (1.06, 56.0, 0.98),
            (1.30, 48.0, 0.68),
        ] {
            let start = (t0 * SAMPLE_RATE as f32) as usize;
            let beat_len = (0.30 * SAMPLE_RATE as f32) as usize;
            let mut ph = 0.0f32;
            for i in 0..beat_len {
                if start + i >= len {
                    break;
                }
                let t = i as f32 / SAMPLE_RATE as f32;
                let f = freq + 28.0 * (-t * 24.0).exp();
                ph += TAU * f / SAMPLE_RATE as f32;
                let env = (1.0 - (-t * 80.0).exp()) * (-t * 11.0).exp();
                out[start + i] += (ph.sin() + 0.35 * (ph * 2.0).sin()) * env * amp * 0.78;
            }
        }
        let p = project_dir.join("sfx/heartbeat_low.wav");
        write_wav_mono(&p, &out)?;
        created.push("sfx/heartbeat_low.wav".to_string());
    }

    // 5. audio/dark_ambient.wav (8.0s loopable suspense drone)
    {
        let dur = 8.0;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        for i in 0..len {
            let t = i as f32 / SAMPLE_RATE as f32;
            // Exact integer cycles over 8s so loop seam is click-free.
            let lfo = 0.72 + 0.28 * (TAU * 0.25 * t).sin();
            let d1 = (TAU * 55.0 * t).sin();
            let d2 = (TAU * 55.25 * t).sin();
            let minor2 = (TAU * 58.25 * t).sin() * 0.28;
            let fifth = (TAU * 82.5 * t).sin() * 0.35;
            let breath = (TAU * 165.0 * t + 0.7 * (TAU * 0.5 * t).sin()).sin() * 0.14;
            out[i] = (d1 * 0.42 + d2 * 0.38 + minor2 + fifth + breath) * lfo * 0.38;
        }
        let p = project_dir.join("audio/dark_ambient.wav");
        write_wav_mono(&p, &out)?;
        created.push("audio/dark_ambient.wav".to_string());
    }

    // 6. sfx/footsteps_wet.wav (asphalt splash footsteps)
    {
        let dur = 2.6;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        let mut rng = Rng(0x2233_4455_6677_8899);
        for (idx, &t0) in [0.1f32, 0.65, 1.25, 1.85].iter().enumerate() {
            let start = (t0 * SAMPLE_RATE as f32) as usize;
            let hit = (0.28 * SAMPLE_RATE as f32) as usize;
            let base_f = if idx % 2 == 0 { 115.0 } else { 105.0 };
            for i in 0..hit {
                if start + i >= len { break; }
                let t = i as f32 / SAMPLE_RATE as f32;
                let thud = (TAU * (base_f + 40.0 * (-t * 32.0).exp()) * t).sin() * (-t * 20.0).exp();
                let splash = rng.next_f32() * (-t * 14.0).exp() * 0.45;
                out[start + i] += (thud * 0.6 + splash) * 0.72;
            }
        }
        let p = project_dir.join("sfx/footsteps_wet.wav");
        write_wav_mono(&p, &out)?;
        created.push("sfx/footsteps_wet.wav".to_string());
    }

    // 7. sfx/door_slam_heavy.wav
    {
        let dur = 1.8;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        let mut rng = Rng(0xDEAD_BEEF_1234_5678);
        let mut lp = 0.0f32;
        for i in 0..len {
            let t = i as f32 / SAMPLE_RATE as f32;
            let boom = (TAU * (62.0 + 90.0 * (-t * 18.0).exp()) * t).sin() * (-t * 6.5).exp();
            lp = lp * 0.8 + rng.next_f32() * 0.2;
            let crack = lp * (-t * 24.0).exp() * 0.85;
            let rattle = (TAU * 310.0 * t).sin() * (-t * 10.0).exp() * 0.25;
            out[i] = (boom * 0.82 + crack + rattle) * 0.9;
        }
        let p = project_dir.join("sfx/door_slam_heavy.wav");
        write_wav_mono(&p, &out)?;
        created.push("sfx/door_slam_heavy.wav".to_string());
    }

    // 8. sfx/flashlight_click.wav
    {
        let dur = 0.45;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        let mut rng = Rng(0xCAFE_1111_2222_3333);
        for &(t0, amp) in &[(0.04f32, 0.95f32), (0.095, 0.65)] {
            let start = (t0 * SAMPLE_RATE as f32) as usize;
            let b_len = (0.045 * SAMPLE_RATE as f32) as usize;
            for i in 0..b_len {
                if start + i >= len { break; }
                let t = i as f32 / SAMPLE_RATE as f32;
                let snap = rng.next_f32() * (-t * 240.0).exp()
                    + (TAU * 2800.0 * t).sin() * (-t * 180.0).exp() * 0.5;
                out[start + i] += snap * amp * 0.72;
            }
        }
        let p = project_dir.join("sfx/flashlight_click.wav");
        write_wav_mono(&p, &out)?;
        created.push("sfx/flashlight_click.wav".to_string());
    }

    // 9. sfx/rain_loop.wav (filtered pink-ish rain bed)
    {
        let dur = 4.0;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        let mut rng = Rng(0x9876_5432_10FE_DCBA);
        let mut b0 = 0.0f32;
        let mut b1 = 0.0f32;
        for i in 0..len {
            let n = rng.next_f32();
            b0 = 0.95 * b0 + n * 0.05;
            b1 = 0.72 * b1 + (n - b0) * 0.28;
            let t = i as f32 / SAMPLE_RATE as f32;
            let fade = (t / 0.15).min(1.0).min(((dur - t) / 0.15).max(0.0));
            out[i] = (b1 * 0.55 + n * 0.08) * fade * 0.42;
        }
        let p = project_dir.join("sfx/rain_loop.wav");
        write_wav_mono(&p, &out)?;
        created.push("sfx/rain_loop.wav".to_string());
    }

    // 10. sfx/distant_thunder.wav
    {
        let dur = 3.2;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        let mut rng = Rng(0x4433_2211_AABB_CCDD);
        let mut lp = 0.0f32;
        for i in 0..len {
            let t = i as f32 / SAMPLE_RATE as f32;
            lp = lp * 0.96 + rng.next_f32() * 0.04;
            let swell = (1.0 - (-t * 7.5).exp()) * (-t * 1.15).exp();
            let rumble = (TAU * 42.0 * t).sin() * 0.25 + (TAU * 63.0 * t).sin() * 0.15;
            out[i] = (lp * 1.4 + rumble) * swell * 0.85;
        }
        let p = project_dir.join("sfx/distant_thunder.wav");
        write_wav_mono(&p, &out)?;
        created.push("sfx/distant_thunder.wav".to_string());
    }

    // 11. sfx/elevator_ding_glitch.wav
    {
        let dur = 2.0;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        for i in 0..len {
            let t = i as f32 / SAMPLE_RATE as f32;
            let bell = (TAU * 1318.5 * t).sin() * (-t * 2.4).exp()
                + (TAU * 2637.0 * t).sin() * (-t * 4.5).exp() * 0.35;
            let glitch = if t > 0.65 && t < 1.15 {
                ((t * 42.0).sin().signum() * 0.5 + 0.5) * (TAU * 440.0 * t).sin() * 0.22
            } else {
                0.0
            };
            out[i] = (bell * 0.55 + glitch) * 0.85;
        }
        let p = project_dir.join("sfx/elevator_ding_glitch.wav");
        write_wav_mono(&p, &out)?;
        created.push("sfx/elevator_ding_glitch.wav".to_string());
    }

    // 12. sfx/suspense_riser.wav
    {
        let dur = 2.4;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        let mut ph = 0.0f32;
        for i in 0..len {
            let t = i as f32 / SAMPLE_RATE as f32;
            let u = t / dur;
            let freq = 75.0 + 380.0 * u * u;
            ph += TAU * freq / SAMPLE_RATE as f32;
            let env = u.powf(1.6) * if u > 0.96 { (1.0 - u) / 0.04 } else { 1.0 };
            out[i] = (ph.sin() * 0.5 + (ph * 1.498).sin() * 0.35) * env * 0.72;
        }
        let p = project_dir.join("sfx/suspense_riser.wav");
        write_wav_mono(&p, &out)?;
        created.push("sfx/suspense_riser.wav".to_string());
    }

    // 13. sfx/bass_impact_hit.wav
    {
        let dur = 2.1;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        let mut ph = 0.0f32;
        for i in 0..len {
            let t = i as f32 / SAMPLE_RATE as f32;
            let freq = 38.0 + 130.0 * (-t * 14.0).exp();
            ph += TAU * freq / SAMPLE_RATE as f32;
            let env = (1.0 - (-t * 120.0).exp()) * (-t * 2.2).exp();
            out[i] = (ph.sin() * 0.8 + (ph * 2.0).sin() * 0.25) * env * 0.92;
        }
        let p = project_dir.join("sfx/bass_impact_hit.wav");
        write_wav_mono(&p, &out)?;
        created.push("sfx/bass_impact_hit.wav".to_string());
    }

    // 14. audio/tense_pulse.wav (8s loopable suspense pulse pad)
    {
        let dur = 8.0;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        for i in 0..len {
            let t = i as f32 / SAMPLE_RATE as f32;
            let beat = (t * 2.0).fract();
            let pulse = (-beat * 8.5).exp();
            let sub = (TAU * 55.0 * t).sin() * pulse * 0.52;
            let tension = (TAU * 110.0 * t).sin() * 0.16 + (TAU * 116.5 * t).sin() * 0.12;
            out[i] = (sub + tension) * 0.55;
        }
        let p = project_dir.join("audio/tense_pulse.wav");
        write_wav_mono(&p, &out)?;
        created.push("audio/tense_pulse.wav".to_string());
    }

    // 15. sfx/step_wood_single.wav (crisp 0.28s hollow wood footstep for stride-locked auto_footsteps)
    {
        let dur = 0.28;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        let mut rng = Rng(0x5511_2233_4455_6677);
        let mut lp = 0.0f32;
        for i in 0..len {
            let t = i as f32 / SAMPLE_RATE as f32;
            let thud = (TAU * (96.0 + 52.0 * (-t * 28.0).exp()) * t).sin() * (-t * 18.0).exp();
            let wood = (TAU * 228.0 * t).sin() * (-t * 26.0).exp() * 0.38;
            lp = lp * 0.85 + rng.next_f32() * 0.15;
            let tap = lp * (-t * 24.0).exp() * 0.55;
            out[i] = (thud * 0.72 + wood + tap) * 0.82;
        }
        let p = project_dir.join("sfx/step_wood_single.wav");
        write_wav_mono(&p, &out)?;
        created.push("sfx/step_wood_single.wav".to_string());
    }

    // 16. sfx/step_wet_single.wav (crisp 0.28s wet asphalt splash step)
    {
        let dur = 0.28;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        let mut rng = Rng(0x6622_3344_5566_7788);
        for i in 0..len {
            let t = i as f32 / SAMPLE_RATE as f32;
            let thud = (TAU * (112.0 + 44.0 * (-t * 34.0).exp()) * t).sin() * (-t * 22.0).exp();
            let splash = rng.next_f32() * (-t * 15.0).exp() * 0.52;
            out[i] = (thud * 0.62 + splash) * 0.78;
        }
        let p = project_dir.join("sfx/step_wet_single.wav");
        write_wav_mono(&p, &out)?;
        created.push("sfx/step_wet_single.wav".to_string());
    }

    // 17. sfx/step_metal_single.wav (crisp 0.28s steel cabin/grate footstep)
    {
        let dur = 0.28;
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let mut out = vec![0.0f32; len];
        let mut rng = Rng(0x7733_4455_6677_8899);
        for i in 0..len {
            let t = i as f32 / SAMPLE_RATE as f32;
            let clank = (TAU * 380.0 * t).sin() * (-t * 22.0).exp() * 0.45
                + (TAU * 845.0 * t).sin() * (-t * 32.0).exp() * 0.35
                + (TAU * 1680.0 * t).sin() * (-t * 48.0).exp() * 0.25;
            let click = rng.next_f32() * (-t * 110.0).exp() * 0.4;
            out[i] = (clank + click) * 0.78;
        }
        let p = project_dir.join("sfx/step_metal_single.wav");
        write_wav_mono(&p, &out)?;
        created.push("sfx/step_metal_single.wav".to_string());
    }

    // 18–20. Parametric thriller staples generated out of the box (20 total WAVs)
    for preset in ["clock_ticking", "heavy_breathing", "sub_drop"] {
        if let Ok(rep) = synthesize_parametric_sfx(project_dir, preset, None, None, 1.0, 1.0) {
            created.push(rep.relative_path);
        }
    }

    Ok(created)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SynthesizedSfxReport {
    pub preset: String,
    pub relative_path: String,
    pub output_path: String,
    pub duration_secs: f32,
}

pub fn available_sfx_synth_presets() -> &'static [&'static str] {
    &[
        "clock_ticking",
        "heavy_breathing",
        "metal_scrape",
        "glass_shatter",
        "fluorescent_buzz",
        "sub_drop",
    ]
}

/// Deterministic parametric PCM DSP synthesizer for custom horror/thriller SFX cues.
pub fn synthesize_parametric_sfx(
    project_dir: &Path,
    preset: &str,
    output_rel: Option<&str>,
    duration_secs: Option<f32>,
    intensity: f32,
    pitch_scale: f32,
) -> Result<SynthesizedSfxReport, String> {
    let gain = intensity.clamp(0.1, 2.0);
    let pitch = pitch_scale.clamp(0.5, 2.0);

    let (default_dur, default_rel) = match preset {
        "clock_ticking" => (2.4f32, "sfx/clock_ticking.wav"),
        "heavy_breathing" => (2.8f32, "sfx/heavy_breathing.wav"),
        "metal_scrape" => (1.8f32, "sfx/metal_scrape.wav"),
        "glass_shatter" => (1.4f32, "sfx/glass_shatter.wav"),
        "fluorescent_buzz" => (3.0f32, "sfx/fluorescent_buzz.wav"),
        "sub_drop" => (1.9f32, "sfx/sub_drop.wav"),
        other => {
            return Err(format!(
                "Unknown SFX synth preset '{other}'. Available: {}",
                available_sfx_synth_presets().join(", ")
            ));
        }
    };

    let dur = duration_secs.unwrap_or(default_dur).clamp(0.3, 12.0);
    let rel = output_rel.unwrap_or(default_rel).to_string();
    let out_path = project_dir.join(&rel);
    let len = (dur * SAMPLE_RATE as f32) as usize;
    let mut out = vec![0.0f32; len];

    match preset {
        "clock_ticking" => {
            let mut rng = Rng(0xC10C_1234_ABCD_5678);
            let interval = 0.5f32;
            let mut t0 = 0.05f32;
            let mut idx = 0u32;
            while t0 < dur - 0.05 {
                let f = if idx % 2 == 0 { 1680.0 } else { 1420.0 } * pitch;
                let start = (t0 * SAMPLE_RATE as f32) as usize;
                let burst = (0.06 * SAMPLE_RATE as f32) as usize;
                for i in 0..burst {
                    if start + i >= len {
                        break;
                    }
                    let t = i as f32 / SAMPLE_RATE as f32;
                    let wood = (TAU * f * t).sin() * (-t * 115.0).exp() * 0.65;
                    let click = rng.next_f32() * (-t * 210.0).exp() * 0.45;
                    out[start + i] += (wood + click) * 0.78 * gain;
                }
                t0 += interval;
                idx += 1;
            }
        }
        "heavy_breathing" => {
            let mut rng = Rng(0xB8EA_7419_9001_55AA);
            let mut lp = 0.0f32;
            let mut hp = 0.0f32;
            for i in 0..len {
                let t = i as f32 / SAMPLE_RATE as f32;
                let cyc = (t * 0.72).fract();
                let env = if cyc < 0.42 {
                    (cyc / 0.42 * std::f32::consts::PI).sin().powf(1.4)
                } else if cyc > 0.48 && cyc < 0.92 {
                    ((cyc - 0.48) / 0.44 * std::f32::consts::PI).sin().powf(1.8) * 1.15
                } else {
                    0.0
                };
                let n = rng.next_f32();
                lp = lp * 0.88 + n * 0.12;
                hp = hp * 0.96 + (lp - hp) * 0.04;
                let vocal = (lp - hp) * 1.6 + (TAU * 320.0 * pitch * t).sin() * 0.03;
                out[i] = vocal * env * 0.62 * gain;
            }
        }
        "metal_scrape" => {
            let mut rng = Rng(0x5C8A_FE00_1122_3344);
            let mut ph1 = 0.0f32;
            let mut ph2 = 0.0f32;
            for i in 0..len {
                let t = i as f32 / SAMPLE_RATE as f32;
                let u = t / dur;
                let env = (u * std::f32::consts::PI).sin().powf(0.55);
                let f1 = (920.0 + 340.0 * (t * 7.3).sin()) * pitch;
                let f2 = (1490.0 - 210.0 * u) * pitch;
                ph1 += TAU * f1 / SAMPLE_RATE as f32;
                ph2 += TAU * f2 / SAMPLE_RATE as f32;
                let grit = rng.next_f32() * 0.25;
                out[i] = (ph1.sin() * 0.35 + ph2.sin() * 0.28 + grit * (t * 58.0).sin().abs())
                    * env
                    * 0.58
                    * gain;
            }
        }
        "glass_shatter" => {
            let mut rng = Rng(0x61A5_54A7_7E80_1001);
            for (k, &(off, amp)) in [
                (0.02f32, 1.0f32),
                (0.06, 0.72),
                (0.11, 0.58),
                (0.18, 0.45),
                (0.27, 0.34),
                (0.41, 0.22),
            ]
            .iter()
            .enumerate()
            {
                let start = (off * SAMPLE_RATE as f32) as usize;
                let burst = (0.38 * SAMPLE_RATE as f32) as usize;
                let f_base = (2400.0 + k as f32 * 510.0) * pitch;
                for i in 0..burst {
                    if start + i >= len {
                        break;
                    }
                    let t = i as f32 / SAMPLE_RATE as f32;
                    let ping = (TAU * f_base * t).sin() * (-t * 24.0).exp() * 0.36
                        + (TAU * f_base * 1.47 * t).sin() * (-t * 32.0).exp() * 0.28;
                    let crack = rng.next_f32() * (-t * 48.0).exp() * 0.55;
                    out[start + i] += (ping + crack) * amp * 0.7 * gain;
                }
            }
        }
        "fluorescent_buzz" => {
            let mut rng = Rng(0xF100_0055_B022_9988);
            for i in 0..len {
                let t = i as f32 / SAMPLE_RATE as f32;
                let flicker = if ((t * 9.5).sin() > 0.72) && t > 0.3 { 0.42 } else { 1.0 };
                let hum = (TAU * 100.0 * pitch * t).sin() * 0.26
                    + (TAU * 200.0 * pitch * t).sin() * 0.16
                    + (TAU * 300.0 * pitch * t).sin() * 0.08
                    + rng.next_f32() * 0.04;
                let fade = (t / 0.08).min(1.0).min(((dur - t) / 0.12).max(0.0));
                out[i] = hum * flicker * fade * 0.72 * gain;
            }
        }
        "sub_drop" => {
            let mut ph = 0.0f32;
            for i in 0..len {
                let t = i as f32 / SAMPLE_RATE as f32;
                let u = t / dur;
                let freq = (32.0 + 98.0 * (-t * 3.8).exp()) * pitch;
                ph += TAU * freq / SAMPLE_RATE as f32;
                let env = (1.0 - (-t * 110.0).exp()) * (-u * 2.1).exp();
                out[i] = (ph.sin() * 0.85 + (ph * 0.5).sin() * 0.25) * env * 0.90 * gain;
            }
        }
        _ => unreachable!(),
    }

    write_wav_mono(&out_path, &out).map_err(|e| e.to_string())?;
    Ok(SynthesizedSfxReport {
        preset: preset.to_string(),
        relative_path: rel,
        output_path: out_path.display().to_string(),
        duration_secs: dur,
    })
}

/// Generates stride-locked single-footstep SFX cues along straight or curved Catmull-Rom paths.
pub fn generate_auto_footstep_cues(shot: &crate::schema::Shot) -> Vec<crate::schema::SfxCue> {
    let mut cues = Vec::new();
    for action in shot.actors.values() {
        let Some(surface) = action.auto_footsteps.as_deref() else {
            continue;
        };
        let Some(mv) = &action.move_path else {
            continue;
        };
        let file = match surface {
            "wet" => "sfx/step_wet_single.wav",
            "metal" => "sfx/step_metal_single.wav",
            "wood" => "sfx/step_wood_single.wav",
            _ => continue,
        };
        let dist = crate::doctor::actor_path_length(action);
        if dist < 0.15 || shot.duration <= 0.1 {
            continue;
        }
        let anim_lower = mv.anim.to_ascii_lowercase();
        let stride = if anim_lower.starts_with("run") {
            1.85
        } else if anim_lower == "walk_cautious" {
            1.15
        } else {
            1.35
        };
        let half_stride = stride * 0.5;
        let mut k = 0u32;
        loop {
            let d = (k as f32 + 0.35) * half_stride;
            if d >= dist {
                break;
            }
            let u = d / dist;
            let pos = crate::doctor::sample_actor_pos(action, u).to_array();
            cues.push(crate::schema::SfxCue {
                at: u * shot.duration,
                file: file.to_string(),
                volume: if k % 2 == 0 { 0.76 } else { 0.68 },
                spatial_pos: Some(pos),
                muffled: false,
                reverb: None,
            });
            k += 1;
        }
    }
    cues
}
