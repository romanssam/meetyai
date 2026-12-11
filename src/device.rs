use std::error::Error;
use std::ops::Range;
use std::time::Duration;

use wasapi::{
    AudioCaptureClient, BufferInfo, Device, DeviceCollection, DeviceEnumerator, DeviceState,
    Direction, SampleType, StreamMode, WaveFormat,
};

type DeviceResult<T> = Result<T, Box<dyn Error>>;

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

fn active_outputs() -> DeviceResult<DeviceCollection> {
    Ok(DeviceEnumerator::new()?.get_device_collection(Direction::Render)?)
}

pub fn list_outputs() -> DeviceResult<Vec<(String, String)>> {
    let _apartment = Apartment::enter()?;
    let outputs = active_outputs()?;
    let mut items = Vec::new();
    for output in &outputs {
        let output = output?;
        items.push((output.get_id()?, output.get_friendlyname()?));
    }
    Ok(items)
}

fn selected_output(id: &str) -> DeviceResult<Device> {
    let device = DeviceEnumerator::new()?
        .get_device(id)
        .map_err(|err| format!("Выбранный выход недоступен: {id} ({err})"))?;
    if device.get_direction() == Direction::Render
        && device.get_state()? == DeviceState::Active
        && device.get_id()? == id
    {
        return Ok(device);
    }
    Err(format!("Выбранный выход недоступен: {id}").into())
}

pub fn output_name(id: &str) -> DeviceResult<String> {
    let _apartment = Apartment::enter()?;
    Ok(selected_output(id)?.get_friendlyname()?)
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
            CaptureEvent::Tick | CaptureEvent::End { .. } => {}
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
    Packet {
        at: Duration,
        position: u64,
        samples: &'a [f32],
    },
    End {
        at: Duration,
    },
}

pub(super) fn from_100ns(ticks: u64) -> Duration {
    Duration::new(ticks / 10_000_000, ((ticks % 10_000_000) * 100) as u32)
}

fn clock() -> DeviceResult<Duration> {
    crate::hotkeys::now_100ns().map(from_100ns)
}

fn frame_offset(at: Duration, boundary: Duration, rate: u32, frames: u32) -> u32 {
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

struct PacketReader {
    client: AudioCaptureClient,
    bytes: Vec<u8>,
    samples: Vec<f32>,
    order: PacketOrder,
    rate: u32,
    channels: usize,
    window: Range<Duration>,
}

impl PacketReader {
    fn next(
        &mut self,
        event: &mut impl FnMut(CaptureEvent<'_>) -> DeviceResult<()>,
    ) -> DeviceResult<bool> {
        if self.client.get_next_packet_size()? == Some(0) {
            return Ok(false);
        }
        let (frames, info) = self.client.read_from_device(&mut self.bytes)?;
        if frames == 0 {
            return Ok(false);
        }
        let at = self.order.accept(info, frames)?;
        let first = frame_offset(at, self.window.start, self.rate, frames);
        let end = frame_offset(at, self.window.end, self.rate, frames);
        if first < end {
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
}

pub fn capture_events(
    id: &str,
    stopped: impl Fn() -> bool,
    duration: Duration,
    mut event: impl FnMut(CaptureEvent<'_>) -> DeviceResult<()>,
) -> DeviceResult<()> {
    if stopped() || duration.is_zero() {
        return Ok(());
    }
    let _apartment = Apartment::enter()?;
    let output = selected_output(id)?;
    let mut client = output.get_iaudioclient()?;
    let mix = client.get_mixformat()?;
    let rate = mix.get_samplespersec();
    let channels = usize::from(mix.get_nchannels());
    if channels == 0 || rate == 0 {
        return Err("Windows вернула пустой формат выхода".into());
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
    let bytes = vec![0; client.get_buffer_size()? as usize * channels * 4];
    if stopped() {
        return Ok(());
    }
    let at = clock()?;
    let deadline = at
        .checked_add(duration)
        .ok_or("Недопустимая длительность захвата")?;
    let mut reader = PacketReader {
        client: capture_client,
        bytes,
        samples: Vec::new(),
        order: PacketOrder::default(),
        rate,
        channels,
        window: at..deadline,
    };
    client.start_stream()?;
    let read_result = (|| -> DeviceResult<()> {
        event(CaptureEvent::Ready { rate, channels, at })?;
        while !stopped() {
            let now = clock()?;
            if now >= deadline {
                break;
            }
            event(CaptureEvent::Tick)?;
            if stopped() {
                break;
            }
            if !reader.next(&mut event)? {
                std::thread::sleep(Duration::from_millis(5).min(deadline.saturating_sub(clock()?)));
            }
        }
        Ok(())
    })();
    let stop_result = client.stop_stream();
    read_result?;
    stop_result?;
    if !stopped() {
        while !stopped() && reader.next(&mut event)? {}
        if !stopped() {
            event(CaptureEvent::End { at: deadline })?;
        }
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
