#![cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]

pub fn encode_wav_f32_mono(sample_rate: u32, samples: &[f32]) -> Vec<u8> {
    let mut pcm = Vec::with_capacity(samples.len() * 2);
    for sample in samples {
        let clamped = sample.clamp(-1.0, 1.0);
        let value = if clamped >= 0.0 {
            (clamped * i16::MAX as f32) as i16
        } else {
            (clamped * -(i16::MIN as f32)) as i16
        };
        pcm.extend_from_slice(&value.to_le_bytes());
    }
    encode_wav_pcm16(sample_rate, 1, &pcm)
}

pub fn encode_wav_pcm16(sample_rate: u32, channels: u16, pcm: &[u8]) -> Vec<u8> {
    let channels = channels.max(1);
    let byte_rate = sample_rate.saturating_mul(u32::from(channels) * 2);
    let block_align = channels.saturating_mul(2);
    let data_len = pcm.len() as u32;
    let chunk_size = 36u32.saturating_add(data_len);
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&chunk_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

/// Below this peak (about -60 dB) a recording holds no speech at any normal
/// microphone level. A muted microphone gives zeros or close to it.
const SILENT_PEAK: f32 = 0.001;

/// The length in seconds and the loudest sample (0 to 1) of a WAV from here.
pub fn length_and_peak(wav: &[u8]) -> (f32, f32) {
    let Some(pcm) = wav.get(44..) else {
        return (0.0, 0.0);
    };
    let bytes_per_second = u32::from_le_bytes([wav[28], wav[29], wav[30], wav[31]]).max(1);
    let peak = pcm
        .chunks_exact(2)
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs())
        .max()
        .unwrap_or(0);
    (pcm.len() as f32 / bytes_per_second as f32, f32::from(peak) / 32_768.0)
}

pub fn is_silent(peak: f32) -> bool {
    peak < SILENT_PEAK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_muted_recording_is_silent_and_a_quiet_voice_is_not() {
        let (secs, peak) = length_and_peak(&encode_wav_f32_mono(16_000, &[0.0; 32_000]));
        assert_eq!((secs, peak), (2.0, 0.0));
        assert!(is_silent(peak));
        let mut quiet = vec![0.0; 16_000];
        quiet[9_000] = -0.005;
        let (secs, peak) = length_and_peak(&encode_wav_f32_mono(16_000, &quiet));
        assert_eq!(secs, 1.0);
        assert!(!is_silent(peak) && peak < 0.006);
        assert_eq!(length_and_peak(&[]), (0.0, 0.0));
    }

    #[test]
    fn wav_header_is_mono_pcm16() {
        let wav = encode_wav_f32_mono(16_000, &[0.0, 1.0, -1.0]);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(u16::from_le_bytes([wav[20], wav[21]]), 1);
        assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), 1);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 6);
        assert_eq!(wav.len(), 50);
        assert_eq!(i16::from_le_bytes([wav[44], wav[45]]), 0);
        assert_eq!(i16::from_le_bytes([wav[46], wav[47]]), i16::MAX);
        assert_eq!(i16::from_le_bytes([wav[48], wav[49]]), i16::MIN);
    }
}
