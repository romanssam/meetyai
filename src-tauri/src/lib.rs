use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use meetyai::device::Source;
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

mod input;
mod session;

#[derive(Deserialize)]
pub(crate) struct Config {
    output: String,
    microphone: Option<String>,
    lookback: u64,
    model: String,
}

impl Config {
    fn model_dir(&self) -> Result<PathBuf, String> {
        if !self.model.trim().is_empty() {
            return Ok(self.model.trim().into());
        }
        if let Some(path) = std::env::var_os("MEETYAI_MODEL_DIR").filter(|v| !v.is_empty()) {
            return Ok(path.into());
        }
        std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|p| p.join("model")))
            .filter(|path| path.join("model.onnx").is_file())
            .ok_or_else(|| {
                "Укажите папку локальной модели T-one в настройках и нажмите «Начать».".into()
            })
    }

    fn validate(&self) -> Result<(), String> {
        if self.output.is_empty() {
            return Err("Выберите выход Windows.".into());
        }
        if self.microphone.as_deref() == Some("") {
            return Err("Выберите микрофон или выключите его.".into());
        }
        if !matches!(self.lookback, 20 | 30) {
            return Err("Выберите интервал 20 или 30 секунд.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum Event {
    Status {
        state: &'static str,
        message: String,
    },
    Line {
        source: &'static str,
        id: u64,
        text: String,
        final_text: bool,
    },
    Manual {
        open: bool,
        at_ms: u64,
    },
    Selection {
        id: u64,
        start_ms: u64,
        end_ms: u64,
        source: &'static str,
        text: String,
    },
    Notice {
        message: String,
    },
}

fn source_id(source: Source) -> &'static str {
    match source {
        Source::System => "system",
        Source::Microphone => "microphone",
    }
}

#[derive(Serialize)]
struct Device {
    id: String,
    name: String,
}

#[derive(Serialize)]
struct Devices {
    outputs: Vec<Device>,
    inputs: Vec<Device>,
    warnings: Vec<String>,
}

fn list_sources(
    mut list: impl FnMut(Source) -> Result<Vec<(String, String)>, Box<dyn std::error::Error>>,
) -> Devices {
    let mut warnings = Vec::new();
    let mut get = |source: Source| match list(source) {
        Ok(items) => items
            .into_iter()
            .map(|(id, name)| Device { id, name })
            .collect(),
        Err(error) => {
            warnings.push(format!(
                "{}: {error}. Обновите список устройств.",
                source.label()
            ));
            Vec::new()
        }
    };
    Devices {
        outputs: get(Source::System),
        inputs: get(Source::Microphone),
        warnings,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PageDevices {
    page_id: u64,
    #[serde(flatten)]
    devices: Devices,
}

#[tauri::command]
async fn devices(sessions: tauri::State<'_, Sessions>) -> Result<PageDevices, String> {
    let page_id = sessions.0.lock().map_err(|_| "Сеанс недоступен")?.id;
    let devices = tauri::async_runtime::spawn_blocking(|| list_sources(input::devices))
        .await
        .map_err(|e| e.to_string())?;
    Ok(PageDevices { page_id, devices })
}
struct Stop {
    cutoff: AtomicU64,
    abort: AtomicBool,
}

impl Default for Stop {
    fn default() -> Self {
        Self {
            cutoff: AtomicU64::new(u64::MAX),
            abort: AtomicBool::new(false),
        }
    }
}

impl Stop {
    fn capture_control(&self) -> meetyai::device::CaptureControl {
        use meetyai::device::{CaptureControl, from_100ns};
        if self.abort.load(Ordering::Acquire) {
            return CaptureControl::Abort;
        }
        match self.cutoff.load(Ordering::Acquire) {
            u64::MAX => CaptureControl::Running,
            cutoff => CaptureControl::StopAt(from_100ns(cutoff)),
        }
    }

    fn request(&self, abort: bool) {
        if abort {
            self.abort.store(true, Ordering::Release);
        }
        let at = meetyai::hotkeys::now_100ns().unwrap_or(0);
        self.cutoff.fetch_min(at, Ordering::AcqRel);
    }

    fn requested(&self) -> bool {
        self.cutoff.load(Ordering::Acquire) < u64::MAX
    }

    fn accepts_key(&self, at: u64) -> bool {
        at < self.cutoff.load(Ordering::Acquire)
    }
}

struct Active {
    stop: Arc<Stop>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Page {
    id: u64,
    active: Option<Active>,
}

impl Page {
    fn start(
        &mut self,
        id: u64,
        open: impl FnOnce() -> Result<Active, String>,
    ) -> Result<(), String> {
        if self.id != id {
            return Err("Страница обновилась. Выберите устройства в открытом окне.".into());
        }
        if self
            .active
            .as_ref()
            .is_some_and(|s| !s.thread.as_ref().is_some_and(JoinHandle::is_finished))
        {
            return Err("Захват уже запущен.".into());
        }
        self.active = Some(open()?);
        Ok(())
    }
}

#[derive(Default)]
struct Sessions(Mutex<Page>);

impl Sessions {
    fn page_unloaded(&self) {
        if let Ok(mut page) = self.0.lock() {
            page.id = page.id.wrapping_add(1);
            if let Some(active) = &page.active {
                active.stop.request(true);
            }
        }
    }

    fn stop(&self, expected_page: Option<u64>) -> Result<(), String> {
        let mut guard = self.0.lock().map_err(|_| "Сеанс недоступен")?;
        if expected_page.is_some_and(|id| id != guard.id) {
            return Ok(());
        }
        let Some(active) = guard.active.as_mut() else {
            return Ok(());
        };
        active.stop.request(expected_page.is_none());
        let Some(thread) = active.thread.take() else {
            return Ok(());
        };
        let signal = Arc::clone(&active.stop);
        drop(guard);
        let result = thread.join();
        let mut guard = self.0.lock().map_err(|_| "Сеанс недоступен")?;
        if guard
            .active
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(&s.stop, &signal))
        {
            guard.active = None;
        }
        result.map_err(|_| "Поток захвата завершился с ошибкой".into())
    }
}
#[tauri::command]
async fn start_session(
    page_id: u64,
    config: Config,
    on_event: Channel<Event>,
    sessions: tauri::State<'_, Sessions>,
) -> Result<(), String> {
    config.validate()?;
    let model = config.model_dir()?;
    sessions
        .0
        .lock()
        .map_err(|_| "Сеанс недоступен")?
        .start(page_id, move || {
            let stop = Arc::new(Stop::default());
            let signal = Arc::clone(&stop);
            let thread = std::thread::Builder::new()
                .name("meetyai-session".into())
                .spawn(move || {
                    let send = |event| {
                        if !signal.abort.load(Ordering::Acquire)
                            && (!signal.requested()
                                || matches!(event, Event::Selection { .. } | Event::Notice { .. }))
                            && on_event.send(event).is_err()
                        {
                            signal.request(true);
                        }
                    };
                    let result = session::run(&config, &model, &signal, &send);
                    let terminal = match result {
                        Ok(()) => Event::Status {
                            state: "stopped",
                            message: "Захват остановлен".into(),
                        },
                        Err(error) => Event::Status {
                            state: "error",
                            message: error.to_string(),
                        },
                    };
                    let _ = on_event.send(terminal);
                })
                .map_err(|e| e.to_string())?;
            Ok(Active {
                stop,
                thread: Some(thread),
            })
        })
}

#[tauri::command]
async fn stop_session(page_id: u64, app: tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || app.state::<Sessions>().stop(Some(page_id)))
        .await
        .map_err(|e| e.to_string())?
}

fn activate_main_window(window: tauri::WebviewWindow) -> tauri::Result<()> {
    if window.is_minimized()? {
        window.unminimize()?;
    }
    window.show()?;
    window.set_focus()
}

pub fn run() {
    use tauri::Manager;
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main")
                && let Err(error) = activate_main_window(window)
            {
                eprintln!("Не удалось активировать окно MeetyAI: {error}");
            }
        }))
        .manage(Sessions::default())
        .invoke_handler(tauri::generate_handler![
            devices,
            start_session,
            stop_session
        ])
        .on_page_load(|webview, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                webview.state::<Sessions>().page_unloaded();
            }
        })
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                let _ = window.state::<Sessions>().stop(None);
            }
        })
        .run(tauri::generate_context!())
        .expect("Не удалось открыть окно MeetyAI");
}
