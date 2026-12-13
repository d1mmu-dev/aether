//! The ML server's second decoder: ffmpeg turns a file our decoder cannot read into a mono
//! 48 kHz 16-bit WAV. It runs confined like the hub's ffmpeg (TM-002) and reads the file from
//! stdin, so it may open no file at all.

use std::io::{Read, Write};
use std::process::Stdio;
use std::time::{Duration, Instant};

/// CLAP's rate: the WAV needs no resampling for the model.
const RATE: u32 = 48_000;
/// Decoded PCM kept at most (about 3 hours at 48 kHz mono 16-bit); longer fails.
const PCM_CAP: u64 = 1 << 30;
const STDERR_CAP: u64 = 4096;
const TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// `file` decoded by ffmpeg as a WAV, or ffmpeg's reason it could not.
pub fn to_wav(file: &[u8]) -> Result<Vec<u8>, String> {
    let mut child = aether_library::sandbox::command("ffmpeg", &[], None)
        .env_clear()
        .envs(std::env::var_os("PATH").map(|path| ("PATH", path)))
        .args(["-v", "error", "-protocol_whitelist", "pipe", "-i", "pipe:0"])
        .args(["-map", "0:a:0", "-ac", "1", "-ar", &RATE.to_string()])
        .args(["-f", "s16le", "pipe:1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not start: {e}"))?;
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("pipes unavailable".into());
    };
    let started = Instant::now();
    let (pcm, err, status) = std::thread::scope(|s| {
        // ffmpeg may stop reading early (an error): a broken pipe here is not our failure.
        s.spawn(move || {
            let _ = stdin.write_all(file);
        });
        let pcm = s.spawn(|| read_capped(stdout, PCM_CAP));
        let err = s.spawn(|| read_capped(stderr, STDERR_CAP));
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if started.elapsed() < TIMEOUT => {
                    std::thread::sleep(Duration::from_millis(50))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };
        (pcm.join(), err.join(), status)
    });
    let err = err.unwrap_or_default();
    let err = String::from_utf8_lossy(&err);
    let Some(status) = status else {
        return Err(format!("took longer than {} s", TIMEOUT.as_secs()));
    };
    let pcm = pcm.unwrap_or_default();
    if !status.success() {
        return Err(format!("{status}: {}", err.trim()));
    }
    if pcm.len() as u64 > PCM_CAP {
        return Err("audio too long".into());
    }
    if pcm.is_empty() {
        return Err("no audio".into());
    }
    Ok(wav(pcm))
}

fn read_capped(from: impl Read, cap: u64) -> Vec<u8> {
    let mut out = Vec::new();
    // One byte past the cap tells a long file from one exactly at it.
    let _ = from.take(cap + 1).read_to_end(&mut out);
    out
}

/// `pcm` (mono 16-bit little-endian at [`RATE`]) behind a WAV header.
fn wav(pcm: Vec<u8>) -> Vec<u8> {
    let data = pcm.len() as u32; // at most PCM_CAP, under 4 GiB
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    out.extend_from_slice(&pcm);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sine in a container our decoder does not read (Opus in Ogg here stands for any) comes
    /// back as a WAV that `aether_ml` decodes. Skipped where ffmpeg is missing.
    #[test]
    fn ffmpeg_turns_a_file_into_a_wav_we_decode() {
        let Ok(made) = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
            ])
            .args(["-c:a", "libopus", "-f", "ogg", "pipe:1"])
            .output()
        else {
            return;
        };
        assert!(
            made.status.success(),
            "{}",
            String::from_utf8_lossy(&made.stderr)
        );
        let wav = to_wav(&made.stdout).unwrap();
        let audio = aether_ml::audio::decode_and_resample_bytes(&wav, Some("wav")).unwrap();
        let seconds = audio.mono_16k.len() as f64 / 16_000.0;
        assert!((1.9..2.1).contains(&seconds), "{seconds}");
        assert!(to_wav(b"not audio at all").is_err());
    }
}
