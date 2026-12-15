use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;

use meetyai::device::Source;
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

mod archive;
mod codex;
mod input;
mod mcp;
mod meetings;
mod metrics;
mod program;
mod session;
mod settings;

#[derive(Deserialize)]
pub(crate) struct Config {
    #[serde(rename = "meetingKey")]
    meeting_key: Option<String>,
    output: String,
    microphone: Option<String>,
    lookback: u64,
    model: String,
    #[serde(default, rename = "saveAudio")]
    save_audio: bool,
    #[serde(default, rename = "saveTranscript")]
    save_transcript: bool,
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
    completed: OnceLock<Result<(), String>>,
}

impl Default for Stop {
    fn default() -> Self {
        Self {
            cutoff: AtomicU64::new(u64::MAX),
            abort: AtomicBool::new(false),
            completed: OnceLock::new(),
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
    attempt: String,
    meeting_key: Option<String>,
    stop: Arc<Stop>,
    thread: Option<JoinHandle<Result<(), String>>>,
}

#[derive(Default)]
struct Page {
    id: u64,
    active: Option<Active>,
    deleting: Option<String>,
}

impl Page {
    fn busy(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|s| !s.thread.as_ref().is_some_and(JoinHandle::is_finished))
    }

    fn start(
        &mut self,
        id: u64,
        meeting_key: Option<&str>,
        open: impl FnOnce() -> Result<Active, String>,
    ) -> Result<(), String> {
        if self.id != id {
            return Err("Страница обновилась. Выберите устройства в открытом окне.".into());
        }
        if meeting_key.is_some() && self.deleting.as_deref() == meeting_key {
            return Err("Встреча удаляется.".into());
        }
        if self.busy() {
            return Err("Захват уже запущен.".into());
        }
        self.active = Some(open()?);
        Ok(())
    }
}

#[derive(Default)]
struct Sessions(Mutex<Page>);

struct Deleting<'a> {
    page: &'a Mutex<Page>,
}

impl Drop for Deleting<'_> {
    fn drop(&mut self) {
        if let Ok(mut page) = self.page.lock() {
            page.deleting = None;
        }
    }
}

impl Sessions {
    pub(crate) fn busy(&self) -> bool {
        self.0.lock().map(|page| page.busy()).unwrap_or(true)
    }

    fn require_stopped(&self, key: &str) -> Result<(), String> {
        let page = self.0.lock().map_err(|_| "Сеанс недоступен")?;
        if page.busy() && page.active.as_ref().and_then(|s| s.meeting_key.as_deref()) == Some(key) {
            return Err("Сначала остановите захват звука этой встречи.".into());
        }
        Ok(())
    }

    fn page_unloaded(&self) {
        if let Ok(mut page) = self.0.lock() {
            page.id = page.id.wrapping_add(1);
            if let Some(active) = &page.active {
                active.stop.request(true);
            }
        }
    }

    fn stop(&self, expected: Option<(u64, &str)>) -> Result<(), String> {
        self.stop_matching(expected, None)
    }

    fn begin_delete(&self, key: &str) -> Result<Deleting<'_>, String> {
        {
            let mut page = self.0.lock().map_err(|_| "Сеанс недоступен")?;
            if page.deleting.is_some() {
                return Err("Дождитесь удаления предыдущей встречи.".into());
            }
            page.deleting = Some(key.to_owned());
        }
        let deleting = Deleting { page: &self.0 };
        self.stop_matching(None, Some(key))?;
        Ok(deleting)
    }

    fn stop_matching(
        &self,
        expected: Option<(u64, &str)>,
        owner: Option<&str>,
    ) -> Result<(), String> {
        let mut guard = self.0.lock().map_err(|_| "Сеанс недоступен")?;
        if expected.is_some_and(|(id, _)| id != guard.id) {
            return Ok(());
        }
        let Some(active) = guard.active.as_mut() else {
            return Ok(());
        };
        if expected.is_some_and(|(_, attempt)| attempt != active.attempt)
            || (owner.is_some() && active.meeting_key.as_deref() != owner)
        {
            return Ok(());
        }
        active.stop.request(expected.is_none());
        let signal = Arc::clone(&active.stop);
        let thread = active.thread.take();
        drop(guard);
        let Some(thread) = thread else {
            return signal.completed.wait().clone();
        };
        let result = thread
            .join()
            .unwrap_or_else(|_| Err("Поток захвата завершился с ошибкой".into()));
        let _ = signal.completed.set(result.clone());
        let mut guard = self.0.lock().map_err(|_| "Сеанс недоступен")?;
        if guard
            .active
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(&s.stop, &signal))
        {
            guard.active = None;
        }
        result
    }
}
#[tauri::command]
async fn start_session(
    page_id: u64,
    attempt: String,
    config: Config,
    on_event: Channel<Event>,
    sessions: tauri::State<'_, Sessions>,
    chat: tauri::State<'_, meetings::Chat>,
) -> Result<(), String> {
    config.validate()?;
    if attempt.trim().is_empty() || attempt.len() > 128 {
        return Err("Неверный идентификатор захвата.".into());
    }
    let model = config.model_dir()?;
    let owner = config.meeting_key.clone();
    let _guard = chat.changing()?;
    sessions
        .0
        .lock()
        .map_err(|_| "Сеанс недоступен")?
        .start(page_id, owner.as_deref(), move || {
            let meeting_key = config.meeting_key.clone();
            if let Some(key) = &meeting_key {
                meetings::database()?
                    .validate_recording_owner(key)
                    .map_err(|_| "Встреча недоступна.")?;
            }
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
                    let result = session::run(&config, &model, &signal, &send)
                        .map_err(|error| error.to_string());
                    let terminal = match &result {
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
                    result
                })
                .map_err(|e| e.to_string())?;
            Ok(Active {
                attempt,
                meeting_key,
                stop,
                thread: Some(thread),
            })
        })
}

#[tauri::command]
async fn stop_session(page_id: u64, attempt: String, app: tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Sessions>().stop(Some((page_id, &attempt)))
    })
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
        .manage(meetings::Chat::default())
        .setup(|_| {
            codex::warm_up();
            settings::restore_permissions();
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            devices,
            start_session,
            stop_session,
            settings::get_settings,
            settings::save_settings,
            settings::check_codex,
            settings::login_codex,
            settings::inspect_agent,
            settings::check_agent,
            settings::inspect_mcp,
            settings::check_mcp,
            meetings::library,
            meetings::open_meeting,
            meetings::create_meeting,
            meetings::calendar::save_calendar,
            meetings::calendar::calendar_range,
            meetings::calendar::upcoming,
            meetings::calendar::unfinished,
            meetings::calendar::undated,
            meetings::calendar::calendar_detail,
            meetings::calendar::reschedule,
            meetings::calendar::unschedule,
            meetings::calendar::activate,
            meetings::calendar::finish,
            meetings::calendar::open_meeting_link,
            meetings::calendar::transcript_tracks,
            meetings::calendar::read_transcript,
            meetings::save_group,
            meetings::delete_group,
            meetings::move_meeting,
            meetings::unlink_meeting,
            meetings::delete_meeting,
            meetings::retry_cleanup,
            meetings::check_paste,
            meetings::save_context,
            meetings::save_meeting,
            meetings::open_evidence,
            meetings::ask,
            meetings::cancel_answer
        ])
        .on_page_load(|webview, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                webview.state::<Sessions>().page_unloaded();
                webview.state::<meetings::Chat>().interrupt(None);
            }
        })
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                window.state::<meetings::Chat>().interrupt(None);
                codex::shutdown();
                let _ = window.state::<Sessions>().stop(None);
            }
        })
        .run(tauri::generate_context!())
        .expect("Не удалось открыть окно MeetyAI");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_presses_before_stop_can_complete_a_selection() {
        let stop = Stop::default();
        assert!(stop.accepts_key(7));
        stop.request(false);
        let boundary = stop.cutoff.load(Ordering::Acquire);
        assert!(stop.requested());
        assert!(stop.accepts_key(boundary - 1));
        assert!(!stop.accepts_key(boundary));
        assert!(!stop.accepts_key(boundary + 1));
        stop.request(true);
        assert_eq!(stop.cutoff.load(Ordering::Acquire), boundary);
    }

    #[test]
    fn navigation_cancels_capture_and_pending_decoding() {
        let stop = Arc::new(Stop::default());
        let sessions = Sessions(Mutex::new(Page {
            id: 1,
            deleting: None,
            active: Some(Active {
                attempt: "1".into(),
                meeting_key: None,
                stop: Arc::clone(&stop),
                thread: None,
            }),
        }));
        sessions.page_unloaded();
        assert!(stop.abort.load(Ordering::Acquire) && stop.requested());
    }

    #[test]
    fn stale_stop_does_not_interrupt_another_attempt_on_the_same_page() {
        let stop = Arc::new(Stop::default());
        let (tx, rx) = std::sync::mpsc::channel();
        let sessions = Sessions::default();
        sessions.0.lock().unwrap().active = Some(Active {
            attempt: "new".into(),
            meeting_key: Some("B".into()),
            stop: Arc::clone(&stop),
            thread: Some(std::thread::spawn(move || {
                rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
                Ok(())
            })),
        });
        sessions.stop(Some((0, "old"))).unwrap();
        sessions.stop(Some((1, "new"))).unwrap();
        assert!(sessions.busy());
        assert!(!stop.requested());
        tx.send(()).unwrap();
        sessions.stop(Some((0, "new"))).unwrap();
        assert!(stop.requested());
        assert!(!sessions.busy());
    }

    #[test]
    fn simultaneous_stops_both_wait_for_capture_to_finish() {
        let stop = Arc::new(Stop::default());
        let (release, wait) = std::sync::mpsc::channel();
        let sessions = Sessions::default();
        sessions.0.lock().unwrap().active = Some(Active {
            attempt: "1".into(),
            meeting_key: Some("A".into()),
            stop: Arc::clone(&stop),
            thread: Some(std::thread::spawn(move || {
                wait.recv().unwrap();
                Ok(())
            })),
        });
        let (sent, done) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let first = scope.spawn(|| sessions.stop(Some((0, "1"))));
            while !stop.requested() {
                std::thread::yield_now();
            }
            let second = scope.spawn(|| {
                let result = sessions.begin_delete("A").map(|_| ());
                sent.send(()).unwrap();
                result
            });
            let early = done.recv_timeout(std::time::Duration::from_millis(100));
            release.send(()).unwrap();
            first.join().unwrap().unwrap();
            second.join().unwrap().unwrap();
            assert!(early.is_err());
        });
    }

    #[test]
    fn deletion_excludes_restarts_but_never_interrupts_other_or_offline_capture() {
        for key in [Some("other"), None] {
            let sessions = Sessions::default();
            let stop = Arc::new(Stop::default());
            sessions.0.lock().unwrap().active = Some(Active {
                attempt: "1".into(),
                meeting_key: key.map(String::from),
                stop: Arc::clone(&stop),
                thread: Some(std::thread::spawn(|| Ok(()))),
            });
            let deleting = sessions.begin_delete("A").unwrap();
            let error = sessions
                .0
                .lock()
                .unwrap()
                .start(0, Some("A"), || panic!())
                .unwrap_err();
            assert!(error.contains("удаляется"));
            assert!(!stop.requested());
            assert!(sessions.begin_delete("A").is_err());
            drop(deleting);
            sessions.stop(None).unwrap();
        }
    }

    #[test]
    fn failed_capture_close_does_not_confirm_deletion_or_block_retry() {
        let sessions = Sessions::default();
        sessions.0.lock().unwrap().active = Some(Active {
            attempt: "1".into(),
            meeting_key: Some("A".into()),
            stop: Arc::new(Stop::default()),
            thread: Some(std::thread::spawn(|| Err("Ошибка закрытия".into()))),
        });
        assert!(sessions.begin_delete("A").is_err());
        assert!(sessions.begin_delete("A").is_ok());
    }

    #[test]
    fn pending_start_from_unloaded_page_cannot_open_a_source() {
        let sessions = Sessions::default();
        let previous_page = sessions.0.lock().unwrap().id;
        sessions.page_unloaded();
        let error = sessions
            .0
            .lock()
            .unwrap()
            .start(previous_page, None, || {
                panic!("Неожиданное открытие устройства")
            })
            .unwrap_err();
        assert!(error.contains("Страница обновилась"));
    }

    #[test]
    fn microphone_enumeration_error_keeps_available_outputs() {
        let devices = list_sources(|src| match src {
            Source::System => Ok(vec![("out".into(), "Headphones".into())]),
            Source::Microphone => Err("Доступ запрещён".into()),
        });
        assert_eq!(devices.outputs[0].id, "out");
        assert!(devices.inputs.is_empty());
        assert!(devices.warnings[0].contains("Микрофон"));
    }
}
