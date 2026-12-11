use std::error::Error;
use std::time::{Duration, Instant};

use wasapi::{
    Device, DeviceCollection, DeviceEnumerator, DeviceState, Direction, SampleType, StreamMode,
    WaveFormat,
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
    let reader = client.get_audiocaptureclient()?;
    let bytes_per_frame = channels * 4;
    let mut bytes = vec![0; client.get_buffer_size()? as usize * bytes_per_frame];
    let mut samples = Vec::with_capacity(bytes.len() / 4);
    if stopped() || duration.is_zero() {
        return Ok(());
    }
    client.start_stream()?;
    let start = Instant::now();
    let active = || !stopped() && start.elapsed() < duration;
    ready(rate, channels);
    let read_result = (|| -> DeviceResult<()> {
        let mut received_audio = false;
        while active() {
            if reader.get_next_packet_size()? == Some(0) {
                std::thread::sleep(
                    Duration::from_millis(5).min(duration.saturating_sub(start.elapsed())),
                );
                continue;
            }
            let (frames, info) = reader.read_from_device(&mut bytes)?;
            if frames == 0 {
                continue;
            }
            if received_audio && info.flags.data_discontinuity {
                return Err("WASAPI сообщил о потере аудиоданных. Захват остановлен".into());
            }
            received_audio = true;
            samples.clear();
            let len = frames as usize * bytes_per_frame;
            samples.extend(
                bytes[..len]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .copied()
                    .map(f32::from_le_bytes),
            );
            if active() {
                packet(&samples)?;
            }
        }
        Ok(())
    })();
    let stopped = client.stop_stream();
    read_result?;
    Ok(stopped?)
}

#[cfg(test)]
mod diagnostics {
    #[test]
    fn reports_the_wasapi_error_from_physical_removal() {
        let code = windows::Win32::Media::Audio::AUDCLNT_E_DEVICE_INVALIDATED;
        let err = wasapi::WasapiError::Windows(windows::core::Error::from_hresult(code));
        assert!(super::capture_error(&err).contains("Выбранный выход потерян"));
    }
}
