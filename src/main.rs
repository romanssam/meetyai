use std::error::Error;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use hound::{SampleFormat, WavReader};
use sherpa_onnx::{OnlineRecognizer, OnlineRecognizerConfig, OnlineStream};

#[cfg(windows)]
mod device;
#[cfg(windows)]
mod hotkeys;
#[cfg(windows)]
mod live;
#[cfg(windows)]
mod normalize;
#[cfg(windows)]
mod select_live;
#[cfg(windows)]
mod selection;

const RATE: i32 = meetyai::SAMPLE_RATE as i32;
const CHUNK: usize = 1600;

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

fn recognizer(dir: &Path) -> Result<OnlineRecognizer, Box<dyn Error>> {
    let mut config = OnlineRecognizerConfig::default();
    config.feat_config.sample_rate = RATE;
    config.model_config.t_one_ctc.model = Some(model_file(dir, "model.onnx")?);
    config.model_config.tokens = Some(model_file(dir, "tokens.txt")?);
    config.model_config.provider = Some("cpu".into());
    config.model_config.num_threads = 2;
    config.decoding_method = Some("greedy_search".into());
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

struct Speech<'a> {
    stream: OnlineStream,
    asr: &'a OnlineRecognizer,
    previous: String,
    sent: u64,
}

impl<'a> Speech<'a> {
    fn new(asr: &'a OnlineRecognizer) -> Self {
        let stream = asr.create_stream();
        stream.accept_waveform(RATE, &[0.0; 4000]);
        Self {
            stream,
            asr,
            previous: String::new(),
            sent: 0,
        }
    }

    fn feed(&mut self, samples: &[f32]) -> Result<Option<(u64, &str)>, Box<dyn Error>> {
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

    fn finish(self) -> Result<String, Box<dyn Error>> {
        self.stream.accept_waveform(RATE, &[0.0; 6400]);
        self.stream.input_finished();
        current_text(self.asr, &self.stream)
    }
}

fn print_partial(partial: Option<(u64, &str)>, total: Option<u32>) -> io::Result<()> {
    if let Some((sent, text)) = partial {
        let mut out = io::stdout().lock();
        match total {
            Some(total) => writeln!(out, "partial {sent}/{total} {text}")?,
            None => writeln!(out, "partial {sent} {text}")?,
        }
        out.flush()?;
    }
    Ok(())
}

fn print_final(text: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    if text.trim().is_empty() {
        eprintln!("Речь не найдена");
        writeln!(out, "final")
    } else {
        writeln!(out, "final {}", text.trim())
    }
}

fn transcribe(model: &Path, wav: &Path) -> Result<(), Box<dyn Error>> {
    let mut reader = WavReader::open(wav)
        .map_err(|e| format!("Не удалось прочитать WAV {}: {e}", wav.display()))?;
    let spec = reader.spec();
    if (
        spec.channels,
        spec.sample_rate,
        spec.bits_per_sample,
        spec.sample_format,
    ) != (1, RATE as u32, 16, SampleFormat::Int)
    {
        return Err(format!(
            "Ожидается моно PCM16, 8000 Гц. Получено: {} канал(а), {} Гц, {} бит, {:?}",
            spec.channels, spec.sample_rate, spec.bits_per_sample, spec.sample_format
        )
        .into());
    }

    let total = reader.duration();
    let asr = recognizer(model)?;
    let mut speech = Speech::new(&asr);
    eprintln!(
        "sherpa-onnx {} / T-one / CPU, {total} отсчётов, {RATE} Гц",
        sherpa_onnx::version()
    );
    let start = Instant::now();
    let mut samples = reader.samples::<i16>();
    let mut sent = 0;
    while sent < total {
        let block: Vec<f32> = samples
            .by_ref()
            .take(CHUNK)
            .map(|s| s.map(|v| f32::from(v) / 32768.0))
            .collect::<Result<_, _>>()
            .map_err(|e| format!("Повреждены данные WAV: {e}"))?;
        if block.is_empty() {
            return Err("Данные WAV закончились раньше указанной длины".into());
        }
        sent += block.len() as u32;
        let elapsed_audio = Duration::from_secs_f64(f64::from(sent) / f64::from(RATE));
        std::thread::sleep(elapsed_audio.saturating_sub(start.elapsed()));
        print_partial(speech.feed(&block)?, Some(total))?;
    }
    print_final(&speech.finish()?)?;
    Ok(())
}

#[cfg(windows)]
fn capture_duration(arg: &Path) -> Result<Duration, Box<dyn Error>> {
    arg.to_str()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|n| (1..=60).contains(n))
        .map(Duration::from_secs)
        .ok_or_else(|| "Длительность должна быть 1..=60 секунд".into())
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    #[cfg(windows)]
    match args.as_slice() {
        [cmd] if cmd.as_os_str() == "outputs" => return live::outputs(),
        [cmd, model, id, secs, window] if cmd.as_os_str() == "select" => {
            let seconds = capture_duration(secs)?;
            let window = match window.to_str() {
                Some("20") => Duration::from_secs(20),
                Some("30") => Duration::from_secs(30),
                _ => return Err("Окно выбора должно быть 20 или 30 секунд".into()),
            };
            return select_live::run(
                model,
                id.to_str().ok_or("Некорректный ID выхода")?,
                seconds,
                window,
            );
        }
        [cmd, model, id, secs] if cmd.as_os_str() == "loopback" => {
            let seconds = capture_duration(secs)?;
            return live::run(model, id.to_str().ok_or("Некорректный ID выхода")?, seconds);
        }
        _ => {}
    }
    let [model, wav] = args.as_slice() else {
        return Err("Использование: meetyai <каталог модели> <файл.wav> | outputs | loopback <каталог модели> <ID выхода> <секунды 1..=60> | select <каталог модели> <ID выхода> <секунды 1..=60> <20|30>".into());
    };
    transcribe(model, wav)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Ошибка: {e}");
            ExitCode::FAILURE
        }
    }
}
