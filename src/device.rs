use std::error::Error;
use std::ops::Range;
use std::time::Duration;

use wasapi::{
    AudioCaptureClient, BufferInfo, Device, DeviceEnumerator, DeviceState, Direction, SampleType,
    StreamMode, WaveFormat,
};

type DeviceResult<T> = Result<T, Box<dyn Error>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    System,
    Microphone,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "Системный звук",
            Self::Microphone => "Микрофон",
        }
    }

    fn direction(self) -> Direction {
        match self {
            Self::System => Direction::Render,
            Self::Microphone => Direction::Capture,
        }
    }
}

pub fn capture_error(error: &(dyn Error + 'static)) -> String {
    if let Some(wasapi::WasapiError::Windows(cause)) = error.downcast_ref::<wasapi::WasapiError>()
        && cause.code().0 as u32 == 0x88890004
    {
        return format!("Выбранный выход потерян или изменился ({cause})");
    }
    error.to_string()
}

struct Apartment;

impl Apartment {
    fn enter() -> DeviceResult<Self> {
        wasapi::initialize_mta().ok()?;
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { wasapi::deinitialize() };
    }
}

pub fn list_outputs() -> DeviceResult<Vec<(String, String)>> {
    list_devices(Source::System)
}

pub fn list_devices(source: Source) -> DeviceResult<Vec<(String, String)>> {
    let _apartment = Apartment::enter()?;
    let devices = DeviceEnumerator::new()?.get_device_collection(source.direction())?;
    let mut items = Vec::new();
    for device in &devices {
        let device = device?;
        items.push((device.get_id()?, device.get_friendlyname()?));
    }
    Ok(items)
}

fn selected_device(source: Source, id: &str) -> DeviceResult<Device> {
    let missing = match source {
        Source::System => "Выбранный выход недоступен",
        Source::Microphone => "Выбранный микрофон недоступен",
    };
    let device = DeviceEnumerator::new()?
        .get_device(id)
        .map_err(|err| format!("{missing}: {id} ({err})"))?;
    if device.get_direction() == source.direction()
        && device.get_state()? == DeviceState::Active
        && device.get_id()? == id
    {
        return Ok(device);
    }
    Err(format!("{missing}: {id}").into())
}

pub fn output_name(id: &str) -> DeviceResult<String> {
    let _apartment = Apartment::enter()?;
    Ok(selected_device(Source::System, id)?.get_friendlyname()?)
}

pub fn capture(
    id: &str,
    stopped: impl Fn() -> bool,
    duration: Duration,
    mut ready: impl FnMut(u32, usize),
    mut packet: impl FnMut(&[f32]) -> DeviceResult<()>,
) -> DeviceResult<()> {
    capture_events(id, stopped, duration, |event| {
        match event {
            CaptureEvent::Ready { rate, channels, .. } => ready(rate, channels),
            CaptureEvent::Packet { samples, .. } => packet(samples)?,
            CaptureEvent::Tick | CaptureEvent::Idle { .. } | CaptureEvent::End { .. } => {}
        }
        Ok(())
    })
}

pub enum CaptureEvent<'a> {
    Ready {
        rate: u32,
        channels: usize,
        at: Duration,
    },
    Tick,
    Idle {
        before: Duration,
    },
    Packet {
        at: Duration,
        position: u64,
        samples: &'a [f32],
    },
    End {
        at: Duration,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CaptureControl {
    Running,
    StopAt(Duration),
    Abort,
}

impl CaptureControl {
    fn end(self, deadline: Duration) -> Option<Duration> {
        match self {
            Self::Running => Some(deadline),
            Self::StopAt(cutoff) => Some(deadline.min(cutoff)),
            Self::Abort => None,
        }
    }
}

pub fn from_100ns(ticks: u64) -> Duration {
    Duration::new(ticks / 10_000_000, ((ticks % 10_000_000) * 100) as u32)
}

fn clock() -> DeviceResult<Duration> {
    crate::hotkeys::now_100ns().map(from_100ns)
}

pub fn frame_offset(at: Duration, boundary: Duration, rate: u32, frames: u32) -> u32 {
    (boundary.saturating_sub(at).as_nanos() * u128::from(rate))
        .div_ceil(1_000_000_000)
        .min(u128::from(frames)) as u32
}

#[derive(Default)]
struct PacketOrder {
    next_frame: Option<u64>,
    previous_time: Option<Duration>,
}

impl PacketOrder {
    fn accept(&mut self, info: BufferInfo, frames: u32) -> DeviceResult<Duration> {
        if info.flags.timestamp_error {
            return Err("WASAPI не подтвердил метку времени пакета. Захват остановлен".into());
        }
        let at = from_100ns(info.timestamp);
        if self.next_frame.is_some() && info.flags.data_discontinuity {
            return Err("WASAPI сообщил о потере аудиоданных. Захват остановлен".into());
        }
        if self.next_frame.is_some_and(|next| info.index < next)
            || self.previous_time.is_some_and(|previous| at < previous)
        {
            return Err("WASAPI вернул аудиопакеты вне очереди. Захват остановлен".into());
        }
        self.next_frame = Some(
            info.index
                .checked_add(u64::from(frames))
                .ok_or("Переполнение позиции WASAPI")?,
        );
        self.previous_time = Some(at);
        Ok(at)
    }
}

fn read_packet(
    client: &AudioCaptureClient,
    bytes: &mut [u8],
) -> DeviceResult<Option<(u32, BufferInfo)>> {
    if client.get_next_packet_size()? == Some(0) {
        return Ok(None);
    }
    let (frames, info) = client.read_from_device(bytes)?;
    Ok((frames > 0).then_some((frames, info)))
}

struct PacketReader<Read> {
    read: Read,
    bytes: Vec<u8>,
    samples: Vec<f32>,
    order: PacketOrder,
    rate: u32,
    channels: usize,
    window: Range<Duration>,
    last_data_end: Duration,
}

impl<Read> PacketReader<Read>
where
    Read: FnMut(&mut [u8]) -> DeviceResult<Option<(u32, BufferInfo)>>,
{
    fn next(
        &mut self,
        control: &impl Fn() -> CaptureControl,
        event: &mut impl FnMut(CaptureEvent<'_>) -> DeviceResult<()>,
    ) -> DeviceResult<bool> {
        let Some((frames, info)) = (self.read)(&mut self.bytes)? else {
            return Ok(false);
        };
        let Some(before) = control().end(self.window.end) else {
            return Ok(false);
        };
        if !info.flags.timestamp_error && from_100ns(info.timestamp) >= before {
            return Ok(false);
        }
        let at = self.order.accept(info, frames)?;
        let first = frame_offset(at, self.window.start, self.rate, frames);
        let end = frame_offset(at, before, self.rate, frames);
        if first < end {
            self.last_data_end = at
                + Duration::from_nanos(
                    (u64::from(end) * 1_000_000_000).div_ceil(u64::from(self.rate)),
                );
            let bytes_per_frame = self.channels * 4;
            let bytes =
                &self.bytes[first as usize * bytes_per_frame..end as usize * bytes_per_frame];
            self.samples.clear();
            self.samples.extend(
                bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .copied()
                    .map(f32::from_le_bytes),
            );
            let offset = u64::from(first) * 1_000_000_000 / u64::from(self.rate);
            event(CaptureEvent::Packet {
                at: at + Duration::from_nanos(offset),
                position: info.index + u64::from(first),
                samples: &self.samples,
            })?;
        }
        Ok(true)
    }

    fn drain(
        &mut self,
        control: &impl Fn() -> CaptureControl,
        event: &mut impl FnMut(CaptureEvent<'_>) -> DeviceResult<()>,
    ) -> DeviceResult<()> {
        while control() != CaptureControl::Abort && self.next(control, event)? {}

        Ok(())
    }
}

pub fn capture_events(
    id: &str,
    stopped: impl Fn() -> bool,
    duration: Duration,
    event: impl FnMut(CaptureEvent<'_>) -> DeviceResult<()>,
) -> DeviceResult<()> {
    let control = || {
        if stopped() {
            CaptureControl::Abort
        } else {
            CaptureControl::Running
        }
    };
    run_capture(Source::System, id, control, Some(duration), event)
}

pub fn capture_source(
    source: Source,
    id: &str,
    control: impl Fn() -> CaptureControl,
    event: impl FnMut(CaptureEvent<'_>) -> DeviceResult<()>,
) -> DeviceResult<()> {
    run_capture(source, id, control, None, event).map_err(|error| {
        if let Some(wasapi::WasapiError::Windows(cause)) = error.downcast_ref::<wasapi::WasapiError>() {
            match cause.code().0 as u32 {
                0x88890004 => return format!("{}: устройство отключено или изменилось. Выберите устройство снова.", source.label()).into(),
                0x80070005 => return format!("{}: Windows запретила доступ. Проверьте разрешения Windows и повторите запуск.", source.label()).into(),
                _ => {}
            }
        }
        format!("{}: {error}", source.label()).into()
    })
}

fn run_capture(
    source: Source,
    id: &str,
    control: impl Fn() -> CaptureControl,
    duration: Option<Duration>,
    mut event: impl FnMut(CaptureEvent<'_>) -> DeviceResult<()>,
) -> DeviceResult<()> {
    if control() != CaptureControl::Running || duration == Some(Duration::ZERO) {
        return Ok(());
    }
    let _apartment = Apartment::enter()?;
    let device = selected_device(source, id)?;
    let mut client = device.get_iaudioclient()?;
    let mix = client.get_mixformat()?;
    let rate = mix.get_samplespersec();
    let channels = usize::from(mix.get_nchannels());
    if channels == 0 || rate == 0 {
        return Err("Windows вернула пустой формат устройства".into());
    }
    let native_float = mix.get_subformat()? == SampleType::Float && mix.get_bitspersample() == 32;
    let format = if native_float {
        mix
    } else {
        WaveFormat::new(
            32,
            32,
            SampleType::Float,
            rate as usize,
            channels,
            Some(mix.get_dwchannelmask()),
        )
    };
    if format.get_blockalign() as usize != channels * 4 {
        return Err("Размер кадра WASAPI не соответствует числу каналов float32".into());
    }
    client.initialize_client(
        &format,
        Direction::Capture,
        StreamMode::PollingShared {
            autoconvert: !native_float,
            buffer_duration_hns: 1_000_000,
        },
        None,
    )?;
    let capture_client = client.get_audiocaptureclient()?;
    let buffer_frames = client.get_buffer_size()?;
    let bytes = vec![0; buffer_frames as usize * channels * 4];
    let idle_lag = match duration {
        Some(_) => Duration::ZERO,
        None => {
            Duration::from_nanos(
                (u64::from(buffer_frames) * 1_000_000_000).div_ceil(u64::from(rate)),
            ) + from_100ns(client.get_stream_latency()?.try_into()?)
        }
    };
    if control() != CaptureControl::Running {
        return Ok(());
    }
    let at = clock()?;
    let deadline = match duration {
        Some(limit) => at
            .checked_add(limit)
            .ok_or("Недопустимая длительность захвата")?,
        None => Duration::MAX,
    };
    let mut last_idle = at;
    let mut reader = PacketReader {
        read: |bytes: &mut [u8]| read_packet(&capture_client, bytes),
        bytes,
        samples: Vec::new(),
        order: PacketOrder::default(),
        rate,
        channels,
        window: at..deadline,
        last_data_end: at,
    };
    client.start_stream()?;
    let read_result = (|| -> DeviceResult<()> {
        event(CaptureEvent::Ready { rate, channels, at })?;
        while control() == CaptureControl::Running {
            let now = clock()?;
            if now >= deadline {
                break;
            }
            event(CaptureEvent::Tick)?;
            if control() != CaptureControl::Running {
                break;
            }
            if !reader.next(&control, &mut event)? {
                let before = now.saturating_sub(idle_lag);
                if duration.is_none()
                    && before.saturating_sub(last_idle.max(reader.last_data_end))
                        >= Duration::from_millis(50)
                {
                    event(CaptureEvent::Idle { before })?;
                    last_idle = before;
                }
                std::thread::sleep(Duration::from_millis(5).min(deadline.saturating_sub(clock()?)));
            }
        }
        Ok(())
    })();
    let stop_result = client.stop_stream();
    read_result?;
    stop_result?;
    reader.drain(&control, &mut event)?;
    if duration.is_some() && control() == CaptureControl::Running {
        event(CaptureEvent::End { at: deadline })?;
    }
    Ok(())
}

#[cfg(test)]
mod diagnostics {
    use super::*;

    #[test]
    fn stopped_or_zero_length_never_opens_a_device() {
        for (stopped, duration) in [(true, Duration::from_secs(1)), (false, Duration::ZERO)] {
            capture_events(
                "absent-output",
                || stopped,
                duration,
                |_| panic!("unexpected capture"),
            )
            .unwrap();
        }
        for source in [Source::System, Source::Microphone] {
            capture_source(
                source,
                "absent",
                || CaptureControl::Abort,
                |_| panic!("unexpected capture"),
            )
            .unwrap();
        }
    }

    #[test]
    fn trims_frames_to_the_half_open_capture_window() {
        let at = from_100ns(12_345_678);
        let rate = 48_000;
        let frame = |ns| frame_offset(at, at + Duration::from_nanos(ns), rate, 480);
        assert_eq!(frame(0), 0);
        assert_eq!(frame(1), 1);
        assert_eq!(frame(62_500), 3);
        assert_eq!(frame(62_501), 4);
        assert_eq!(frame(12_000_000), 480);
    }

    #[test]
    fn drain_uses_the_next_packet_timestamp_even_if_nominal_frames_cover_stop() {
        let mut packets = [9_900_000u64, 9_999_500, 10_099_500]
            .into_iter()
            .enumerate();
        let mut reader = PacketReader {
            read: |_: &mut [u8]| {
                Ok(packets.next().map(|(index, timestamp)| {
                    let mut info = BufferInfo::none();
                    info.index = index as u64 * 80;
                    info.timestamp = timestamp;
                    info.flags.data_discontinuity = index == 2;
                    (80, info)
                }))
            },
            bytes: vec![0; 80 * 4],
            samples: Vec::new(),
            order: PacketOrder::default(),
            rate: 8000,
            channels: 1,
            window: Duration::ZERO..Duration::MAX,
            last_data_end: Duration::ZERO,
        };
        let mut spans = Vec::new();
        reader
            .drain(
                &|| CaptureControl::StopAt(from_100ns(9_999_800)),
                &mut |event| {
                    if let CaptureEvent::Packet {
                        position, samples, ..
                    } = event
                    {
                        spans.push((position, samples.len()));
                    }
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(spans, [(0, 80), (80, 1)]);
    }

    #[test]
    fn drain_respects_the_stop_time_deadline_and_immediate_abort() {
        use std::cell::Cell;

        let ms = Duration::from_millis;
        let stop = CaptureControl::StopAt(ms(999));
        for (initial, deadline, abort_after_packet, expected) in [
            (stop, Duration::MAX, false, 72),
            (CaptureControl::Running, ms(999), false, 72),
            (CaptureControl::Abort, Duration::MAX, false, 0),
            (stop, Duration::MAX, true, 40),
        ] {
            let control = Cell::new(initial);
            let mut packets = (0..3_u32).map(|index| {
                let mut info = BufferInfo::none();
                info.timestamp = (990 + u64::from(index) * 5) * 10_000;
                info.index = u64::from(index) * 40;
                info.flags.data_discontinuity = index == 2;
                info
            });
            let reads = Cell::new(0);
            let mut reader = PacketReader {
                read: |bytes: &mut [u8]| {
                    reads.set(reads.get() + 1);
                    let Some(info) = packets.next() else {
                        return Ok(None);
                    };
                    for (frame, sample) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        sample.copy_from_slice(&((info.index + frame as u64) as f32).to_le_bytes());
                    }
                    Ok(Some((40, info)))
                },
                bytes: vec![0; 40 * 4],
                samples: Vec::new(),
                order: PacketOrder::default(),
                rate: 8_000,
                channels: 1,
                window: Duration::ZERO..deadline,
                last_data_end: Duration::ZERO,
            };
            let mut received = Vec::new();
            reader
                .drain(&|| control.get(), &mut |event| {
                    let CaptureEvent::Packet {
                        at,
                        position,
                        samples,
                    } = event
                    else {
                        panic!("expected a packet");
                    };
                    assert_eq!(position, received.len() as u64);
                    assert_eq!(at, ms(990) + Duration::from_micros(position * 125));
                    received.extend_from_slice(samples);
                    if abort_after_packet {
                        control.set(CaptureControl::Abort);
                    }
                    Ok(())
                })
                .unwrap();
            assert_eq!(
                received,
                (0..expected)
                    .map(|sample| sample as f32)
                    .collect::<Vec<_>>()
            );
            if initial == CaptureControl::Abort {
                assert_eq!(reads.get(), 0);
            }
            if abort_after_packet {
                assert_eq!(reads.get(), 1);
            }
        }
    }

    #[test]
    fn accepts_initial_discontinuity_and_silent_frames_but_rejects_loss_or_invalid_timestamps() {
        let mut packet = BufferInfo::none();
        packet.flags.data_discontinuity = true;
        packet.flags.silent = true;
        packet.index = 100;
        packet.timestamp = 1234;
        let mut order = PacketOrder::default();
        assert_eq!(
            order.accept(packet, 48).unwrap(),
            Duration::from_nanos(123400)
        );
        packet.index = 148;
        assert!(
            order
                .accept(packet, 48)
                .unwrap_err()
                .to_string()
                .contains("потере")
        );
        packet.flags.data_discontinuity = false;
        packet.flags.timestamp_error = true;
        assert!(
            order
                .accept(packet, 48)
                .unwrap_err()
                .to_string()
                .contains("метку времени")
        );
        packet.flags.timestamp_error = false;
        packet.timestamp = 1200;
        assert!(
            order
                .accept(packet, 48)
                .unwrap_err()
                .to_string()
                .contains("очереди")
        );
        packet.timestamp = 12400;
        packet.index = 147;
        assert!(
            order
                .accept(packet, 48)
                .unwrap_err()
                .to_string()
                .contains("очереди")
        );
        packet.index = 300;
        assert_eq!(
            order.accept(packet, 10).unwrap(),
            Duration::from_nanos(1_240_000)
        );
    }

    #[test]
    fn reports_the_wasapi_error_from_physical_removal() {
        let code = windows::Win32::Media::Audio::AUDCLNT_E_DEVICE_INVALIDATED;
        let err = wasapi::WasapiError::Windows(windows::core::Error::from_hresult(code));
        assert!(super::capture_error(&err).contains("Выбранный выход потерян"));
    }
}
