use meetyai::device::{CaptureControl, CaptureEvent, Source};
use std::error::Error;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[cfg(not(feature = "wav-fixture"))]
pub fn devices(source: Source) -> Result<Vec<(String, String)>> {
    meetyai::device::list_devices(source)
}
#[cfg(not(feature = "wav-fixture"))]
pub fn capture(
    source: Source,
    id: &str,
    control: impl Fn() -> CaptureControl,
    event: impl FnMut(CaptureEvent<'_>) -> Result<()>,
) -> Result<()> {
    meetyai::device::capture_source(source, id, control, event)
}

#[cfg(feature = "wav-fixture")]
pub fn devices(source: Source) -> Result<Vec<(String, String)>> {
    Ok(vec![(
        super::source_id(source).into(),
        format!("WAV · {}", source.label()),
    )])
}

#[cfg(feature = "wav-fixture")]
pub fn capture(
    source: Source,
    id: &str,
    control: impl Fn() -> CaptureControl,
    mut event: impl FnMut(CaptureEvent<'_>) -> Result<()>,
) -> Result<()> {
    use meetyai::device::{frame_offset, from_100ns};
    use meetyai::hotkeys::now_100ns;
    use std::time::Duration;
    const RATE: u32 = meetyai::SAMPLE_RATE;
    if id != super::source_id(source) {
        return Err("Неизвестный тестовый источник WAV".into());
    }
    let path =
        std::env::var_os("MEETYAI_TEST_WAV").ok_or("Укажите MEETYAI_TEST_WAV в тестовой сборке")?;
    let mut reader = hound::WavReader::open(path)?;
    let spec = reader.spec();
    if (
        spec.channels,
        spec.sample_rate,
        spec.bits_per_sample,
        spec.sample_format,
    ) != (1, RATE, 16, hound::SampleFormat::Int)
    {
        return Err("Для проверки нужен WAV PCM16, моно, 8 кГц".into());
    }
    let samples: Vec<f32> = reader
        .samples::<i16>()
        .map(|s| s.map(|v| f32::from(v) / 32768.0))
        .collect::<std::result::Result<_, _>>()?;
    if samples.is_empty() {
        return Err("Пустой WAV".into());
    }
    let start = from_100ns(now_100ns()?);
    event(CaptureEvent::Ready {
        rate: RATE,
        channels: 1,
        at: start,
    })?;
    let mut position = if source == Source::Microphone {
        u64::from(RATE) / 2
    } else {
        0
    };
    const BLOCK: usize = 160;
    let wait_until = |end: Duration| -> Result<Option<Duration>> {
        loop {
            match control() {
                CaptureControl::Abort => return Ok(None),
                CaptureControl::StopAt(cutoff) => return Ok(Some(end.min(cutoff))),
                CaptureControl::Running => {}
            }
            if from_100ns(now_100ns()?) >= end {
                return Ok(Some(end));
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    };
    loop {
        for block in samples.chunks(BLOCK) {
            let at = start + Duration::from_micros(position * 125);
            let end = at + Duration::from_micros(block.len() as u64 * 125);
            let Some(before) = wait_until(end)? else {
                return Ok(());
            };
            let frames = frame_offset(at, before, RATE, block.len() as u32) as usize;
            if frames > 0 {
                event(CaptureEvent::Packet {
                    at,
                    position,
                    samples: &block[..frames],
                })?;
            }
            if before < end {
                return Ok(());
            }
            position += block.len() as u64;
        }
        for _ in 0..40 {
            position += u64::from(RATE) / 20;
            let until = start + Duration::from_micros(position * 125);
            let Some(before) = wait_until(until)? else {
                return Ok(());
            };
            event(CaptureEvent::Idle { before })?;
            if before < until {
                return Ok(());
            }
        }
    }
}
