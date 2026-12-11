use std::error::Error;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use hound::{SampleFormat, WavReader};
use meetyai::speech::{CHUNK, Speech, recognizer};

#[cfg(windows)]
use meetyai::{device, hotkeys, normalize, selection};
#[cfg(windows)]
mod live;
#[cfg(windows)]
mod select_live;

const RATE: i32 = meetyai::SAMPLE_RATE as i32;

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
