//! Speaker-aware PCM relay: announce a Discord username, then forward the
//! original Songbird PCM through the same virtual microphone as mixed audio.
use crate::{
    audio::{BrowserMediaTransport, PCM_CHANNELS, PCM_SAMPLE_RATE},
    browser::NamedInput,
};
use serenity::all::{async_trait, UserId};
use songbird::events::EventContext;
use std::{
    collections::{HashMap, VecDeque},
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc;

const FRAME_SAMPLES: usize = (PCM_SAMPLE_RATE as usize / 50) * PCM_CHANNELS as usize;
const QUIET_TICKS: usize = 25; // 500 ms between speaking turns
const END_PADDING_TICKS: usize = 4;
const MAX_TURN_TICKS_WITH_WAITERS: usize = 400; // allow other speakers a turn after 8 s
const MAX_BUFFERED_FRAMES: usize = 400; // per turn, not an unbounded audio buffer
const MAX_TURNS: usize = 8;
const MAX_LABELS: usize = 64;
const MAX_WAIT: Duration = Duration::from_secs(12);
const LABEL_REQUEST_CAPACITY: usize = 16;
type Frame = Vec<i16>;

#[derive(Clone)]
enum Label {
    Pending,
    Ready(Arc<[i16]>),
    Unavailable,
}

struct Turn {
    user: u64,
    started: Instant,
    frames: VecDeque<Frame>,
    quiet: usize,
    captured: usize,
    closed: bool,
    prefix_offset: usize,
    // Once the prefix is emitted we don't expire the current speaker mid-turn.
    playing: bool,
}

impl Turn {
    fn new(user: u64, samples: &[i16]) -> Self {
        let mut frames = VecDeque::new();
        frames.push_back(frame(samples));
        Self {
            user, started: Instant::now(), frames, quiet: 0, captured: 1,
            closed: false, prefix_offset: 0, playing: false,
        }
    }

    fn push(&mut self, samples: &[i16], waiting: bool) -> bool {
        self.captured += 1;
        self.quiet = if voiced(samples) { 0 } else { self.quiet + 1 };
        if self.frames.len() >= MAX_BUFFERED_FRAMES {
            // Avoid an ever-growing lag when several people speak continuously.
            // Drop the remaining turn rather than silently mixing identities.
            self.frames.clear();
            self.closed = true;
            return false;
        }
        self.frames.push_back(frame(samples));
        if self.quiet >= QUIET_TICKS {
            let trim = self.quiet.saturating_sub(END_PADDING_TICKS).min(self.frames.len());
            self.frames.truncate(self.frames.len() - trim);
            self.closed = true;
        } else if waiting && self.captured >= MAX_TURN_TICKS_WITH_WAITERS {
            // A long, overlapping speaker yields to earlier waiting turns.
            self.closed = true;
        }
        true
    }
}

#[derive(Default)]
struct Stats {
    ticks: usize,
    decoded: usize,
    mapped: usize,
    voiced: usize,
    turns: usize,
    prefixes: usize,
    speech_frames: usize,
    dropped: usize,
    transport_errors: usize,
}

#[derive(Default)]
struct AudioState {
    identities: HashMap<u32, u64>,
    labels: HashMap<u64, Label>,
    turns: VecDeque<Turn>,
    generation: Option<u64>,
    stats: Stats,
}

impl AudioState {
    fn set_generation(&mut self, generation: Option<u64>) {
        if self.generation != generation {
            self.turns.clear();
            self.generation = generation;
        }
    }

    fn map(&mut self, ssrc: u32, user: u64) {
        if let Some(previous) = self.identities.insert(ssrc, user) {
            if previous != user {
                self.turns.retain(|turn| turn.user != previous);
            }
        }
        self.identities.retain(|key, id| *key == ssrc || *id != user);
    }

    fn remove(&mut self, user: u64) {
        self.identities.retain(|_, id| *id != user);
        self.turns.retain(|turn| turn.user != user);
    }

    fn request_label(&mut self, user: u64, sender: &mpsc::Sender<u64>) {
        if self.labels.contains_key(&user) || self.labels.len() >= MAX_LABELS {
            return;
        }
        let value = if sender.try_send(user).is_ok() { Label::Pending } else { Label::Unavailable };
        self.labels.insert(user, value);
    }

    fn capture<'a>(&mut self, mut frames: HashMap<u64, &'a [i16]>) {
        // Keep speakers separate. All pending turns are in speech-onset order.
        // Incoming silence also ends an open turn; no whole-utterance transcription
        // or wait is required before starting its prefix and original audio.
        let waiting = self.turns.len() > 1;
        for turn in self.turns.iter_mut().filter(|turn| !turn.closed) {
            let samples = frames.remove(&turn.user).unwrap_or(&[]);
            if !turn.push(samples, waiting) {
                self.stats.dropped += 1;
            }
        }
        let mut new_turns: Vec<_> = frames.into_iter().collect();
        new_turns.sort_by_key(|(user, _)| *user);
        for (user, samples) in new_turns {
            if !voiced(samples) || !matches!(self.labels.get(&user), Some(Label::Pending | Label::Ready(_))) {
                continue;
            }
            if self.turns.len() >= MAX_TURNS {
                self.stats.dropped += 1;
                continue;
            }
            self.turns.push_back(Turn::new(user, samples));
            self.stats.turns += 1;
        }
    }

    fn play(&mut self) -> Frame {
        loop {
            let Some(turn) = self.turns.front_mut() else { return frame(&[]) };
            if turn.closed && turn.frames.is_empty() {
                let abandoned = !turn.playing;
                self.turns.pop_front();
                if abandoned { self.stats.dropped += 1; }
                continue;
            }
            if !turn.playing && turn.started.elapsed() > MAX_WAIT {
                self.turns.pop_front();
                self.stats.dropped += 1;
                continue;
            }
            let prefix = match self.labels.get(&turn.user) {
                Some(Label::Ready(prefix)) => prefix,
                Some(Label::Pending) => return frame(&[]),
                _ => {
                    self.turns.pop_front();
                    self.stats.dropped += 1;
                    continue;
                }
            };
            if turn.prefix_offset < prefix.len() {
                if !turn.playing {
                    turn.playing = true;
                    self.stats.prefixes += 1;
                }
                let start = turn.prefix_offset;
                let end = (start + FRAME_SAMPLES).min(prefix.len());
                turn.prefix_offset = end;
                return frame(&prefix[start..end]);
            }
            if let Some(audio) = turn.frames.pop_front() {
                self.stats.speech_frames += 1;
                return audio;
            }
            if !turn.closed {
                return frame(&[]);
            }
            self.turns.pop_front();
        }
    }
}

fn frame(samples: &[i16]) -> Frame {
    let mut out = vec![0; FRAME_SAMPLES];
    let count = samples.len().min(FRAME_SAMPLES);
    out[..count].copy_from_slice(&samples[..count]);
    out
}

fn voiced(samples: &[i16]) -> bool {
    if samples.is_empty() {
        return false;
    }
    let power: u64 = samples.iter().map(|&x| (i64::from(x) * i64::from(x)) as u64).sum();
    power / samples.len() as u64 >= 200 * 200
}

// Convert only the synthetic label (16 kHz mono, signed PCM) to the original
// relay format (48 kHz stereo). Discord samples are never resynthesized.
fn prefix_pcm(bytes: &[u8]) -> Result<Arc<[i16]>, String> {
    if bytes.len() % 2 != 0 || bytes.len() > 16_000 * 2 * 10 || bytes.starts_with(b"RIFF") {
        return Err("Windows speech returned an unexpected PCM format.".to_owned());
    }
    let mono: Vec<i16> = bytes.chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    let first = mono.iter().position(|&s| i32::from(s).abs() > 100)
        .ok_or("Windows speech returned no audible name.")?;
    let last = mono.iter().rposition(|&s| i32::from(s).abs() > 100).unwrap();
    let mono = &mono[first.saturating_sub(320)..(last + 321).min(mono.len())];
    let mut out = Vec::with_capacity(mono.len() * 6 + FRAME_SAMPLES * 4);
    for (i, &sample) in mono.iter().enumerate() {
        let a = i32::from(sample);
        let b = i32::from(*mono.get(i + 1).unwrap_or(&sample));
        for step in 0..3 {
            let x = (a + (b - a) * step / 3) as i16;
            out.extend_from_slice(&[x, x]);
        }
    }
    // A short separator, not a full silence/Voice turn boundary.
    let align = (FRAME_SAMPLES - out.len() % FRAME_SAMPLES) % FRAME_SAMPLES;
    out.resize(out.len() + align + FRAME_SAMPLES * 3, 0);
    Ok(out.into())
}

// Windows PowerShell is only a host for the installed, local System.Speech
// engine. The static script receives the username via stdin, never as code.
#[cfg(windows)]
async fn synthesize(username: &str) -> Result<Arc<[i16]>, String> {
    use std::{path::PathBuf, process::Stdio};
    use tokio::io::AsyncWriteExt;
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::InputEncoding = [System.Text.UTF8Encoding]::new($false)
$name = [Console]::In.ReadToEnd()
Add-Type -AssemblyName System.Speech
$speech = [System.Speech.Synthesis.SpeechSynthesizer]::new()
$stream = [System.IO.MemoryStream]::new()
try {
    $preferred = $speech.GetInstalledVoices() | Where-Object { $_.Enabled -and $_.VoiceInfo.Culture.TwoLetterISOLanguageName -eq 'pt' } | Sort-Object { $_.VoiceInfo.Culture.Name -ne 'pt-BR' } | Select-Object -First 1
    if ($preferred) { $speech.SelectVoice($preferred.VoiceInfo.Name) }
    $suffix = if ($speech.Voice.Culture.TwoLetterISOLanguageName -eq 'pt') { ' disse:' } else { ' says:' }
    $speech.Rate = 1
    $format = [System.Speech.AudioFormat.SpeechAudioFormatInfo]::new(16000, [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen, [System.Speech.AudioFormat.AudioChannel]::Mono)
    $speech.SetOutputToAudioStream($stream, $format)
    $speech.Speak($name + $suffix)
    $speech.SetOutputToNull()
    $bytes = $stream.ToArray()
    ([Console]::OpenStandardOutput()).Write($bytes, 0, $bytes.Length)
} finally {
    $speech.Dispose()
    $stream.Dispose()
}
"#;
    let name: String = username.chars().filter(|c| !c.is_control()).take(32).collect();
    if name.trim().is_empty() {
        return Err("Discord username is empty.".to_owned());
    }
    let path = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let result = tokio::time::timeout(Duration::from_secs(12), async {
        let mut command = tokio::process::Command::new(path);
        command.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", SCRIPT])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .kill_on_drop(true);
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        let mut child = command.spawn().map_err(|_| "Could not start Windows speech.")?;
        let mut stdin = child.stdin.take().ok_or("Could not open Windows speech input.")?;
        stdin.write_all(name.as_bytes()).await.map_err(|_| "Could not write name to Windows speech.")?;
        drop(stdin);
        child.wait_with_output().await.map_err(|_| "Could not read Windows speech output.")
    }).await.map_err(|_| "Windows speech timed out.".to_owned())?
        .map_err(str::to_owned)?;
    if !result.status.success() {
        // Avoid echoing an arbitrary username or PowerShell source into logs.
        return Err("Windows text-to-speech could not generate a name. Check that a Windows desktop speech voice is installed.".to_owned());
    }
    prefix_pcm(&result.stdout)
}

#[cfg(not(windows))]
async fn synthesize(_username: &str) -> Result<Arc<[i16]>, String> {
    Err("Spoken speaker names currently require Windows.".to_owned())
}

pub async fn check_windows_speech() -> Result<(), String> {
    synthesize("Teste").await.map(|_| ())
}

fn info(app: &AppHandle, message: &str) {
    log::info!("{message}");
    let _ = app.emit("runtime-log", message.to_owned());
}

#[derive(Clone)]
pub struct SpeakerAudioRelay {
    state: Arc<Mutex<AudioState>>,
    requests: mpsc::Sender<u64>,
    media: Arc<Mutex<Option<Arc<BrowserMediaTransport>>>>,
    target: NamedInput,
    cancelled: Arc<AtomicBool>,
    app: AppHandle,
}

impl SpeakerAudioRelay {
    pub fn new(app: AppHandle, http: Arc<serenity::http::Http>, target: NamedInput) -> Self {
        let (requests, mut receiver) = mpsc::channel::<u64>(LABEL_REQUEST_CAPACITY);
        let state = Arc::new(Mutex::new(AudioState::default()));
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_state = state.clone();
        let worker_cancel = cancelled.clone();
        let worker_app = app.clone();
        tauri::async_runtime::spawn(async move {
            while !worker_cancel.load(Ordering::Acquire) {
                let user = match tokio::time::timeout(Duration::from_secs(1), receiver.recv()).await {
                    Ok(Some(user)) => user,
                    Ok(None) => break,
                    Err(_) => continue,
                };
                let label = match tokio::time::timeout(Duration::from_secs(5), UserId::new(user).to_user(http.as_ref())).await {
                    Ok(Ok(user)) if !user.bot => match synthesize(&user.name).await {
                        Ok(prefix) => {
                            info(&worker_app, "Speaker audio: local name announcement prepared.");
                            Label::Ready(prefix)
                        }
                        Err(error) => {
                            info(&worker_app, &format!("Speaker audio: {error} Speech from this user will be skipped."));
                            Label::Unavailable
                        }
                    },
                    Ok(Ok(_)) => Label::Unavailable, // never feed the bot's own output back
                    _ => {
                        info(&worker_app, "Speaker audio: could not resolve Discord speaker; speech skipped.");
                        Label::Unavailable
                    }
                };
                if let Ok(mut state) = worker_state.lock() {
                    state.labels.insert(user, label);
                }
            }
        });
        Self { state, requests, media: Arc::new(Mutex::new(None)), target, cancelled, app }
    }

    pub fn activate(&self, media: Arc<BrowserMediaTransport>) {
        if let Ok(mut slot) = self.media.lock() {
            *slot = Some(media);
        }
        info(&self.app, "Speaker audio: ready; using local Windows speech and the original GPTVoice microphone relay (no Whisper).");
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut previous = "";
            while !this.cancelled.load(Ordering::Acquire) {
                let (_, reason) = this.target.capture_state();
                if previous != reason {
                    info(&this.app, &format!("Speaker audio input: {reason}."));
                    previous = reason;
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
                if this.cancelled.load(Ordering::Acquire) { break; }
                let (stats, known, ready, pending) = match this.state.lock() {
                    Ok(mut state) => {
                        let known = state.identities.len();
                        let ready = state.labels.values().filter(|label| matches!(label, Label::Ready(_))).count();
                        let pending = state.turns.len();
                        (std::mem::take(&mut state.stats), known, ready, pending)
                    }
                    Err(_) => break,
                };
                info(&this.app, &format!(
                    "Speaker audio (5s): ticks={}, decoded={}, mapped={}, voiced={}, speakers={}, cached names={}, turns={}, prefixes={}, original PCM frames={}, pending={}, dropped={}, transport errors={}.",
                    stats.ticks, stats.decoded, stats.mapped, stats.voiced, known, ready,
                    stats.turns, stats.prefixes, stats.speech_frames, pending, stats.dropped, stats.transport_errors
                ));
            }
        });
    }

    pub fn cancellation(&self) -> Arc<AtomicBool> { self.cancelled.clone() }

    pub fn cancel(&self) { self.cancelled.store(true, Ordering::Release); }
}

#[async_trait]
impl songbird::EventHandler for SpeakerAudioRelay {
    async fn act(&self, context: &EventContext<'_>) -> Option<songbird::Event> {
        if self.cancelled.load(Ordering::Acquire) {
            return Some(songbird::Event::Cancel);
        }
        let Ok(mut state) = self.state.lock() else { return None };
        match context {
            EventContext::SpeakingStateUpdate(speaking) => {
                if let Some(user) = speaking.user_id {
                    state.map(speaking.ssrc, user.0);
                    state.request_label(user.0, &self.requests);
                }
            }
            EventContext::ClientDisconnect(client) => state.remove(client.user_id.0),
            EventContext::DriverDisconnect(_) => {
                state.identities.clear();
                state.turns.clear();
                state.generation = None;
            }
            EventContext::VoiceTick(tick) => {
                let Some(media) = self.media.lock().ok().and_then(|slot| slot.clone()) else { return None };
                let generation = if media.is_connected() { self.target.generation() } else { None };
                state.set_generation(generation);
                state.stats.ticks += 1;
                let mut frames = HashMap::new();
                for (&ssrc, voice) in &tick.speaking {
                    let Some(samples) = voice.decoded_voice.as_deref() else { continue };
                    state.stats.decoded += 1;
                    if let Some(&user) = state.identities.get(&ssrc) {
                        state.stats.mapped += 1;
                        if voiced(samples) {
                            state.stats.voiced += 1;
                        }
                        if generation.is_some() {
                            state.request_label(user, &self.requests);
                            frames.insert(user, samples);
                        }
                    }
                }
                let mut output = if generation.is_some() {
                    state.capture(frames);
                    state.play()
                } else {
                    frame(&[])
                };
                // No pre-mute or previous-thread buffered speech may leak on resume.
                if self.cancelled.load(Ordering::Acquire) {
                    return Some(songbird::Event::Cancel);
                }
                if self.target.generation() != generation { output.fill(0); }
                // Identical 20 ms PCM transport to the original ReceiveToBrowser.
                if !media.send_pcm_i16(&output) {
                    state.stats.transport_errors += 1;
                    state.turns.clear();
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

    fn ready(state: &mut AudioState, user: u64, sample: i16) {
        state.labels.insert(user, Label::Ready(vec![sample; FRAME_SAMPLES].into()));
    }

    #[test]
    fn prefix_then_exact_original_audio_before_user_stops_speaking() {
        let mut state = AudioState::default();
        ready(&mut state, 1, 1111);
        let input: Vec<i16> = (0..FRAME_SAMPLES).map(|i| i as i16 + 500).collect();
        state.capture(HashMap::from([(1, input.as_slice())]));
        assert_eq!(state.play(), vec![1111; FRAME_SAMPLES]);
        state.capture(HashMap::from([(1, input.as_slice())]));
        assert_eq!(state.play(), input);
        assert!(!state.turns.front().unwrap().closed);
    }

    #[test]
    fn simultaneous_users_are_serialized_and_never_mixed() {
        let mut state = AudioState::default();
        ready(&mut state, 1, 1111);
        ready(&mut state, 2, 2222);
        let one = vec![3000; FRAME_SAMPLES];
        let two = vec![-4000; FRAME_SAMPLES];
        state.capture(HashMap::from([(1, one.as_slice()), (2, two.as_slice())]));
        assert_eq!(state.play(), vec![1111; FRAME_SAMPLES]);
        state.capture(HashMap::from([(1, one.as_slice()), (2, two.as_slice())]));
        assert_eq!(state.play(), one);
        let mut output = Vec::new();
        for _ in 0..(QUIET_TICKS + 20) {
            state.capture(HashMap::new());
            output.push(state.play());
        }
        let second = output.iter().position(|f| f[0] == 2222).expect("second speaker prefix");
        assert_eq!(output[second + 1], two);
        assert!(!output.iter().any(|f| f[0] == -1000)); // not a mix of 3000 and -4000
    }

    #[test]
    fn pending_label_buffers_without_sending_unidentified_audio_and_mute_clears() {
        let mut state = AudioState::default();
        state.set_generation(Some(1));
        state.labels.insert(1, Label::Pending);
        let input = vec![3000; FRAME_SAMPLES];
        state.capture(HashMap::from([(1, input.as_slice())]));
        assert!(state.play().iter().all(|&x| x == 0));
        state.set_generation(None);
        ready(&mut state, 1, 1111);
        state.set_generation(Some(2));
        assert!(state.play().iter().all(|&x| x == 0));
        assert!(state.turns.is_empty());
    }

    #[test]
    fn local_prefix_is_stereo_48khz_and_frame_aligned() {
        let samples = vec![1000_i16; 16_000];
        let bytes: Vec<_> = samples.iter().flat_map(|x| x.to_le_bytes()).collect();
        let out = prefix_pcm(&bytes).unwrap();
        assert_eq!(out.len(), 48_000 * 2 + FRAME_SAMPLES * 3);
        assert_eq!(&out[..6], &[1000; 6]);
        assert_eq!(out.len() % FRAME_SAMPLES, 0);
        assert!(prefix_pcm(&[0, 0]).is_err());
    }

    #[test]
    fn unmapped_unavailable_and_disconnected_users_are_not_forwarded() {
        let mut state = AudioState::default();
        let input = vec![3000; FRAME_SAMPLES];
        state.labels.insert(2, Label::Unavailable);
        state.capture(HashMap::from([(1, input.as_slice()), (2, input.as_slice())]));
        assert!(state.turns.is_empty());
        ready(&mut state, 1, 1111);
        state.map(10, 1);
        state.capture(HashMap::from([(1, input.as_slice())]));
        state.remove(1);
        assert!(state.turns.is_empty());
        assert!(state.identities.is_empty());
    }

    // Windows CI may not have desktop speech voices installed. Explicitly run
    // this test on a machine with a SAPI desktop voice to validate the OS engine.
    #[cfg(windows)]
    #[tokio::test]
    async fn windows_speech_smoke_when_requested() {
        if std::env::var_os("GPTVOICE_TEST_WINDOWS_SPEECH").is_some() {
            check_windows_speech().await.expect("Windows desktop speech should work");
        }
    }
}
