use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use meetyai::knowledge::{
    Addition, ChatMessage, ContextSummary, CreateInput, DeleteIntent, Evidence, KnowledgeBase,
    MeetingCard, MeetingSummary, Phase, ProjectContext,
};
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

use super::{archive, codex, settings};
use meetyai::knowledge::{MeetingGroup, WorkStep};
use tauri::Manager;

pub(crate) mod calendar;
#[cfg(test)]
mod tests;

const WORKSPACE: &str = "accountingsystemfrontend";
type Result<T> = std::result::Result<T, String>;

pub(crate) fn database() -> Result<KnowledgeBase> {
    let path = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("Не задан LOCALAPPDATA")?)
        .join("meetyai")
        .join("knowledge")
        .join(WORKSPACE);
    std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    let db = KnowledgeBase::open(path.join("knowledge.sqlite3"), WORKSPACE).map_err(db_error)?;
    settings::apply_permissions(&db)?;
    Ok(db)
}

struct ActiveTurn {
    meeting: String,
    linked: Option<String>,
    attempt: String,
    cancel: Arc<AtomicBool>,
    revoked: bool,
}

impl ActiveTurn {
    fn depends_on(&self, key: &str) -> bool {
        self.meeting == key || self.linked.as_deref() == Some(key)
    }
}

#[derive(Default)]
pub(crate) struct Chat {
    recovery: OnceLock<()>,
    active: Mutex<Option<ActiveTurn>>,
    finished: Condvar,
    changes: Mutex<()>,
    cleanup: Mutex<Option<archive::Cleanup>>,
}

impl Chat {
    pub(crate) fn changing(&self) -> Result<std::sync::MutexGuard<'_, ()>> {
        self.changes.try_lock().map_err(|_| BUSY.into())
    }

    fn edit(&self, key: &str) -> Result<std::sync::MutexGuard<'_, ()>> {
        let guard = self.changing()?;
        if self
            .active
            .lock()
            .map_err(|_| BUSY)?
            .as_ref()
            .is_some_and(|turn| turn.depends_on(key))
        {
            return Err("Дождитесь завершения ответа.".into());
        }
        Ok(guard)
    }

    pub(crate) fn idle(&self) -> Result<std::sync::MutexGuard<'_, ()>> {
        let guard = self.changing()?;
        if self.active.lock().map_err(|_| BUSY)?.is_some() {
            return Err("Дождитесь завершения ответа.".into());
        }
        Ok(guard)
    }
    pub fn interrupt(&self, meeting: Option<&str>) {
        if let Ok(active) = self.active.lock()
            && let Some(turn) = active.as_ref()
            && meeting.is_none_or(|key| key == turn.meeting)
        {
            turn.cancel.store(true, Ordering::Release);
        }
    }

    fn stop_affected(&self, key: &str, deleting: bool) -> Result<()> {
        let mut active = self.active.lock().map_err(|_| BUSY)?;
        while let Some(turn) = active.as_mut() {
            if turn.meeting != key && (!deleting || !turn.depends_on(key)) {
                break;
            }
            turn.revoked = true;
            turn.cancel.store(true, Ordering::Release);
            active = self.finished.wait(active).map_err(|_| BUSY)?;
        }
        Ok(())
    }

    fn list(&self, db: &KnowledgeBase, cleanup: bool) -> Result<Library> {
        let mut report = self.cleanup.lock().map_err(|_| BUSY)?;
        if cleanup || report.is_none() {
            *report = Some(archive::cleanup(db));
        }
        Ok(Library {
            meetings: db.list_meetings().map_err(db_error)?,
            contexts: db.list_contexts().map_err(db_error)?,
            sources: db.list_sources().map_err(db_error)?,
            groups: db.list_groups().map_err(db_error)?,
            cleanup: report.clone().unwrap_or_default(),
        })
    }
}

const BUSY: &str = "Встреча обновляется. Повторите действие.";

pub(crate) fn db_error(error: Box<dyn std::error::Error + Send + Sync>) -> String {
    let text = error.to_string();
    if text
        .chars()
        .next()
        .is_some_and(|c| ('А'..='я').contains(&c))
        && text.len() < 360
    {
        text
    } else {
        "Не удалось прочитать или изменить встречу. Обновите список и повторите действие.".into()
    }
}

#[derive(Serialize)]
pub(crate) struct Library {
    meetings: Vec<MeetingSummary>,
    contexts: Vec<ContextSummary>,
    sources: Vec<String>,
    groups: Vec<MeetingGroup>,
    cleanup: archive::Cleanup,
}

#[tauri::command]
pub(crate) fn library(chat: tauri::State<'_, Chat>) -> Result<Library> {
    let db = database()?;
    if chat.recovery.get().is_none() {
        let active = chat.active.lock().map_err(|_| BUSY)?;
        if chat.recovery.get().is_none() && active.is_none() {
            db.recover_interrupted().map_err(db_error)?;
            let _ = chat.recovery.set(());
        }
    }
    chat.list(&db, false)
}

fn shared_fields(
    db: &KnowledgeBase,
    values: &[&str],
    origin: Option<i64>,
    confirmed: &[String],
) -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let unconfirmed = values
        .iter()
        .copied()
        .filter(|value| !confirmed.iter().any(|c| c == value))
        .collect::<Vec<_>>();
    db.validate_shared(&unconfirmed, origin, false)
}

#[tauri::command]
pub(crate) fn save_group(
    chat: tauri::State<'_, Chat>,
    key: Option<String>,
    name: String,
    collapsed: bool,
    origin: Option<i64>,
    confirmed_values: Option<Vec<String>>,
) -> Result<Library> {
    let _guard = chat.changing()?;
    let db = database()?;
    let group = match key {
        Some(key) => {
            let current = db
                .list_groups()
                .map_err(db_error)?
                .into_iter()
                .find(|item| item.key == key)
                .ok_or(BUSY)?;
            if current.name != name {
                shared_fields(
                    &db,
                    &[&name],
                    origin,
                    confirmed_values.as_deref().unwrap_or_default(),
                )
                .map_err(db_error)?;
                db.rename_group(&key, &name).map_err(db_error)?;
            }
            key
        }
        None => {
            shared_fields(
                &db,
                &[&name],
                origin,
                confirmed_values.as_deref().unwrap_or_default(),
            )
            .map_err(db_error)?;
            db.create_group(&name).map_err(db_error)?
        }
    };
    db.set_group_collapsed(&group, collapsed)
        .map_err(db_error)?;
    chat.list(&db, false)
}

#[tauri::command]
pub(crate) fn move_meeting(
    chat: tauri::State<'_, Chat>,
    key: String,
    group_key: Option<String>,
) -> Result<Library> {
    let _guard = chat.changing()?;
    let db = database()?;
    db.move_meeting(&key, group_key.as_deref())
        .map_err(db_error)?;
    chat.list(&db, false)
}

#[tauri::command]
pub(crate) fn delete_group(chat: tauri::State<'_, Chat>, key: String) -> Result<Library> {
    let _guard = chat.changing()?;
    let db = database()?;
    db.delete_group(&key).map_err(db_error)?;
    chat.list(&db, false)
}

#[tauri::command]
pub(crate) async fn unlink_meeting(app: tauri::AppHandle, key: String) -> Result<Detail> {
    tauri::async_runtime::spawn_blocking(move || {
        let chat = app.state::<Chat>();
        let _guard = chat.changes.lock().map_err(|_| BUSY)?;
        chat.stop_affected(&key, false)?;
        let db = database()?;
        db.unlink_meeting(&key).map_err(db_error)?;
        detail(&db, &key)
    })
    .await
    .map_err(|_| BUSY)?
}

fn remove_confirmed(
    db: &KnowledgeBase,
    chat: &Chat,
    sessions: &crate::Sessions,
    key: &str,
    expected_revision: i64,
    phase: Phase,
    intent: DeleteIntent,
) -> Result<()> {
    let _guard = chat.changes.lock().map_err(|_| BUSY)?;
    db.validate_delete(key, expected_revision, phase, intent)
        .map_err(db_error)?;
    let _deleting = sessions.begin_delete(key)?;
    chat.stop_affected(key, true)?;
    db.delete_confirmed(key, expected_revision, phase, intent)
        .map_err(db_error)
}

#[tauri::command]
pub(crate) async fn delete_meeting(
    app: tauri::AppHandle,
    key: String,
    expected_revision: i64,
    phase: Phase,
    intent: DeleteIntent,
) -> Result<Library> {
    tauri::async_runtime::spawn_blocking(move || {
        let chat = app.state::<Chat>();
        let sessions = app.state::<crate::Sessions>();
        let db = database()?;
        remove_confirmed(
            &db,
            &chat,
            &sessions,
            &key,
            expected_revision,
            phase,
            intent,
        )?;
        chat.list(&db, true)
    })
    .await
    .map_err(|_| BUSY)?
}

#[tauri::command]
pub(crate) fn retry_cleanup(chat: tauri::State<'_, Chat>) -> Result<Library> {
    chat.list(&database()?, true)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PasteSource {
    evidence_id: i64,
    meeting_name: String,
}

#[tauri::command]
pub(crate) fn check_paste(
    key: Option<String>,
    text: String,
    editing: Option<String>,
) -> Result<Option<PasteSource>> {
    let db = database()?;
    let source = match editing {
        Some(owner) => db.check_preparation_change(&owner, &text),
        None => db.check_paste(key.as_deref(), &text),
    };
    Ok(source
        .map_err(db_error)?
        .map(|(evidence_id, meeting_name)| PasteSource {
            evidence_id,
            meeting_name,
        }))
}

#[derive(Serialize)]
pub(crate) struct Detail {
    #[serde(flatten)]
    card: MeetingCard,
    messages: Vec<ChatMessage>,
}

fn detail(db: &KnowledgeBase, key: &str) -> Result<Detail> {
    Ok(Detail {
        card: db.open_meeting(key).map_err(db_error)?,
        messages: db.messages(key).map_err(db_error)?,
    })
}

#[tauri::command]
pub(crate) fn open_meeting(key: String) -> Result<Detail> {
    detail(&database()?, &key)
}

#[tauri::command]
pub(crate) fn create_meeting(chat: tauri::State<'_, Chat>, input: CreateInput) -> Result<Detail> {
    let _guard = chat.changing()?;
    let db = database()?;
    let key = db.create_quick(&input).map_err(db_error)?;
    detail(&db, &key)
}

#[tauri::command]
pub(crate) fn save_context(
    key: String,
    name: String,
    goal: String,
    text: String,
    sources: Vec<String>,
    origin: Option<i64>,
    confirmed_values: Option<Vec<String>>,
) -> Result<()> {
    let mut db = database()?;
    shared_fields(
        &db,
        &[&name, &goal, &text],
        origin,
        confirmed_values.as_deref().unwrap_or_default(),
    )
    .map_err(db_error)?;
    db.save_context(
        &key,
        &ProjectContext {
            name,
            goal,
            text,
            sources,
        },
    )
    .map_err(db_error)
}

#[tauri::command]
pub(crate) fn save_meeting(
    chat: tauri::State<'_, Chat>,
    key: String,
    entry: Option<Addition>,
    source: Option<String>,
) -> Result<Detail> {
    let _guard = chat.edit(&key)?;
    let mut db = database()?;
    match (entry, source) {
        (Some(entry), None) => {
            let data = entry.entry().map_err(db_error)?;
            db.save_entry(
                &key,
                &data,
                entry.origin,
                entry.confirmed_independent.unwrap_or_default(),
            )
            .map_err(db_error)?;
        }
        (None, Some(source)) => db.save_meeting(&key, &[], &[&source]).map_err(db_error)?,
        (Some(_), Some(_)) => return Err("Сохраните материал и источник отдельно.".into()),
        (None, None) => {}
    }
    detail(&db, &key)
}

#[tauri::command]
pub(crate) fn open_evidence(key: String, id: i64, external: bool) -> Result<Evidence> {
    let evidence = database()?
        .open_evidence(&key, id)
        .map_err(|_| "Источник изменился или доступ к нему закрыт.")?;
    if external {
        let link = evidence
            .link
            .as_deref()
            .ok_or("У этого источника нет веб-ссылки.")?;
        open_web(link, browser)?;
    }
    Ok(evidence)
}

fn browser(url: &str) -> std::io::Result<()> {
    std::process::Command::new("explorer.exe")
        .arg(url)
        .spawn()
        .map(|_| ())
}

fn open_web(link: &str, open: impl FnOnce(&str) -> std::io::Result<()>) -> Result<()> {
    let url = meetyai::knowledge::web_link(link).map_err(db_error)?;
    open(url.as_str()).map_err(|_| "Не удалось открыть ссылку в браузере.".into())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Speech {
    start_ms: i64,
    end_ms: i64,
    source: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase", tag = "type", content = "text")]
pub(crate) enum Update {
    Delta(String),
    Sources(Vec<Evidence>),
    Step(WorkStep),
    Restricted(String),
    Status(String),
    Preview { title: String, quote: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Question {
    key: String,
    text: String,
    attempt: String,
    continuation: Option<i64>,
    origin: Option<i64>,
    excerpt: Option<String>,
    confirmed_independent: Option<bool>,
    retry: Option<i64>,
    speech: Option<Speech>,
    tool: Option<settings::ToolInput>,
    confirm_cli_retry: Option<bool>,
}

fn answer(input: Question, cancel: &AtomicBool, channel: Channel<Update>) -> Result<Detail> {
    let db = database()?;
    let key = input.key.as_str();
    let started = std::time::Instant::now();
    if input.attempt.trim().is_empty() {
        return Err("Неизвестная попытка ответа.".into());
    }
    let _ = channel.send(Update::Status("Проверяю подключение…".into()));
    if input.retry.is_none()
        && input.speech.is_none()
        && !input.confirmed_independent.unwrap_or_default()
        && db
            .check_paste(Some(key), &input.text)
            .map_err(db_error)?
            .is_some()
    {
        return Err("Выберите источник вставки или подтвердите самостоятельный текст".into());
    }
    let mut launch = codex::Launch::prepare(
        &db,
        key,
        &input.text,
        input.retry,
        input.tool,
        input.confirm_cli_retry.unwrap_or(false),
        cancel,
    )?;
    let id = if let Some(id) = input.retry {
        db.retry_checked(key, id, &launch.attempt)
    } else if let Some(clip) = input.speech {
        db.begin_speech_turn(
            key,
            input.text.trim(),
            clip.start_ms,
            clip.end_ms,
            &clip.source,
        )
    } else {
        db.begin_question(
            key,
            input.text.trim(),
            input.continuation,
            input.origin,
            input.excerpt.as_deref(),
            input.confirmed_independent.unwrap_or_default(),
        )
    }
    .map_err(db_error)?;
    let result = (|| {
        if input.retry.is_none() {
            db.bind_attempt(key, id, &launch.attempt)
                .map_err(db_error)?;
        }
        launch.run(&db, key, id, cancel, |event| {
            if cancel.load(Ordering::Acquire) {
                return Err("Запрос остановлен".into());
            }
            db.check_turn(key, id).map_err(|_| "Доступ отозван")?;
            let update = match event {
                codex::Event::Step(step) => Update::Step(step),
                codex::Event::Sources(sources) => Update::Sources(sources),
                codex::Event::Delta(text) => {
                    db.append_delta(key, id, &text).map_err(|e| e.to_string())?;
                    Update::Delta(text)
                }
                codex::Event::Status(text) => Update::Status(text),
                codex::Event::Preview { title, quote } => Update::Preview { title, quote },
            };
            channel.send(update).map_err(|_| {
                cancel.store(true, Ordering::Release);
                "Окно закрыто".to_string()
            })
        })
    })();
    launch.finish(result.is_ok() && !cancel.load(Ordering::Acquire));
    if db.check_turn(key, id).is_err() {
        let _ = channel.send(Update::Restricted(String::new()));
    }
    let (status, error) = if cancel.load(Ordering::Acquire) {
        ("interrupted", None)
    } else if let Err(ref error) = result {
        ("error", Some(error.as_str()))
    } else {
        ("completed", None)
    };
    db.finish_turn(key, id, status, error)
        .map_err(|e| e.to_string())?;
    crate::metrics::elapsed("answer.complete", started);
    detail(&db, key)
}

#[tauri::command]
pub(crate) async fn ask(
    input: Question,
    on_event: Channel<Update>,
    app: tauri::AppHandle,
) -> Result<Detail> {
    let chat = app.state::<Chat>();
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let _guard = chat.changing()?;
        let mut active = chat.active.lock().map_err(|_| BUSY)?;
        if active.is_some() {
            return Err("Дождитесь завершения ответа или отмените запрос.".into());
        }
        let card = database()?.open_meeting(&input.key).map_err(db_error)?;
        *active = Some(ActiveTurn {
            meeting: input.key.clone(),
            linked: card.linked_key,
            attempt: input.attempt.clone(),
            cancel: cancel.clone(),
            revoked: false,
        });
    }
    let result =
        tauri::async_runtime::spawn_blocking(move || answer(input, &cancel, on_event)).await;
    let completed = chat.active.lock().map_err(|_| BUSY)?.take();
    chat.finished.notify_all();
    if completed.is_some_and(|turn| turn.revoked) {
        return Err("Доступ к встрече изменился. Откройте её заново.".into());
    }
    result.map_err(|_| "Сбой при получении ответа. Откройте встречу повторно.")?
}

#[tauri::command]
pub(crate) fn cancel_answer(key: String, attempt: String, chat: tauri::State<'_, Chat>) {
    if let Ok(active) = chat.active.lock()
        && let Some(turn) = active.as_ref()
        && turn.meeting == key
        && turn.attempt == attempt
    {
        turn.cancel.store(true, Ordering::Release);
    }
}
