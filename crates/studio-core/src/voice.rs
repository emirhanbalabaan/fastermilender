use crate::audio_sfx::wav_duration_secs;
use crate::schema::{Story, VoiceTrack, WordTiming};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

const WORDS_SCRIPT: &str = include_str!("voice_words.py");
const VOICE_FILE: &str = "audio/voice.wav";

/// Cleans the recording without changing its tempo or its inner pauses.
/// Only dead silence before the first word and after the last word is removed (50 ms stay).
const VOICE_FILTER: &str = "highpass=f=70,\
silenceremove=start_periods=1:start_threshold=-45dB:start_silence=0.05,areverse,\
silenceremove=start_periods=1:start_threshold=-45dB:start_silence=0.05,areverse,\
acompressor=threshold=-20dB:ratio=3:attack=5:release=80,alimiter=limit=0.95";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceDifference {
    pub at: f32,
    pub script: String,
    pub heard: String,
}

#[derive(Debug, Deserialize)]
struct WordsOutput {
    words: Vec<WordTiming>,
    differences: Vec<VoiceDifference>,
}

#[derive(Debug, Clone, Serialize)]
pub struct VoiceReport {
    pub ok: bool,
    pub file: String,
    pub duration_secs: f32,
    pub word_count: usize,
    pub words_per_minute: f32,
    /// End of the first sentence, useful for checking the hook length.
    pub first_sentence_end_secs: Option<f32>,
    pub story_duration_secs: f32,
    /// Places where the recording and the script disagree. The script spelling is used in captions.
    pub differences: Vec<VoiceDifference>,
}

fn last_line(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    text.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("no error text")
        .trim()
        .to_string()
}

fn run_words_script(wav: &Path, script_txt: Option<&Path>, py: &Path) -> Result<WordsOutput, String> {
    let mut last_err = "Python was not found (tried py, python, python3)".to_string();
    for exe in ["py", "python", "python3"] {
        let mut cmd = Command::new(exe);
        cmd.arg("-I").arg(py).arg(wav);
        if let Some(s) = script_txt {
            cmd.arg(s);
        }
        let Ok(out) = cmd.stdin(Stdio::null()).output() else {
            continue;
        };
        if out.status.success() {
            return serde_json::from_slice(&out.stdout).map_err(|e| format!("Bad word timing output: {e}"));
        }
        last_err = format!(
            "{exe}: {} (needs `pip install faster-whisper numpy`)",
            last_line(&out.stderr)
        );
    }
    Err(last_err)
}

/// Processes a voice recording, times every word and stores both in the story as `voice`.
pub fn import_voice(
    story: &mut Story,
    project_dir: &Path,
    input: &Path,
    script: Option<&str>,
    emphasis: Vec<String>,
) -> Result<VoiceReport, String> {
    if !input.exists() {
        return Err(format!("Voice file not found: {}", input.display()));
    }
    let audio_dir = project_dir.join("audio");
    fs::create_dir_all(&audio_dir).map_err(|e| e.to_string())?;
    // Written next to the target first: the input may be audio/voice.wav itself.
    let tmp = audio_dir.join("voice.part.wav");
    let out = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-i"])
        .arg(input)
        .args(["-af", VOICE_FILTER, "-ac", "1", "-ar", "48000", "-c:a", "pcm_s16le"])
        .arg(&tmp)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("ffmpeg could not start: {e}"))?;
    if !out.status.success() {
        let _ = fs::remove_file(&tmp);
        return Err(format!("ffmpeg: {}", last_line(&out.stderr)));
    }

    let py = audio_dir.join("voice_words.tmp.py");
    let txt = audio_dir.join("voice_script.tmp.txt");
    let script = script.filter(|s| !s.trim().is_empty());
    let timed = fs::write(&py, WORDS_SCRIPT)
        .and_then(|_| script.map_or(Ok(()), |s| fs::write(&txt, s)))
        .map_err(|e| e.to_string())
        .and_then(|_| run_words_script(&tmp, script.map(|_| txt.as_path()), &py));
    let _ = fs::remove_file(&py);
    let _ = fs::remove_file(&txt);
    let timed = match timed {
        Ok(t) if !t.words.is_empty() => t,
        other => {
            let _ = fs::remove_file(&tmp);
            return Err(other.err().unwrap_or_else(|| "No speech found in the recording".into()));
        }
    };
    let target = project_dir.join(VOICE_FILE);
    fs::rename(&tmp, &target).map_err(|e| e.to_string())?;

    let duration = wav_duration_secs(&target).unwrap_or_else(|| timed.words.last().map_or(0.0, |w| w.e));
    let words = timed.words;
    let first_sentence_end = words
        .iter()
        .find(|w| w.w.trim_end_matches(['"', '\'', ')']).ends_with(['.', '!', '?']))
        .map(|w| w.e);
    let previous = story.voice.take();
    let word_count = words.len();
    story.voice = Some(VoiceTrack {
        file: VOICE_FILE.to_string(),
        volume: previous.as_ref().map_or(1.0, |v| v.volume),
        at: previous.as_ref().map_or(0.0, |v| v.at),
        captions: previous.as_ref().map_or(true, |v| v.captions),
        emphasis: if emphasis.is_empty() {
            previous.map(|v| v.emphasis).unwrap_or_default()
        } else {
            emphasis
        },
        words,
    });

    Ok(VoiceReport {
        ok: true,
        file: VOICE_FILE.to_string(),
        duration_secs: duration,
        word_count,
        words_per_minute: word_count as f32 / duration.max(0.1) * 60.0,
        first_sentence_end_secs: first_sentence_end,
        story_duration_secs: story.total_duration_secs(),
        differences: timed.differences,
    })
}
