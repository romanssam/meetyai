use std::error::Error;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use hound::{SampleFormat, WavReader};
use sherpa_onnx::{OnlineRecognizer, OnlineRecognizerConfig, OnlineStream};

const RATE: i32 = 8000;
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
    let stream = asr.create_stream();
    stream.accept_waveform(RATE, &[0.0; 4000]);
    eprintln!(
        "sherpa-onnx {} / T-one / CPU, {total} отсчётов, {RATE} Гц",
        sherpa_onnx::version()
    );
    let start = Instant::now();
    let mut samples = reader.samples::<i16>();
    let mut sent = 0;
    let mut previous = String::new();
    let mut output = io::stdout().lock();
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
        stream.accept_waveform(RATE, &block);
        let text = current_text(&asr, &stream)?;
        if !text.is_empty() && text != previous {
            writeln!(output, "partial {sent}/{total} {text}")?;
            output.flush()?;
        }
        previous = text;
    }

    stream.accept_waveform(RATE, &[0.0; 6400]);
    stream.input_finished();
    let text = current_text(&asr, &stream)?;
    if text.trim().is_empty() {
        eprintln!("Речь не найдена");
        writeln!(output, "final")?;
    } else {
        writeln!(output, "final {}", text.trim())?;
    }
    Ok(())
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [model, wav] = args.as_slice() else {
        return Err("Использование: meetyai <каталог модели> <файл.wav>".into());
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
