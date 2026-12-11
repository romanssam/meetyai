use std::error::Error;
use std::marker::PhantomData;
use std::rc::Rc;

use windows::Win32::Foundation::ERROR_HOTKEY_ALREADY_REGISTERED;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::WindowsProgramming::QueryInterruptTimePrecise;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_F9, VK_F10,
};
use windows::Win32::UI::WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW, WM_HOTKEY, WM_QUIT};

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
#[repr(i32)]
pub enum Shortcut {
    Lookback = 1,
    Manual = 2,
}

impl Shortcut {
    fn register(self) -> Result<Registration, Box<dyn Error>> {
        let (key, label) = match self {
            Self::Lookback => (VK_F9, "Ctrl+Alt+F9"),
            Self::Manual => (VK_F10, "Ctrl+Alt+F10"),
        };
        unsafe {
            RegisterHotKey(
                None,
                self as i32,
                MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                u32::from(key.0),
            )
        }
        .map_err(|error| registration_error(label, error))?;
        Ok(Registration(self, PhantomData))
    }
}

fn registration_error(label: &str, error: windows::core::Error) -> String {
    if error.code() == ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult() {
        format!("Сочетание {label} уже занято. Освободите его и повторите запуск")
    } else {
        format!("Не удалось зарегистрировать {label}: {error}")
    }
}

struct Registration(Shortcut, PhantomData<Rc<()>>);

impl Drop for Registration {
    fn drop(&mut self) {
        let _ = unsafe { UnregisterHotKey(None, self.0 as i32) };
    }
}

fn register_pair<T, E>(mut register: impl FnMut(Shortcut) -> Result<T, E>) -> Result<[T; 2], E> {
    Ok([register(Shortcut::Lookback)?, register(Shortcut::Manual)?])
}

pub fn now_100ns() -> Result<u64, Box<dyn Error>> {
    let (mut frequency, mut counter) = (0, 0);
    unsafe {
        QueryPerformanceFrequency(&mut frequency)?;
        QueryPerformanceCounter(&mut counter)?;
    }
    Ok((u128::try_from(counter)? * 10_000_000 / u128::try_from(frequency)?).try_into()?)
}

struct MessageClock {
    uptime_100ns: u64,
    qpc_100ns: u64,
}

impl MessageClock {
    fn sample() -> Result<Self, Box<dyn Error>> {
        let before = now_100ns()?;
        let uptime_100ns = unsafe { QueryInterruptTimePrecise() };
        Ok(Self {
            uptime_100ns,
            qpc_100ns: before.midpoint(now_100ns()?),
        })
    }

    fn qpc(&self, uptime_ms: u64) -> u64 {
        let time = i128::from(self.qpc_100ns) + i128::from(uptime_ms) * 10_000
            - i128::from(self.uptime_100ns);
        time.clamp(0, u64::MAX.into()) as u64
    }
}

fn extend_tick(tick: u32, reference_ms: u64) -> u64 {
    reference_ms.saturating_add_signed(i64::from(tick.wrapping_sub(reference_ms as u32) as i32))
}

fn next_message() -> Result<Option<MSG>, Box<dyn Error>> {
    let mut message = MSG::default();
    let found = unsafe { PeekMessageW(&mut message, None, WM_HOTKEY, WM_HOTKEY, PM_REMOVE) };
    if found.as_bool() && message.message == WM_QUIT {
        return Err("Windows завершила очередь глобальных сочетаний".into());
    }
    Ok(found.as_bool().then_some(message))
}

pub struct HotkeyBatch {
    pub before: u64,
    pub events: Vec<(u64, Shortcut)>,
}

pub struct Hotkeys {
    _registered: [Registration; 2],
    clock: MessageClock,
}

impl Hotkeys {
    pub fn register() -> Result<Self, Box<dyn Error>> {
        let clock = MessageClock::sample()?;
        while next_message()?.is_some() {}
        Ok(Self {
            _registered: register_pair(Shortcut::register)?,
            clock,
        })
    }

    pub fn drain(&self) -> Result<HotkeyBatch, Box<dyn Error>> {
        let tick_before = unsafe { GetTickCount64() };
        let mut events = Vec::new();
        while let Some(message) = next_message()? {
            let shortcut = match message.wParam.0 {
                id if id == Shortcut::Lookback as usize => Shortcut::Lookback,
                id if id == Shortcut::Manual as usize => Shortcut::Manual,
                _ => continue,
            };
            let tick = extend_tick(message.time, tick_before);
            events.push((self.clock.qpc(tick), shortcut));
        }
        events.sort_by_key(|&(at, _)| at);
        Ok(HotkeyBatch {
            events,
            before: self.clock.qpc(tick_before),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn message_time_survives_tick_wrap_and_a_late_poll() {
        let wrap = 1_u64 << 32;
        let clock = MessageClock {
            uptime_100ns: wrap * 10_000 + 73,
            qpc_100ns: 90_000_073,
        };
        for reference in [wrap - 1, wrap + 7, wrap + 8_000] {
            assert_eq!(clock.qpc(extend_tick(u32::MAX, reference)), 89_990_000);
            assert_eq!(clock.qpc(extend_tick(2, reference)), 90_020_000);
        }
    }

    #[test]
    fn occupied_second_key_releases_first_and_reports_the_combination() {
        struct Guard<'a>(&'a Cell<bool>);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let registered = Cell::new(false);
        let result = register_pair(|shortcut| match shortcut {
            Shortcut::Lookback => {
                registered.set(true);
                Ok(Guard(&registered))
            }
            Shortcut::Manual => {
                assert!(registered.get());
                let busy = windows::core::Error::from_hresult(
                    ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult(),
                );
                Err(registration_error("Ctrl+Alt+F10", busy))
            }
        });
        assert!(!registered.get());
        let Err(error) = result else {
            panic!("second key was occupied")
        };
        assert!(error.contains("Ctrl+Alt+F10 уже занято"));
    }

    #[test]
    #[ignore = "briefly registers both Windows shortcuts; does not generate keyboard input"]
    fn windows_refuses_an_occupied_shortcut_and_releases_the_first() {
        use std::sync::mpsc::sync_channel;
        let (ready, held) = sync_channel(0);
        let (release, finished) = sync_channel::<()>(0);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let _key = Shortcut::Manual.register().unwrap();
                ready.send(()).unwrap();
                let _ = finished.recv();
            });
            held.recv().unwrap();
            let result = Hotkeys::register();
            drop(release);
            let error = result.err().expect("the other thread holds Ctrl+Alt+F10");
            assert!(
                error.to_string().contains("Ctrl+Alt+F10 уже занято"),
                "{error}"
            );
            let _key = Shortcut::Lookback.register().unwrap();
        });
        let _pair = Hotkeys::register().unwrap();
    }
}
