//! Minimal RIFF PCM WAV decoder (8-bit unsigned & 16-bit signed mono/stereo -> normalized `f32`).

#[derive(Clone, Debug)]
pub struct WavSound {
    pub sample_rate: u32,
    pub samples: Vec<f32>,
}

impl WavSound {
    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.len() < 44 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
            return None;
        }
        let mut cursor = 12usize;
        let mut sample_rate = 11025u32;
        let mut channels = 1u16;
        let mut bits_per_sample = 8u16;
        let mut pcm: &[u8] = &[];

        while cursor + 8 <= data.len() {
            let tag = &data[cursor..cursor + 4];
            let sz = u32::from_le_bytes(data[cursor + 4..cursor + 8].try_into().ok()?) as usize;
            cursor += 8;
            let end = cursor.saturating_add(sz).min(data.len());
            if tag == b"fmt " && end - cursor >= 16 {
                let audio_fmt = u16::from_le_bytes(data[cursor..cursor + 2].try_into().ok()?);
                if audio_fmt != 1 {
                    return None; // PCM only
                }
                channels = u16::from_le_bytes(data[cursor + 2..cursor + 4].try_into().ok()?).max(1);
                sample_rate = u32::from_le_bytes(data[cursor + 4..cursor + 8].try_into().ok()?).max(8000);
                bits_per_sample = u16::from_le_bytes(data[cursor + 14..cursor + 16].try_into().ok()?);
            } else if tag == b"data" {
                pcm = &data[cursor..end];
                break;
            }
            cursor = end + (sz & 1);
        }

        if pcm.is_empty() {
            return None;
        }
        let ch = channels as usize;
        let mut samples = Vec::new();
        match bits_per_sample {
            8 => {
                for frame in pcm.chunks_exact(ch) {
                    samples.push((frame[0] as f32 - 128.0) / 128.0);
                }
            }
            16 => {
                let bytes_per_frame = ch * 2;
                for frame in pcm.chunks_exact(bytes_per_frame) {
                    let s = i16::from_le_bytes([frame[0], frame[1]]);
                    samples.push(s as f32 / 32768.0);
                }
            }
            _ => return None,
        }
        if samples.is_empty() {
            return None;
        }
        Some(Self { sample_rate, samples })
    }
}
