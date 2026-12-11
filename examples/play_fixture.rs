#[cfg(windows)]
mod fixture {
    use std::error::Error;
    use std::io::Read;
    use std::path::Path;
    use std::time::{Duration, Instant};

    use sha2::{Digest, Sha256};
    use wasapi::{
        Device, DeviceEnumerator, DeviceState, Direction, SampleType, StreamMode, WaveFormat,
    };
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Media::Audio::{
        AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2, ISimpleAudioVolume,
    };
    use windows::Win32::System::Com::CLSCTX_ALL;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::core::{Interface, PWSTR};

    const HASH: [u8; 32] = [
        0x98, 0x0b, 0x43, 0x27, 0xe6, 0x84, 0x72, 0x58, 0x59, 0xe4, 0x37, 0xf0, 0x5d, 0x15, 0xdf,
        0xa4, 0xec, 0x8a, 0xfb, 0x99, 0x4e, 0xf2, 0xe8, 0xfb, 0x35, 0x63, 0x65, 0xaf, 0x76, 0x54,
        0x7c, 0x41,
    ];
    type Result<T> = std::result::Result<T, Box<dyn Error>>;

    fn fixture_bytes(path: &Path) -> Result<Vec<u8>> {
        if path.file_name().and_then(|n| n.to_str()) != Some("0.wav") {
            return Err("Разрешён только лабораторный 0.wav".into());
        }
        let mut file = Vec::new();
        std::fs::File::open(path)?
            .take(101_805)
            .read_to_end(&mut file)?;
        if Sha256::digest(&file).as_slice() != HASH {
            return Err("SHA-256 файла не совпадает с разрешённым 0.wav".into());
        }
        let mut reader = hound::WavReader::new(&file[..])?;
        reader
            .samples::<i16>()
            .map(|sample| sample.map(i16::to_le_bytes))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map(Vec::into_flattened)
            .map_err(Into::into)
    }

    fn output(id: &str) -> Result<Device> {
        let device = DeviceEnumerator::new()?.get_device(id)?;
        if device.get_id()? != id
            || device.get_direction() != Direction::Render
            || device.get_state()? != DeviceState::Active
        {
            return Err("Указанный ID не соответствует активному выходу Windows".into());
        }
        Ok(device)
    }

    fn process_basename(pid: u32) -> Option<String> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let mut path = vec![0_u16; 32_768];
        let mut len = path.len() as u32;
        let read = unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(path.as_mut_ptr()),
                &mut len,
            )
        };
        unsafe { CloseHandle(handle) }.ok()?;
        read.ok()?;
        let path = String::from_utf16_lossy(&path[..len as usize]);
        Some(Path::new(&path).file_name()?.to_string_lossy().into_owned())
    }

    fn idle(device: &Device) -> Result<()> {
        let manager: IAudioSessionManager2 =
            unsafe { device.as_immdevice().Activate(CLSCTX_ALL, None) }?;
        let sessions = unsafe { manager.GetSessionEnumerator() }?;
        let mut audible_session = false;
        for i in 0..unsafe { sessions.GetCount() }? {
            let session = unsafe { sessions.GetSession(i) }?;
            if unsafe { session.GetState() }? != AudioSessionStateActive {
                continue;
            }
            let control: IAudioSessionControl2 = session.cast()?;
            let name = unsafe { control.GetProcessId() }
                .ok()
                .and_then(process_basename)
                .unwrap_or_else(|| "неизвестный процесс".into());
            let volume: ISimpleAudioVolume = session.cast()?;
            let muted = unsafe { volume.GetMute() }?.as_bool();
            let zero = unsafe { volume.GetMasterVolume() }? == 0.0;
            eprintln!("Активен {name}, mute={muted}, volume_zero={zero}");
            audible_session |= !muted && !zero;
        }
        if audible_session {
            return Err("На выбранном выходе уже активен аудиосеанс с ненулевой громкостью".into());
        }
        println!("Сейчас нет активных аудиосеансов с включённым звуком");
        Ok(())
    }

    fn play(device: &Device, data: &[u8]) -> Result<()> {
        let mut client = device.get_iaudioclient()?;
        let format = WaveFormat::new(16, 16, SampleType::Int, 8000, 1, None);
        client.initialize_client(
            &format,
            Direction::Render,
            StreamMode::PollingShared {
                autoconvert: true,
                buffer_duration_hns: 1_000_000,
            },
            None,
        )?;
        let writer = client.get_audiorenderclient()?;
        let mut cursor = data.len().min(client.get_buffer_size()? as usize * 2);
        if cursor == 0 {
            return Err("Пустой буфер устройства или тестового сигнала".into());
        }
        writer.write_to_device(&data[..cursor], None)?;
        client.start_stream()?;
        let start = Instant::now();
        let result = (|| -> Result<()> {
            while cursor < data.len() || client.get_current_padding()? > 0 {
                if start.elapsed() >= Duration::from_secs(12) {
                    return Err("Время воспроизведения и опустошения буфера истекло".into());
                }
                if cursor < data.len() {
                    let free = client.get_available_space_in_frames()? as usize;
                    let end = data.len().min(cursor + free * 2);
                    writer.write_to_device(&data[cursor..end], None)?;
                    cursor = end;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        })();
        let stopped = client.stop_stream();
        result?;
        stopped?;
        println!("Передано кадров: {}. Буфер опустел", data.len() / 2);
        Ok(())
    }

    fn run() -> Result<()> {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        match args.as_slice() {
            [mode, id] if mode == "idle" => idle(&output(id.to_str().ok_or("Неверный ID")?)?),
            [mode, id] if mode == "silence" => {
                play(&output(id.to_str().ok_or("Неверный ID")?)?, &[0; 16_000])
            }
            [mode, id, path] if mode == "play" => {
                let data = fixture_bytes(Path::new(path))?;
                play(&output(id.to_str().ok_or("Неверный ID")?)?, &data)
            }
            _ => Err(
                "Использование: play_fixture idle <ID> | silence <ID> | play <ID> <0.wav>".into(),
            ),
        }
    }

    pub fn main() -> Result<()> {
        wasapi::initialize_mta().ok()?;
        let result = run();
        unsafe { wasapi::deinitialize() };
        result
    }
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    fixture::main()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Нужен Windows WASAPI");
    std::process::exit(1);
}
