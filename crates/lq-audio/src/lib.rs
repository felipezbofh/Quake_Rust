//! `lq-audio` — spatial 3D WAV mixer + looping Ogg Vorbis background music (`lewton`)
//! backed by `cpal` (CoreAudio / WASAPI / PipeWire / ALSA).

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use lewton::inside_ogg::OggStreamReader;
use lq_pak::{Vfs, WavSound};

const MAX_VOICES: usize = 16;

#[derive(Clone, Debug)]
pub struct MusicTrack {
    /// Interleaved stereo/mono PCM samples in `[-1.0, 1.0]`.
    pub samples: Vec<f32>,
    pub channels: usize,
    pub sample_rate: u32,
}

/// Decode an Ogg Vorbis byte buffer into interleaved `f32` PCM using pure-Rust `lewton`.
pub fn decode_ogg_vorbis(bytes: &[u8]) -> Option<MusicTrack> {
    let mut reader = OggStreamReader::new(Cursor::new(bytes)).ok()?;
    let channels = (reader.ident_hdr.audio_channels as usize).max(1);
    let sample_rate = reader.ident_hdr.audio_sample_rate.max(1);
    let mut samples = Vec::new();
    while let Ok(Some(packet)) = reader.read_dec_packet_itl() {
        samples.reserve(packet.len());
        for s in packet {
            samples.push(s as f32 / 32768.0);
        }
    }
    if samples.is_empty() {
        return None;
    }
    Some(MusicTrack {
        samples,
        channels,
        sample_rate,
    })
}

struct Voice {
    wav: Arc<WavSound>,
    pos: f64,
    gl: f32,
    gr: f32,
    active: bool,
}

enum AudioCmd {
    Play { wav: Arc<WavSound>, volume: f32, pan: f32 },
    SetVolume(f32),
    SetMusic(Option<Arc<MusicTrack>>),
    SetMusicVolume(f32),
}

pub struct AudioEngine {
    tx: Option<Sender<AudioCmd>>,
    _stream: Option<cpal::Stream>,
    cache: HashMap<String, Option<Arc<WavSound>>>,
    current_music_track: Option<u8>,
    music_enabled: bool,
    music_volume: f32,
}

impl AudioEngine {
    pub fn start(enabled: bool) -> Self {
        if !enabled {
            return Self {
                tx: None,
                _stream: None,
                cache: HashMap::new(),
                current_music_track: None,
                music_enabled: false,
                music_volume: 0.38,
            };
        }
        let host = cpal::default_host();
        let Some(dev) = host.default_output_device() else {
            tracing::warn!("No audio output device; running silent.");
            return Self {
                tx: None,
                _stream: None,
                cache: HashMap::new(),
                current_music_track: None,
                music_enabled: false,
                music_volume: 0.38,
            };
        };
        let Ok(cfg) = dev.default_output_config() else {
            return Self {
                tx: None,
                _stream: None,
                cache: HashMap::new(),
                current_music_track: None,
                music_enabled: false,
                music_volume: 0.38,
            };
        };
        let sr = cfg.sample_rate().0 as f64;
        let ch = cfg.channels() as usize;
        let (tx, rx) = mpsc::channel::<AudioCmd>();
        let rx = Arc::new(Mutex::new(rx));
        let mut voices: Vec<Voice> = Vec::with_capacity(MAX_VOICES);
        let mut master = 0.8f32;
        let mut music: Option<Arc<MusicTrack>> = None;
        let mut music_frame_pos = 0.0f64;
        let mut music_vol = 0.38f32;

        let stream = dev
            .build_output_stream(
                &cfg.into(),
                move |data: &mut [f32], _| {
                    if let Ok(g) = rx.try_lock() {
                        while let Ok(cmd) = g.try_recv() {
                            match cmd {
                                AudioCmd::Play { wav, volume, pan } => {
                                    let p = pan.clamp(-1.0, 1.0);
                                    let gl = volume * ((1.0 - p) * 0.5).sqrt();
                                    let gr = volume * ((1.0 + p) * 0.5).sqrt();
                                    if let Some(s) = voices.iter_mut().find(|v| !v.active) {
                                        *s = Voice { wav, pos: 0.0, gl, gr, active: true };
                                    } else if voices.len() < MAX_VOICES {
                                        voices.push(Voice { wav, pos: 0.0, gl, gr, active: true });
                                    }
                                }
                                AudioCmd::SetVolume(v) => master = v.clamp(0.0, 1.0),
                                AudioCmd::SetMusic(tr) => {
                                    music = tr;
                                    music_frame_pos = 0.0;
                                }
                                AudioCmd::SetMusicVolume(v) => music_vol = v.clamp(0.0, 1.0),
                            }
                        }
                    }
                    for frame in data.chunks_mut(ch) {
                        let (mut l, mut r) = (0.0f32, 0.0f32);

                        if let Some(ref tr) = music {
                            if music_vol > 0.001 {
                                let total_frames = tr.samples.len() / tr.channels;
                                if total_frames > 0 {
                                    let fi = (music_frame_pos as usize) % total_frames;
                                    let base = fi * tr.channels;
                                    let ml = tr.samples[base];
                                    let mr = if tr.channels >= 2 { tr.samples[base + 1] } else { ml };
                                    l += ml * music_vol;
                                    r += mr * music_vol;
                                    music_frame_pos += tr.sample_rate as f64 / sr;
                                    if music_frame_pos >= total_frames as f64 {
                                        music_frame_pos -= total_frames as f64;
                                    }
                                }
                            }
                        }

                        for v in &mut voices {
                            if !v.active { continue; }
                            let idx = v.pos as usize;
                            if idx >= v.wav.samples.len() {
                                v.active = false;
                                continue;
                            }
                            let s = v.wav.samples[idx];
                            l += s * v.gl;
                            r += s * v.gr;
                            v.pos += v.wav.sample_rate as f64 / sr;
                        }
                        l = (l * master).clamp(-0.95, 0.95);
                        r = (r * master).clamp(-0.95, 0.95);
                        if ch >= 2 {
                            frame[0] = l;
                            frame[1] = r;
                            for extra in &mut frame[2..] { *extra = 0.0; }
                        } else if let Some(c0) = frame.first_mut() {
                            *c0 = (l + r) * 0.5;
                        }
                    }
                },
                |e| tracing::warn!("Audio stream error: {e}"),
                None,
            )
            .ok();

        if let Some(ref s) = stream {
            let _ = s.play();
        }
        Self {
            tx: stream.as_ref().map(|_| tx),
            _stream: stream,
            cache: HashMap::new(),
            current_music_track: None,
            music_enabled: true,
            music_volume: 0.38,
        }
    }

    pub fn play_spatial(&mut self, vfs: &Vfs, path: &str, pos: [f32; 3], listener: [f32; 3], yaw_deg: f32, volume: f32) {
        let Some(tx) = &self.tx else { return; };
        let wav = self
            .cache
            .entry(path.to_string())
            .or_insert_with(|| vfs.read(path).and_then(|b| WavSound::parse(&b)).map(Arc::new))
            .clone();
        let Some(wav) = wav else { return; };
        let dx = pos[0] - listener[0];
        let dy = pos[1] - listener[1];
        let dist = (dx * dx + dy * dy).sqrt();
        let atten = (1.0 - dist / 1500.0).clamp(0.0, 1.0);
        if atten <= 0.02 { return; }
        let (sy, cy) = yaw_deg.to_radians().sin_cos();
        let pan = if dist > 1.0 { ((dx * sy - dy * cy) / dist).clamp(-1.0, 1.0) } else { 0.0 };
        let _ = tx.send(AudioCmd::Play { wav, volume: volume * atten, pan });
    }

    pub fn set_volume(&self, v: f32) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(AudioCmd::SetVolume(v));
        }
    }

    pub fn set_music_volume(&mut self, v: f32) {
        self.music_volume = v.clamp(0.0, 1.0);
        if let Some(tx) = &self.tx {
            let eff = if self.music_enabled { self.music_volume } else { 0.0 };
            let _ = tx.send(AudioCmd::SetMusicVolume(eff));
        }
    }

    pub fn toggle_music(&mut self) -> bool {
        self.music_enabled = !self.music_enabled;
        if let Some(tx) = &self.tx {
            let eff = if self.music_enabled { self.music_volume } else { 0.0 };
            let _ = tx.send(AudioCmd::SetMusicVolume(eff));
        }
        self.music_enabled
    }

    /// Load and loop LibreQuake music track (`music/track02.ogg`..`track11.ogg`) on a background thread.
    pub fn play_music_track(&mut self, vfs: &Vfs, track_num: u8) {
        let Some(tx) = self.tx.clone() else { return; };
        let n = if (2..=11).contains(&track_num) {
            track_num
        } else {
            2 + (track_num % 10)
        };
        if self.current_music_track == Some(n) {
            return;
        }
        let path = format!("music/track{n:02}.ogg");
        let bytes = vfs.read(&path).or_else(|| vfs.read("music/track02.ogg"));
        let Some(bytes) = bytes else {
            tracing::warn!("Music track not found in VFS: {path}");
            return;
        };
        self.current_music_track = Some(n);
        tracing::info!("Loading background music: {path}");
        std::thread::spawn(move || {
            if let Some(track) = decode_ogg_vorbis(&bytes) {
                tracing::info!(
                    "Music ready: {path} ({} Hz, {} ch, {:.1}s)",
                    track.sample_rate,
                    track.channels,
                    (track.samples.len() / track.channels) as f32 / track.sample_rate as f32
                );
                let _ = tx.send(AudioCmd::SetMusic(Some(Arc::new(track))));
            } else {
                tracing::warn!("Failed to decode Ogg Vorbis track: {path}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn decodes_librequake_track02_ogg() {
        let path = Path::new("../../assets/librequake/lite/id1/music/track02.ogg");
        if !path.is_file() {
            return;
        }
        let bytes = std::fs::read(path).expect("read track02.ogg");
        let tr = decode_ogg_vorbis(&bytes).expect("decode ogg vorbis");
        assert_eq!(tr.sample_rate, 44100);
        assert_eq!(tr.channels, 2);
        assert!(tr.samples.len() > 100_000);
    }
}
