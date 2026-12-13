use std::error::Error;
use std::path::Path;

use sherpa_onnx::{OnlineRecognizer, OnlineRecognizerConfig, OnlineStream};

const RATE: i32 = crate::SAMPLE_RATE as i32;
pub const CHUNK: usize = 1600;

fn model_file(dir: &Path, name: &str) -> Result<String, Box<dyn Error>> {
    let path = dir.join(name);
    if !path.is_file() {
        return Err(format!("Не найден файл модели: {}", path.display()).into());
    }
    Ok(path
        .to_str()
        .ok_or("Путь к модели не представим в UTF-8")?
        .to_owned())
}

pub fn recognizer(dir: &Path) -> Result<OnlineRecognizer, Box<dyn Error>> {
    let mut config = OnlineRecognizerConfig::default();
    config.feat_config.sample_rate = RATE;
    config.model_config.t_one_ctc.model = Some(model_file(dir, "model.onnx")?);
    config.model_config.tokens = Some(model_file(dir, "tokens.txt")?);
    config.model_config.provider = Some("cpu".into());
    config.model_config.num_threads = 2;
    config.decoding_method = Some("greedy_search".into());
    config.enable_endpoint = true;
    config.rule1_min_trailing_silence = 2.4;
    config.rule2_min_trailing_silence = 1.2;
    config.rule3_min_utterance_length = f32::MAX;
    OnlineRecognizer::create(&config).ok_or_else(|| "Не удалось загрузить модель T-one".into())
}

fn current_text(asr: &OnlineRecognizer, stream: &OnlineStream) -> Result<String, Box<dyn Error>> {
    while asr.is_ready(stream) {
        asr.decode(stream);
    }
    Ok(asr
        .get_result(stream)
        .ok_or("Движок не вернул результат")?
        .text)
}

pub struct Speech<'a> {
    stream: OnlineStream,
    asr: &'a OnlineRecognizer,
    previous: String,
    pub sent: u64,
}

impl<'a> Speech<'a> {
    pub fn new(asr: &'a OnlineRecognizer) -> Self {
        let stream = asr.create_stream();
        stream.accept_waveform(RATE, &[0.0; 4000]);
        Self {
            stream,
            asr,
            previous: String::new(),
            sent: 0,
        }
    }

    pub fn feed(&mut self, samples: &[f32]) -> Result<Option<(u64, &str)>, Box<dyn Error>> {
        if samples.is_empty() {
            return Ok(None);
        }
        self.stream.accept_waveform(RATE, samples);
        self.sent += samples.len() as u64;
        let text = current_text(self.asr, &self.stream)?;
        let changed = !text.is_empty() && text != self.previous;
        self.previous = text;
        Ok(changed.then_some((self.sent, self.previous.as_str())))
    }

    pub fn finish(self) -> Result<String, Box<dyn Error>> {
        self.stream.accept_waveform(RATE, &[0.0; 6400]);
        self.stream.input_finished();
        current_text(self.asr, &self.stream)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Update {
    pub id: u64,
    pub text: String,
    pub final_text: bool,
}

pub struct Transcript<'a> {
    speech: Speech<'a>,
    pending: Vec<f32>,
    id: u64,
}

impl<'a> Transcript<'a> {
    pub fn new(asr: &'a OnlineRecognizer) -> Self {
        Self {
            speech: Speech::new(asr),
            pending: Vec::with_capacity(CHUNK),
            id: 1,
        }
    }

    pub fn push(&mut self, mut samples: &[f32]) -> Result<Vec<Update>, Box<dyn Error>> {
        let mut updates = Vec::new();
        while !samples.is_empty() {
            let count = samples.len().min(CHUNK - self.pending.len());
            let (next, rest) = samples.split_at(count);
            self.pending.extend_from_slice(next);
            samples = rest;
            if self.pending.len() == CHUNK {
                self.decode_pending(&mut updates)?;
            }
        }
        Ok(updates)
    }

    fn decode_pending(&mut self, updates: &mut Vec<Update>) -> Result<(), Box<dyn Error>> {
        if let Some((_, text)) = self.speech.feed(&self.pending)?
            && !text.trim().is_empty()
        {
            updates.push(Update {
                id: self.id,
                text: text.trim().to_owned(),
                final_text: false,
            });
        }
        self.pending.clear();
        if self.speech.asr.is_endpoint(&self.speech.stream) {
            let text = std::mem::take(&mut self.speech.previous);
            self.speech.asr.reset(&self.speech.stream);
            self.speech.sent = 0;
            self.complete(text, updates);
        }
        Ok(())
    }

    fn complete(&mut self, text: String, updates: &mut Vec<Update>) {
        if !text.trim().is_empty() {
            updates.push(Update {
                id: self.id,
                text: text.trim().to_owned(),
                final_text: true,
            });
            self.id += 1;
        }
    }

    pub fn pause(&mut self) -> Result<Vec<Update>, Box<dyn Error>> {
        let mut updates = Vec::new();
        if !self.pending.is_empty() {
            self.decode_pending(&mut updates)?;
        }
        if self.speech.sent != 0 {
            let next = Speech::new(self.speech.asr);
            let text = std::mem::replace(&mut self.speech, next).finish()?;
            self.complete(text, &mut updates);
        }
        Ok(updates)
    }
}

pub fn decode_clip(
    asr: &OnlineRecognizer,
    mut samples: impl Iterator<Item = f32>,
    stopped: impl Fn() -> bool,
) -> Result<Option<String>, Box<dyn Error>> {
    if stopped() {
        return Ok(None);
    }
    let mut speech = Speech::new(asr);
    let mut block = Vec::with_capacity(CHUNK);
    while !stopped() {
        block.extend(samples.by_ref().take(CHUNK));
        if block.is_empty() {
            return Ok(Some(speech.finish()?));
        }
        speech.feed(&block)?;
        block.clear();
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires local T-one and its 0.wav; no audio devices"]
    fn real_wav_updates_during_speech_then_new_id_after_silence() {
        let model = std::env::var_os("MEETYAI_TEST_MODEL").unwrap();
        let path = Path::new(&model);
        let asr = recognizer(path).unwrap();
        let input: Vec<f32> = hound::WavReader::open(path.join("0.wav"))
            .unwrap()
            .samples::<i16>()
            .map(|sample| f32::from(sample.unwrap()) / 32768.0)
            .collect();
        let mut transcript = Transcript::new(&asr);
        let silence = vec![0.0; crate::SAMPLE_RATE as usize * 3];
        assert!(transcript.push(&silence).unwrap().is_empty());

        let mut previous_id = 0;
        for pass in 1..=2 {
            let mut partial = None;
            let mut finals = Vec::new();
            for (index, packet) in input.chunks(319).enumerate() {
                let sent = ((index + 1) * 319).min(input.len());
                for update in transcript.push(packet).unwrap() {
                    println!("pass={pass} samples={sent} {update:?}");
                    if update.final_text {
                        finals.push(update);
                    } else if sent < input.len() / 2 && partial.is_none() {
                        partial = Some(update);
                    }
                }
            }
            for update in transcript.push(&silence).unwrap() {
                println!("pass={pass} trailing silence {update:?}");
                if update.final_text {
                    finals.push(update);
                }
            }
            let partial = partial.expect("partial during the first half of the speech");
            assert!(partial.id > previous_id);
            let same_row = finals.iter().find(|u| u.id == partial.id).unwrap();
            assert!(same_row.text.len() > partial.text.len());
            assert!(same_row.text.to_lowercase().contains("сейчас"));
            assert!(finals.last().unwrap().text.to_lowercase().contains("жду"));
            previous_id = finals.last().unwrap().id;
        }
        assert!(transcript.pause().unwrap().is_empty());
        assert!(transcript.pause().unwrap().is_empty());

        let mut after_gap = Transcript::new(&asr);
        let partials = after_gap.push(&input[..input.len() / 2]).unwrap();
        let last_partial = partials.last().unwrap();
        assert!(!last_partial.final_text);
        let closed = after_gap.pause().unwrap();
        let final_update = closed.last().unwrap();
        assert!(final_update.final_text);
        assert_eq!(final_update.id, last_partial.id);
        assert!(after_gap.pause().unwrap().is_empty());
    }
}
