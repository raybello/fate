//! Native audio output (FATE-39).
//!
//! - **Live:** a cpal output stream pulls from the shared [`Mixer`] on macOS
//!   and Windows. Linux builds stay silent for now: cpal needs the ALSA
//!   development headers there, which the CI images do not have.
//! - **Record** (`--record <stem>`): no device. Each 1/60 s frame renders
//!   800 samples (48 kHz) offline into a WAV, every second frame goes to an
//!   ffmpeg process as raw RGBA, and at the end ffmpeg muxes
//!   `<stem>.mp4` with sound. That is how the PR captures are made.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use fate_audio::Mixer;

/// Record sample rate.
pub const RECORD_HZ: u32 = 48_000;

/// A live output stream; dropping it stops the sound.
pub struct Live {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    _stream: cpal::Stream,
}

/// Opens the default output device and starts pulling from a new mixer.
/// Returns `None` where there is no device (or on Linux).
pub fn live() -> Option<(Live, Arc<Mutex<Mixer>>)> {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let host = cpal::default_host();
        let device = host.default_output_device()?;
        let cfg = device.default_output_config().ok()?;
        if cfg.sample_format() != cpal::SampleFormat::F32 {
            eprintln!("fate-client-native: audio output is not f32; sound is off");
            return None;
        }
        let channels = usize::from(cfg.channels());
        let sr = cfg.sample_rate() as f32;
        let mixer = Arc::new(Mutex::new(Mixer::new(sr)));
        let m = mixer.clone();
        let mut stereo: Vec<f32> = Vec::new();
        let stream = device
            .build_output_stream(
                cfg.into(),
                move |data: &mut [f32], _| {
                    let frames = data.len() / channels.max(1);
                    stereo.resize(frames * 2, 0.0);
                    match m.try_lock() {
                        Ok(mut m) => m.render(&mut stereo),
                        // The game thread is updating it: one quiet buffer.
                        Err(_) => stereo.fill(0.0),
                    }
                    for (i, frame) in data.chunks_exact_mut(channels.max(1)).enumerate() {
                        for (c, s) in frame.iter_mut().enumerate() {
                            *s = stereo[2 * i + (c & 1)];
                        }
                    }
                },
                |e| eprintln!("fate-client-native: audio stream error: {e}"),
                None,
            )
            .ok()?;
        stream.play().ok()?;
        Some((Live { _stream: stream }, mixer))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

/// An offline recording: audio samples and an ffmpeg video pipe.
pub struct Recorder {
    stem: PathBuf,
    /// The mixer the demo feeds.
    pub mixer: Arc<Mutex<Mixer>>,
    samples: Vec<f32>,
    ffmpeg: Option<Child>,
    size: (u32, u32),
}

impl Recorder {
    /// A recorder writing `<stem>.wav`, `<stem>.video.mp4` and `<stem>.mp4`.
    pub fn new(stem: &Path) -> Self {
        Self {
            stem: stem.to_path_buf(),
            mixer: Arc::new(Mutex::new(Mixer::new(RECORD_HZ as f32))),
            samples: Vec::new(),
            ffmpeg: None,
            size: (0, 0),
        }
    }

    fn with_ext(&self, ext: &str) -> PathBuf {
        let mut s = self.stem.clone().into_os_string();
        s.push(ext);
        PathBuf::from(s)
    }

    /// Renders one 1/60 s frame of audio.
    pub fn audio_frame(&mut self) {
        let n = (RECORD_HZ / fate_core::TICK_HZ) as usize * 2;
        let start = self.samples.len();
        self.samples.resize(start + n, 0.0);
        if let Ok(mut m) = self.mixer.lock() {
            m.render(&mut self.samples[start..]);
        }
    }

    /// Sends one RGBA video frame (30 fps) to ffmpeg.
    pub fn video_frame(&mut self, img: &fate_render::Image) -> Result<()> {
        if self.ffmpeg.is_none() {
            self.size = (img.width, img.height);
            let out = self.with_ext(".video.mp4");
            let child = Command::new("ffmpeg")
                .args([
                    "-loglevel",
                    "error",
                    "-y",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgba",
                    "-s",
                ])
                .arg(format!("{}x{}", img.width, img.height))
                .args([
                    "-r",
                    "30",
                    "-i",
                    "-",
                    "-vf",
                    "scale=1280:-2",
                    "-pix_fmt",
                    "yuv420p",
                    "-c:v",
                    "libx264",
                    "-crf",
                    "23",
                ])
                .arg(&out)
                .stdin(Stdio::piped())
                .spawn()
                .context("--record needs ffmpeg on PATH")?;
            self.ffmpeg = Some(child);
        }
        if (img.width, img.height) != self.size {
            return Ok(());
        }
        let stdin = self
            .ffmpeg
            .as_mut()
            .and_then(|c| c.stdin.as_mut())
            .context("ffmpeg stdin")?;
        stdin.write_all(&img.rgba)?;
        Ok(())
    }

    /// Writes the WAV, closes the video and muxes `<stem>.mp4`.
    pub fn finish(mut self) -> Result<PathBuf> {
        let wav = self.with_ext(".wav");
        write_wav(&wav, &self.samples, RECORD_HZ)?;
        if let Some(mut c) = self.ffmpeg.take() {
            drop(c.stdin.take());
            c.wait()?;
        }
        let video = self.with_ext(".video.mp4");
        let out = self.with_ext(".mp4");
        let ok = Command::new("ffmpeg")
            .args(["-loglevel", "error", "-y", "-i"])
            .arg(&video)
            .arg("-i")
            .arg(&wav)
            .args(["-c:v", "copy", "-c:a", "aac", "-b:a", "160k", "-shortest"])
            .arg(&out)
            .status()?
            .success();
        anyhow::ensure!(ok, "ffmpeg could not mux {}", out.display());
        let _ = std::fs::remove_file(&video);
        Ok(out)
    }
}

/// A 16-bit stereo PCM WAV.
pub fn write_wav(path: &Path, interleaved: &[f32], sr: u32) -> Result<()> {
    let data_len = (interleaved.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&2u16.to_le_bytes()); // stereo
    b.extend_from_slice(&sr.to_le_bytes());
    b.extend_from_slice(&(sr * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in interleaved {
        b.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, b).with_context(|| format!("write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_is_valid() {
        let dir = std::env::temp_dir().join(format!("fate-wav-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.wav");
        write_wav(&p, &[0.0, 0.5, -0.5, 1.0], 48_000).unwrap();
        let b = std::fs::read(&p).unwrap();
        assert_eq!(&b[..4], b"RIFF");
        assert_eq!(b.len(), 44 + 8);
        assert_eq!(i16::from_le_bytes([b[46], b[47]]), 16383);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
