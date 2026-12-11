use std::error::Error;

use sherpa_onnx::LinearResampler;

use crate::RATE;

pub struct Normalizer {
    channels: usize,
    resampler: Option<LinearResampler>,
    filter_window_frames: usize,
    pending: Vec<f32>,
    finished: bool,
}

impl Normalizer {
    pub fn new(input_rate: u32, channels: usize) -> Result<Self, Box<dyn Error>> {
        if !(1..=8).contains(&channels) {
            return Err(format!("Ожидается от 1 до 8 каналов, получено {channels}").into());
        }
        if !(8000..=192000).contains(&input_rate) {
            return Err(format!("Частота {input_rate} Гц вне диапазона 8000–192000 Гц").into());
        }
        let resampler = if input_rate == RATE as u32 {
            None
        } else {
            Some(
                LinearResampler::create(input_rate as i32, RATE)
                    .ok_or("Не удалось создать фильтр пересчёта частоты")?,
            )
        };
        let filter_cutoff_hz = 0.99 * 0.5 * RATE as f32;
        let filter_window_frames = (input_rate as f32 * 6.0 / filter_cutoff_hz).ceil() as usize;
        Ok(Self {
            channels,
            resampler,
            filter_window_frames,
            pending: Vec::new(),
            finished: false,
        })
    }

    pub fn push(&mut self, interleaved: &[f32]) -> Result<Vec<f32>, Box<dyn Error>> {
        if self.finished {
            return Err("Поток звука уже завершён".into());
        }
        if !interleaved.len().is_multiple_of(self.channels) {
            return Err("В пакете есть неполный звуковой кадр".into());
        }
        if interleaved.len() / self.channels > i32::MAX as usize - self.pending.len() {
            return Err("Слишком большой пакет звука".into());
        }
        if interleaved.iter().any(|sample| !sample.is_finite()) {
            return Err("В пакете есть неконечный отсчёт звука".into());
        }
        let mono = interleaved.chunks_exact(self.channels).map(|frame| {
            let mean =
                frame.iter().map(|&value| f64::from(value)).sum::<f64>() / self.channels as f64;
            mean.clamp(-1.0, 1.0) as f32
        });
        let Some(resampler) = &self.resampler else {
            return Ok(mono.collect());
        };
        self.pending.extend(mono);
        if self.pending.len() < self.filter_window_frames {
            return Ok(Vec::new());
        }
        let output = resampler.resample(&self.pending, false);
        self.pending.clear();
        Ok(output)
    }

    pub fn finish(&mut self) -> Vec<f32> {
        self.finished = true;
        self.resampler.take().map_or_else(Vec::new, |resampler| {
            resampler.resample(&self.pending, true)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Normalizer;

    #[test]
    fn one_output_sample_per_frame_at_8000_hz() {
        let mut stereo = Normalizer::new(8000, 2).unwrap();
        assert_eq!(stereo.push(&[1.0, -1.0, 0.5, 1.0]).unwrap(), [0.0, 0.75]);
        assert!(stereo.finish().is_empty());

        let mut surround = Normalizer::new(8000, 8).unwrap();
        assert_eq!(
            surround
                .push(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0])
                .unwrap(),
            [0.125]
        );
    }

    fn tone(rate: u32, frequency: f32, frames: usize) -> Vec<f32> {
        let step = frequency * std::f32::consts::TAU / rate as f32;
        (0..frames).map(|i| 0.5 * (step * i as f32).sin()).collect()
    }

    fn resample(rate: u32, signal: &[f32], packet_frames: usize) -> Vec<f32> {
        let mut normalizer = Normalizer::new(rate, 1).unwrap();
        let mut output = Vec::new();
        for packet in signal.chunks(packet_frames) {
            output.extend(normalizer.push(packet).unwrap());
        }
        output.extend(normalizer.finish());
        output
    }

    #[test]
    fn packet_boundaries_preserve_the_signal_and_last_sample_at_both_rates() {
        for rate in [44100, 48000] {
            let signal = tone(rate, 880.0, rate as usize + 1);
            let whole = resample(rate, &signal, signal.len());
            let packets = resample(rate, &signal, 127);
            assert_eq!(whole.len(), 8001);
            assert_eq!(packets.len(), whole.len());
            assert!(packets.iter().zip(whole).all(|(a, b)| (a - b).abs() < 1e-6));
        }
    }

    #[test]
    fn passes_a_speech_band_tone_and_rejects_a_tone_above_nyquist() {
        for (hz, min, max) in [(1000.0, 0.33, 0.37), (6000.0, 0.0, 0.01)] {
            let output = resample(48000, &tone(48000, hz, 4800), 127);
            let steady = &output[40..760];
            let rms = (steady.iter().map(|s| s * s).sum::<f32>() / steady.len() as f32).sqrt();
            assert!((min..=max).contains(&rms), "{hz} Hz: RMS {rms}");
        }
    }

    #[test]
    fn empty_and_single_frame_streams_finish_exactly_once() {
        let mut empty = Normalizer::new(48000, 1).unwrap();
        assert!(empty.push(&[]).unwrap().is_empty());
        assert!(empty.finish().is_empty());
        let mut short = Normalizer::new(48000, 1).unwrap();
        assert!(short.push(&[0.5]).unwrap().is_empty());
        let last = short.finish();
        assert_eq!(last.len(), 1);
        assert!((last[0] - 0.0825).abs() < 1e-6, "{last:?}");
        assert!(short.finish().is_empty());
        assert!(short.push(&[0.5]).is_err());
    }

    #[test]
    fn tiny_packets_match_a_single_final_block_across_the_filter_window() {
        for rate in [11025_u32, 44100, 48000, 192000] {
            let reference = sherpa_onnx::LinearResampler::create(rate as i32, crate::RATE).unwrap();
            for len in [1, 2, 5, 17, 40, 68, 73, 97, 130, 513] {
                let signal: Vec<_> = (0..len).map(|i| (i % 13) as f32 / 8.0 - 0.625).collect();
                let expected = reference.resample(&signal, true);
                assert_eq!(expected.len(), (len * 8000_usize).div_ceil(rate as usize));
                for packet_size in [1, 5, 31, 128] {
                    let actual = resample(rate, &signal, packet_size);
                    assert_eq!(actual.len(), expected.len());
                    assert!(
                        actual
                            .iter()
                            .zip(&expected)
                            .all(|(a, b)| (a - b).abs() < 1e-6),
                        "{rate} Гц, {len} кадров, пакет {packet_size}: {actual:?} / {expected:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn rejects_unsupported_formats_and_malformed_packets() {
        for (rate, channels) in [(0, 2), (u32::MAX, 1), (8000, 0), (8000, 9)] {
            assert!(Normalizer::new(rate, channels).is_err());
        }
        let mut stereo = Normalizer::new(8000, 2).unwrap();
        assert!(stereo.push(&[1.0]).is_err());
        assert!(stereo.push(&[f32::NAN, 0.0]).is_err());
        assert!(stereo.push(&[0.0, f32::INFINITY]).is_err());
        assert_eq!(stereo.push(&[f32::MAX, f32::MAX]).unwrap(), [1.0]);
    }
}
