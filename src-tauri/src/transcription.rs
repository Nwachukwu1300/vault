//! Local speech-to-text with no external tools.
//!
//! Audio (and the audio track of mp4/mov) is decoded with symphonia,
//! downmixed to mono, resampled to 16 kHz with rubato, then transcribed by
//! whisper.cpp linked in through `whisper-rs` (Metal on Apple Silicon).

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};
use serde::Serialize;
use std::fs::File;
use std::path::Path;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

pub const WHISPER_MODEL: &str = "whisper/ggml-base.bin";
const WHISPER_RATE: u32 = 16_000;
/// Rates outside this range are corrupt or hostile headers, not real audio.
const RATE_RANGE: std::ops::RangeInclusive<u32> = 8_000..=192_000;
/// shortcut: audio past 2 hours is not transcribed (bounds memory to ~460 MB
/// of 16 kHz samples); stream into whisper in windows if longer files matter.
const MAX_SECONDS: usize = 2 * 60 * 60;
/// Resample in blocks of this many seconds so the full-rate track is never
/// held in memory.
const BLOCK_SECONDS: usize = 30;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TranscriptSegment {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

/// Loaded per file and dropped after: a context kept alive until process
/// exit makes ggml's Metal teardown abort (GGML_ASSERT in ggml-metal-device.m).
fn load_whisper() -> Result<WhisperContext, String> {
    whisper_rs::install_logging_hooks(); // keep whisper.cpp's chatter off stderr
    let path = crate::models::models_dir().join(WHISPER_MODEL);
    WhisperContext::new_with_params(&path, WhisperContextParameters::default())
        .map_err(|e| format!("Failed to load Whisper model: {e}"))
}

/// Transcribe an audio or video file. A file with no audio track (or only
/// silence) yields no segments rather than an error.
pub async fn transcribe(path: &Path) -> Result<Vec<TranscriptSegment>, String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let Some(samples) = decode_audio(&path)? else {
            return Ok(Vec::new());
        };
        run_whisper(&samples)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn run_whisper(samples: &[f32]) -> Result<Vec<TranscriptSegment>, String> {
    let ctx = load_whisper()?;
    let mut state = ctx.create_state().map_err(|e| format!("Whisper state error: {e}"))?;
    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    params.set_language(Some("auto"));
    params.set_n_threads(crate::embedding::inference_threads() as i32);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    state
        .full(params, samples)
        .map_err(|e| format!("Transcription failed: {e}"))?;

    let mut segments = Vec::new();
    for seg in state.as_iter() {
        let text = seg.to_str_lossy().map_err(|e| e.to_string())?.trim().to_string();
        if !text.is_empty() {
            // whisper timestamps are in centiseconds
            segments.push(TranscriptSegment {
                start_ms: seg.start_timestamp() * 10,
                end_ms: seg.end_timestamp() * 10,
                text,
            });
        }
    }
    Ok(segments)
}

/// Decode the default audio track to 16 kHz mono f32. `None` if the file has
/// no audio track.
/// Symphonia first; if it can't read the file (ALAC, anything else
/// Core Audio knows), macOS's afconvert turns it into a 16 kHz mono wav.
/// shortcut: afconvert can't stop early, so a fallback file over 2 hours fails
/// instead of indexing its first 2 hours; convert in pieces with --offset if
/// that matters.
fn decode_audio(path: &Path) -> Result<Option<Vec<f32>>, String> {
    let first = match decode_mono_16k(path) {
        Err(e) => e,
        ok => return ok,
    };
    let wav = std::env::temp_dir().join(format!("vault_audio_{}.wav", uuid::Uuid::new_v4()));
    let child = std::process::Command::new("/usr/bin/afconvert")
        .args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"])
        .arg(path)
        .arg(&wav)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("{first}; failed to run afconvert: {e}"))?;
    // The 2 hour cap as 16-bit mono wav, plus room for the header.
    let max_bytes = (MAX_SECONDS * WHISPER_RATE as usize * 2) as u64 + 4096;
    let result = match wait_capped(child, &wav, max_bytes, std::time::Duration::from_secs(300)) {
        Ok(()) => decode_mono_16k(&wav),
        Err(e) => Err(format!("{first}; {e}")),
    };
    let _ = std::fs::remove_file(&wav);
    result
}

/// afconvert has no length limit, so a huge or crafted file could fill the
/// disk or hold the queue: kill it once `out` passes `max_bytes` or it runs
/// past `timeout`.
fn wait_capped(mut child: std::process::Child, out: &Path, max_bytes: u64, timeout: std::time::Duration) -> Result<(), String> {
    let started = std::time::Instant::now();
    let why = loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("afconvert failed ({status})")),
            Ok(None) if started.elapsed() > timeout => break "afconvert took too long".to_string(),
            Ok(None) if std::fs::metadata(out).is_ok_and(|m| m.len() > max_bytes) => {
                break "audio is too long (over 2 hours)".to_string()
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
            Err(e) => break format!("afconvert could not be watched: {e}"),
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    Err(why)
}

fn decode_mono_16k(path: &Path) -> Result<Option<Vec<f32>>, String> {
    let file = File::open(path).map_err(|e| format!("Failed to open media: {e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| format!("Unsupported media format: {e}"))?;

    let Some(track) = format.default_track(TrackType::Audio) else {
        return Ok(None);
    };
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or("Audio track has no codec parameters")?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| format!("Unsupported audio codec: {e}"))?;

    let mut out: Vec<f32> = Vec::new();
    let mut block: Vec<f32> = Vec::new();
    let mut rate: Option<u32> = None;
    let mut buf: Vec<f32> = Vec::new();
    let max_out = MAX_SECONDS * WHISPER_RATE as usize;
    while let Some(packet) = format.next_packet().map_err(|e| format!("Failed to read media: {e}"))? {
        if packet.track_id != track_id {
            continue;
        }
        let audio = match decoder.decode(&packet) {
            Ok(audio) => audio,
            // A corrupt packet loses a few ms of audio; keep going.
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(format!("Audio decode failed: {e}")),
        };
        let r = audio.spec().rate();
        match rate {
            None if RATE_RANGE.contains(&r) => rate = Some(r),
            None => return Err(format!("Unsupported sample rate: {r} Hz")),
            Some(prev) if prev != r => return Err("Sample rate changes mid-stream".into()),
            Some(_) => {}
        }
        let channels = audio.spec().channels().count().max(1);
        buf.resize(audio.samples_interleaved(), 0.0);
        audio.copy_to_slice_interleaved(&mut buf);
        block.extend(downmix(&buf, channels));

        if block.len() >= r as usize * BLOCK_SECONDS {
            out.extend(resample(&block, r)?);
            block.clear();
            if out.len() >= max_out {
                break;
            }
        }
    }
    if let (Some(r), false) = (rate, block.is_empty()) {
        out.extend(resample(&block, r)?);
    }
    out.truncate(max_out);
    Ok((!out.is_empty()).then_some(out))
}

fn downmix(interleaved: &[f32], channels: usize) -> impl Iterator<Item = f32> + '_ {
    interleaved
        .chunks_exact(channels)
        .map(move |frame| frame.iter().sum::<f32>() / channels as f32)
}

fn resample(mono: &[f32], rate: u32) -> Result<Vec<f32>, String> {
    if rate == WHISPER_RATE {
        return Ok(mono.to_vec());
    }
    let mut resampler = Fft::<f32>::new(rate as usize, WHISPER_RATE as usize, 1024, 1, FixedSync::Input)
        .map_err(|e| format!("Resampler error: {e}"))?;
    let input = InterleavedSlice::new(mono, 1, mono.len()).map_err(|e| e.to_string())?;
    let output = resampler
        .process_all(&input, mono.len(), None)
        .map_err(|e| format!("Resample failed: {e}"))?;
    Ok(output.take_data())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_capped_kills_runaway_converters() {
        let dir = tempfile::tempdir().unwrap();
        let run = |name: &str, script: &str, max_bytes: u64, timeout_ms: u64| {
            let out = dir.path().join(name);
            let child = std::process::Command::new("/bin/sh").args(["-c", script, "sh"]).arg(&out).spawn().unwrap();
            wait_capped(child, &out, max_bytes, std::time::Duration::from_millis(timeout_ms))
        };
        assert!(run("big", "exec yes > \"$1\"", 1_000_000, 30_000).unwrap_err().contains("too long (over 2 hours)"));
        assert!(run("slow", "exec sleep 30", u64::MAX, 300).unwrap_err().contains("took too long"));
        assert!(run("fails", "exit 3", u64::MAX, 30_000).unwrap_err().contains("failed"));
        assert_eq!(run("ok", "echo hi > \"$1\"", 1_000_000, 30_000), Ok(()));
    }

    #[test]
    fn decode_audio_reads_new_formats() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
        let dir = tempfile::tempdir().unwrap();
        let mut files = vec![fixtures.join("voice_memo.ogg")];
        for (name, args) in [
            ("memo.flac", ["-f", "flac", "-d", "flac"]),
            ("memo.aiff", ["-f", "AIFF", "-d", "BEI16"]),
            ("memo_he.m4a", ["-f", "m4af", "-d", "aach@44100"]),
        ] {
            let p = dir.path().join(name);
            let ok = std::process::Command::new("/usr/bin/afconvert")
                .args(args)
                .arg(fixtures.join("voice_memo.m4a"))
                .arg(&p)
                .status()
                .unwrap()
                .success();
            assert!(ok, "afconvert failed for {name}");
            files.push(p);
        }
        for p in &files {
            let secs = decode_audio(p).unwrap().unwrap().len() as f32 / WHISPER_RATE as f32;
            assert!((4.3..4.9).contains(&secs), "{p:?}: {secs} s");
        }
    }

    #[test]
    fn downmix_averages_channels() {
        let stereo = [1.0, 0.0, 0.5, 0.5, -1.0, 1.0];
        assert_eq!(downmix(&stereo, 2).collect::<Vec<_>>(), vec![0.5, 0.5, 0.0]);
    }

    #[test]
    fn resample_48k_to_16k_keeps_duration() {
        let one_second: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.05).sin()).collect();
        let out = resample(&one_second, 48_000).unwrap();
        assert!((out.len() as i64 - 16_000).abs() < 50, "{}", out.len());
    }

    /// A 70 s file at 44.1 kHz crosses two block boundaries; output length
    /// must still match the duration at 16 kHz.
    #[test]
    fn block_resampling_keeps_duration() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_wav(dir.path(), 44_100, 44_100 * 70);
        let out = decode_mono_16k(&path).unwrap().unwrap();
        assert!((out.len() as i64 - 16_000 * 70).abs() < 2_000, "{}", out.len());
    }

    #[test]
    fn rejects_absurd_sample_rate() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_wav(dir.path(), 4_000_000, 1_000);
        let err = decode_mono_16k(&path).unwrap_err();
        assert!(err.contains("sample rate"), "{err}");
    }

    /// Mono 16-bit PCM WAV with a sine tone.
    fn write_wav(dir: &Path, rate: u32, frames: usize) -> std::path::PathBuf {
        let path = dir.join("tone.wav");
        let data: Vec<u8> = (0..frames)
            .flat_map(|i| (((i as f32 * 0.03).sin() * 8000.0) as i16).to_le_bytes())
            .collect();
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((36 + data.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes()); // PCM
        wav.extend(1u16.to_le_bytes()); // mono
        wav.extend(rate.to_le_bytes());
        wav.extend((rate * 2).to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend((data.len() as u32).to_le_bytes());
        wav.extend(data);
        std::fs::write(&path, wav).unwrap();
        path
    }

    /// Needs the Whisper model. Generates speech with macOS `say` as WAV
    /// (44.1 kHz) and AAC in an m4a container, so both resampling and the
    /// AAC/mp4 path are exercised.
    #[tokio::test]
    #[ignore]
    async fn transcribes_wav_and_m4a() {
        let dir = tempfile::tempdir().unwrap();
        let phrase = "The quarterly budget meeting moved to Thursday.";
        for (name, fmt) in [("speech.wav", "LEI16@44100"), ("speech.m4a", "aac")] {
            let out = dir.path().join(name);
            let ok = std::process::Command::new("say")
                .args(["-o"])
                .arg(&out)
                .args(["--data-format", fmt, phrase])
                .status()
                .unwrap()
                .success();
            assert!(ok, "say failed for {name}");

            let start = std::time::Instant::now();
            let segs = transcribe(&out).await.unwrap();
            let text = segs.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ");
            println!("{name} ({:?}): {text:?} {segs:?}", start.elapsed());
            let lower = text.to_lowercase();
            assert!(lower.contains("budget") && lower.contains("thursday"), "{text}");
            assert!(segs[0].end_ms > segs[0].start_ms);
        }
        // HE-AAC: symphonia decodes its AAC core layer, which is enough for speech.
        let he = dir.path().join("speech_he.m4a");
        let ok = std::process::Command::new("/usr/bin/afconvert")
            .args(["-f", "m4af", "-d", "aach@44100"])
            .arg(dir.path().join("speech.wav"))
            .arg(&he)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let text = transcribe(&he).await.unwrap().iter().map(|s| s.text.to_lowercase()).collect::<Vec<_>>().join(" ");
        assert!(text.contains("budget") && text.contains("thursday"), "{text}");
    }
}
