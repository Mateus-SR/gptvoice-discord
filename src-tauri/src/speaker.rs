//! Per-participant Discord speech capture and local Whisper transcription.
use crate::browser::NamedInput;
use reqwest::{redirect::Policy, Client};
use serenity::all::{async_trait, GuildId, UserId};
use songbird::events::EventContext;
use std::{
    collections::HashMap,
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc;

const WHISPER_ORIGIN: &str = "http://127.0.0.1:8178";
const SAMPLE_RATE: usize = 16_000;
const TICK_SAMPLES: usize = SAMPLE_RATE / 50;
const SILENCE_TICKS: usize = 35; // 700 ms between utterances
const MAX_SAMPLES: usize = SAMPLE_RATE * 12;
const MIN_VOICED_TICKS: usize = 5;
const QUEUE_CAPACITY: usize = 12;
const MAX_AGE: Duration = Duration::from_secs(45);
const MAX_ACTIVE_SPEAKERS: usize = 64;
const MAX_TRANSCRIPT_CHARS: usize = 4000;

#[derive(Default)]
struct Capture {
    identities: HashMap<u32, u64>,
    buffers: HashMap<u64, Buffer>,
    generation: Option<u64>,
    stats: CaptureStats,
}

#[derive(Default)]
struct CaptureStats {
    ticks: usize,
    speaking: usize,
    decoded: usize,
    mapped: usize,
    voiced: usize,
    queued: usize,
}

struct Buffer {
    samples: Vec<i16>,
    quiet_ticks: usize,
    voiced_ticks: usize,
    started: Instant,
}

struct Segment {
    user: u64,
    pcm: Vec<i16>,
    generation: u64,
    started: Instant,
}

impl Capture {
    fn map_speaker(&mut self, ssrc: u32, user: u64) {
        if let Some(previous) = self.identities.insert(ssrc, user) {
            if previous != user {
                self.buffers.remove(&previous);
            }
        }
        // A Discord user may acquire a new SSRC after reconnecting.
        self.identities.retain(|key, id| *key == ssrc || *id != user);
    }

    fn remove_speaker(&mut self, user: u64) {
        self.identities.retain(|_, id| *id != user);
        self.buffers.remove(&user);
    }

    fn tick<'a>(&mut self, generation: Option<u64>, frames: impl IntoIterator<Item = (u32, &'a [i16])>) -> Vec<Segment> {
        if self.generation != generation {
            self.buffers.clear();
            self.generation = generation;
        }
        let Some(generation) = generation else {
            return Vec::new();
        };

        // Do not guess the identity of an unmapped SSRC.
        let mut mono = HashMap::new();
        for (ssrc, stereo) in frames {
            if let Some(&user) = self.identities.get(&ssrc) {
                mono.insert(user, downsample(stereo));
            }
        }
        for (&user, samples) in &mono {
            if self.buffers.len() >= MAX_ACTIVE_SPEAKERS {
                break;
            }
            if is_voiced(samples) {
                self.buffers.entry(user).or_insert_with(|| Buffer {
                    samples: Vec::new(),
                    quiet_ticks: 0,
                    voiced_ticks: 0,
                    started: Instant::now(),
                });
            }
        }
        let mut completed = Vec::new();
        self.buffers.retain(|&user, buffer| {
            let frame = mono.get(&user).map(Vec::as_slice).unwrap_or(&[]);
            let voiced = is_voiced(frame);
            if voiced {
                buffer.quiet_ticks = 0;
                buffer.voiced_ticks += 1;
            } else {
                buffer.quiet_ticks += 1;
            }
            if frame.is_empty() {
                buffer.samples.resize(buffer.samples.len() + TICK_SAMPLES, 0);
            } else {
                buffer.samples.extend_from_slice(frame);
            }
            if buffer.quiet_ticks < SILENCE_TICKS && buffer.samples.len() < MAX_SAMPLES {
                return true;
            }
            if buffer.voiced_ticks >= MIN_VOICED_TICKS {
                let mut pcm = std::mem::take(&mut buffer.samples);
                // Keep a little end padding, but avoid transcribing a long silence.
                let trim = buffer.quiet_ticks.saturating_sub(5) * TICK_SAMPLES;
                pcm.truncate(pcm.len().saturating_sub(trim));
                if !pcm.is_empty() {
                    completed.push(Segment { user, pcm, generation, started: buffer.started });
                }
            }
            false
        });
        completed.sort_by_key(|segment| (segment.started, segment.user));
        completed
    }
}

// Songbird's default DecodeConfig is interleaved stereo PCM at 48 kHz.
// Average both channels and three adjacent frames to get 16 kHz mono.
fn downsample(stereo: &[i16]) -> Vec<i16> {
    stereo.chunks_exact(6).take(TICK_SAMPLES)
        .map(|chunk| (chunk.iter().map(|&s| i32::from(s)).sum::<i32>() / 6) as i16)
        .collect()
}

fn is_voiced(samples: &[i16]) -> bool {
    if samples.is_empty() {
        return false;
    }
    let energy: u64 = samples.iter().map(|&s| (i64::from(s) * i64::from(s)) as u64).sum();
    energy / samples.len() as u64 >= 200 * 200
}

// Whisper expects mono 16-bit PCM WAV. No audio files are written to disk.
fn wav_bytes(samples: &[i16]) -> Vec<u8> {
    let sample_count = samples.len().max(SAMPLE_RATE / 2);
    let byte_count = (sample_count * 2) as u32;
    let mut wav = Vec::with_capacity(44 + byte_count as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + byte_count).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE as u32).to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE as u32 * 2).to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&byte_count.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav.resize(44 + byte_count as usize, 0);
    wav
}

fn clean_text(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = text.to_lowercase();
    if matches!(lower.as_str(), "[blank_audio]" | "[silence]" | "(silence)" | "[music]" | "[música]" | "(music)") {
        return String::new();
    }
    text.chars().take(MAX_TRANSCRIPT_CHARS).collect()
}

fn labeled_message(username: &str, text: &str) -> String {
    let username: String = username.chars().filter(|c| !c.is_control() && *c != ':').take(80).collect();
    format!("{username}: {text}")
}

fn multipart(samples: &[i16], language: &str) -> (String, Vec<u8>) {
    // Pick a boundary absent from the binary WAV, even for arbitrary PCM.
    let wav = wav_bytes(samples);
    let mut boundary = "GPTVoiceWhisperBoundary".to_owned();
    while wav.windows(boundary.len()).any(|window| window == boundary.as_bytes()) {
        boundary.push('x');
    }
    let mut body = Vec::new();
    for (name, value) in [
        ("language", language), ("response_format", "json"), ("temperature", "0.0"),
        ("temperature_inc", "0.0"),
    ] {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
    }
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
    body.extend_from_slice(&wav);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

#[derive(Clone)]
pub struct LocalWhisper {
    client: Client,
    language: String,
}

impl LocalWhisper {
    pub async fn connect(language: String) -> Result<Self, String> {
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| "Could not initialize local Whisper client".to_owned())?;
        let response = client.get(WHISPER_ORIGIN).timeout(Duration::from_secs(3)).send().await
            .map_err(|_| "Start whisper-server on 127.0.0.1:8178 before joining in speaker mode.".to_owned())?;
        if !response.status().is_success() {
            return Err("Local whisper-server is not ready on port 8178.".to_owned());
        }
        Ok(Self { client, language })
    }

    async fn transcribe(&self, samples: &[i16]) -> Result<String, String> {
        let (content_type, bytes) = multipart(samples, &self.language);
        let response = self.client.post(format!("{WHISPER_ORIGIN}/inference"))
            .header("Content-Type", content_type)
            .body(bytes)
            .send().await
            .map_err(|_| "Local Whisper request failed or timed out.".to_owned())?;
        if !response.status().is_success() {
            return Err(format!("Local Whisper returned HTTP {}.", response.status()));
        }
        let value: serde_json::Value = response.json().await
            .map_err(|_| "Local Whisper returned invalid JSON.".to_owned())?;
        let text = value.get("text").and_then(serde_json::Value::as_str)
            .ok_or_else(|| "Local Whisper response did not include text.".to_owned())?;
        Ok(clean_text(text))
    }
}

#[derive(Clone)]
pub struct SpeakerRelay {
    capture: Arc<Mutex<Capture>>,
    sender: mpsc::Sender<Segment>,
    target: NamedInput,
    enabled: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    app: AppHandle,
}

impl SpeakerRelay {
    pub fn new(
        app: AppHandle,
        guild: GuildId,
        http: Arc<serenity::http::Http>,
        target: NamedInput,
        whisper: LocalWhisper,
    ) -> Self {
        let (sender, mut receiver) = mpsc::channel::<Segment>(QUEUE_CAPACITY);
        let cancelled = Arc::new(AtomicBool::new(false));
        let enabled = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancelled.clone();
        let worker_target = target.clone();
        let worker_app = app.clone();
        tauri::async_runtime::spawn(async move {
            // Resolve each ID once per relay. Use the unique Discord username so
            // two users with identical server nicknames are still distinct.
            let mut names = HashMap::<u64, Option<String>>::new();
            while let Some(segment) = receiver.recv().await {
                if worker_cancel.load(Ordering::Acquire) {
                    break;
                }
                if worker_target.generation() != Some(segment.generation) || segment.started.elapsed() > MAX_AGE {
                    report(&worker_app, "Speaker utterance skipped: Voice state changed or transcription queue expired.");
                    continue;
                }
                let username = if let Some(name) = names.get(&segment.user) {
                    name.clone()
                } else {
                    match UserId::new(segment.user).to_user(http.as_ref()).await {
                        Ok(user) => {
                            let name = if user.bot { None } else { Some(user.name) };
                            names.insert(segment.user, name.clone());
                            name
                        }
                        Err(_) => {
                            report(&worker_app, "Could not resolve a Discord speaker; utterance skipped.");
                            None
                        }
                    }
                };
                let Some(username) = username else { continue };
                if worker_cancel.load(Ordering::Acquire) || worker_target.generation() != Some(segment.generation) {
                    continue;
                }
                info(&worker_app, &format!("Speaker: sending {:.1}s of speech to local Whisper.", segment.pcm.len() as f64 / SAMPLE_RATE as f64));
                match whisper.transcribe(&segment.pcm).await {
                    Ok(text) if !text.is_empty() && !worker_cancel.load(Ordering::Acquire)
                        && segment.started.elapsed() <= MAX_AGE => {
                        info(&worker_app, "Speaker: Whisper returned a transcription; sending labeled text to ChatGPT.");
                        match worker_target.submit(segment.generation, &labeled_message(&username, &text), &worker_cancel).await {
                            Ok(true) => info(&worker_app, "Speaker: message submitted to ChatGPT."),
                            Ok(false) => report(&worker_app, "Speaker: message skipped because the Voice session changed."),
                            Err(error) => report(&worker_app, &format!("Discord guild {guild}: {error}")),
                        }
                    }
                    Ok(text) if text.is_empty() => info(&worker_app, "Speaker: Whisper returned no speech."),
                    Ok(_) => {}
                    Err(error) => report(&worker_app, &error),
                }
            }
        });
        Self { capture: Arc::new(Mutex::new(Capture::default())), sender, target, enabled, cancelled, app }
    }

    pub fn activate(&self) {
        if self.enabled.swap(true, Ordering::AcqRel) {
            return;
        }
        info(&self.app, "Speaker mode: local Whisper connection is ready.");
        let capture = self.capture.clone();
        let cancelled = self.cancelled.clone();
        let target = self.target.clone();
        let app = self.app.clone();
        tauri::async_runtime::spawn(async move {
            // Report even when the receive callback never fires. No audio, transcript,
            // user names, IDs or thread URLs are included in these diagnostics.
            let mut previous_reason = "";
            loop {
                if cancelled.load(Ordering::Acquire) {
                    break;
                }
                let (_, reason) = target.capture_state();
                if reason != previous_reason {
                    info(&app, &format!("Speaker input: {reason}."));
                    previous_reason = reason;
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
                if cancelled.load(Ordering::Acquire) {
                    break;
                }
                let (stats, identities) = match capture.lock() {
                    Ok(mut capture) => {
                        let identities = capture.identities.len();
                        (std::mem::take(&mut capture.stats), identities)
                    }
                    Err(_) => break,
                };
                info(&app, &format!(
                    "Speaker receive (5s): ticks={}, speaking frames={}, decoded={}, mapped={}, voiced={}, known speakers={}, queued={}.",
                    stats.ticks, stats.speaking, stats.decoded, stats.mapped, stats.voiced, identities, stats.queued
                ));
            }
        });
    }

    pub fn cancellation(&self) -> Arc<AtomicBool> {
        self.cancelled.clone()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

fn info(app: &AppHandle, message: &str) {
    log::info!("{message}");
    let _ = app.emit("runtime-log", message.to_owned());
}

fn report(app: &AppHandle, message: &str) {
    log::warn!("{message}");
    let _ = app.emit("runtime-log", message.to_owned());
}

#[async_trait]
impl songbird::EventHandler for SpeakerRelay {
    async fn act(&self, context: &EventContext<'_>) -> Option<songbird::Event> {
        if self.cancelled.load(Ordering::Acquire) {
            return Some(songbird::Event::Cancel);
        }
        let Ok(mut capture) = self.capture.lock() else { return None };
        match context {
            EventContext::SpeakingStateUpdate(speaking) => {
                if let Some(user) = speaking.user_id {
                    capture.map_speaker(speaking.ssrc, user.0);
                }
            }
            EventContext::ClientDisconnect(client) => capture.remove_speaker(client.user_id.0),
            EventContext::DriverDisconnect(_) => *capture = Capture::default(),
            EventContext::VoiceTick(tick) if self.enabled.load(Ordering::Acquire) => {
                capture.stats.ticks += 1;
                capture.stats.speaking += tick.speaking.len();
                for (&ssrc, voice) in &tick.speaking {
                    if let Some(samples) = voice.decoded_voice.as_deref() {
                        capture.stats.decoded += 1;
                        if capture.identities.contains_key(&ssrc) {
                            capture.stats.mapped += 1;
                            if is_voiced(samples) {
                                capture.stats.voiced += 1;
                            }
                        }
                    }
                }
                let segments = capture.tick(
                    self.target.generation(),
                    tick.speaking.iter().filter_map(|(&ssrc, voice)| {
                        voice.decoded_voice.as_deref().map(|samples| (ssrc, samples))
                    }),
                );
                for segment in segments {
                    if self.sender.try_send(segment).is_err() {
                        report(&self.app, "Speaker transcription queue is full; an utterance was skipped.");
                    } else {
                        capture.stats.queued += 1;
                    }
                }
            }
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_speakers_are_separate_and_unknown_sources_are_ignored() {
        let mut capture = Capture::default();
        capture.map_speaker(1, 101);
        capture.map_speaker(2, 202);
        let a = vec![1000; 1920];
        let b = vec![-2000; 1920];
        let unknown = vec![9000; 1920];
        for _ in 0..10 {
            assert!(capture.tick(Some(1), [(1, a.as_slice()), (2, b.as_slice()), (3, unknown.as_slice())]).is_empty());
        }
        let mut completed = Vec::new();
        for _ in 0..SILENCE_TICKS {
            completed.extend(capture.tick(Some(1), std::iter::empty()));
        }
        assert_eq!(completed.len(), 2);
        let first = completed.iter().find(|s| s.user == 101).unwrap();
        let other = completed.iter().find(|s| s.user == 202).unwrap();
        assert_eq!(&first.pcm[..320], &[1000; 320]);
        assert_eq!(&other.pcm[..320], &[-2000; 320]);
    }

    #[test]
    fn mute_thread_change_and_ssrc_reuse_drop_unfinished_audio() {
        let mut capture = Capture::default();
        capture.map_speaker(1, 101);
        let pcm = vec![1000; 1920];
        for _ in 0..10 { capture.tick(Some(1), [(1, pcm.as_slice())]); }
        capture.tick(None, std::iter::empty());
        assert!(capture.buffers.is_empty());
        capture.tick(Some(2), [(1, pcm.as_slice())]);
        capture.map_speaker(1, 202);
        assert!(capture.buffers.is_empty());
        capture.tick(Some(2), [(1, pcm.as_slice())]);
        assert!(capture.buffers.contains_key(&202));
        capture.remove_speaker(202);
        assert!(capture.buffers.is_empty());
        assert!(capture.identities.is_empty());
    }

    #[test]
    fn wav_has_correct_header_and_padding() {
        let wav = wav_bytes(&[123, -456]);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16000);
        assert_eq!(&wav[44..46], &123_i16.to_le_bytes());
        assert_eq!(&wav[46..48], &(-456_i16).to_le_bytes());
        assert_eq!(wav.len(), 44 + 16000);
    }

    #[test]
    fn labels_are_literal_and_empty_transcripts_are_filtered() {
        assert_eq!(clean_text(" \n Olá!  "), "Olá!");
        assert_eq!(clean_text("[BLANK_AUDIO]"), "");
        assert_eq!(labeled_message("hiroshi", "Olá!"), "hiroshi: Olá!");
        let (header, body) = multipart(&[123; 320], "pt");
        assert!(header.starts_with("multipart/form-data; boundary="));
        assert!(body.windows(4).any(|window| window == b"RIFF"));
        assert!(body.windows(4).any(|window| window == b"\r\npt"));
    }
}
