use meetyai::knowledge::{CalendarDetail, CalendarInput, CalendarItem, Slot};
use tauri::State;

use super::{Chat, Detail, Result, browser, database, db_error, detail, open_web};
use crate::Sessions;
use crate::archive::transcripts::{self, Page, SavedTrack, Track};

#[tauri::command(async)]
pub(crate) fn calendar_range(from: i64, to: i64) -> Result<Vec<CalendarItem>> {
    database()?.calendar_range(from, to).map_err(db_error)
}

#[tauri::command(async)]
pub(crate) fn upcoming() -> Result<Vec<CalendarItem>> {
    database()?.upcoming().map_err(db_error)
}

#[tauri::command(async)]
pub(crate) fn unfinished(offset: u32, limit: u32) -> Result<Vec<CalendarItem>> {
    database()?.unfinished(offset, limit).map_err(db_error)
}

#[tauri::command(async)]
pub(crate) fn undated(offset: u32, limit: u32) -> Result<Vec<CalendarItem>> {
    database()?.undated(offset, limit).map_err(db_error)
}

#[tauri::command(async)]
pub(crate) fn calendar_detail(key: String) -> Result<CalendarDetail> {
    database()?.calendar_detail(&key).map_err(db_error)
}

#[tauri::command]
pub(crate) fn save_calendar(chat: State<'_, Chat>, input: CalendarInput) -> Result<CalendarDetail> {
    let _guard = match input.key.as_deref() {
        Some(key) => chat.edit(key)?,
        None => chat.changing()?,
    };
    database()?.save_calendar(&input).map_err(db_error)
}

#[tauri::command]
pub(crate) fn reschedule(
    chat: State<'_, Chat>,
    key: String,
    expected_revision: i64,
    slot: Slot,
) -> Result<CalendarItem> {
    let _guard = chat.changing()?;
    database()?
        .reschedule(&key, expected_revision, &slot)
        .map_err(db_error)
}

#[tauri::command]
pub(crate) fn unschedule(
    chat: State<'_, Chat>,
    key: String,
    expected_revision: i64,
) -> Result<CalendarItem> {
    let _guard = chat.changing()?;
    database()?
        .unschedule(&key, expected_revision)
        .map_err(db_error)
}

#[tauri::command]
pub(crate) fn activate(
    chat: State<'_, Chat>,
    key: String,
    expected_revision: i64,
    zone: String,
) -> Result<Detail> {
    let _guard = chat.changing()?;
    let db = database()?;
    db.activate(&key, expected_revision, &zone)
        .map_err(db_error)?;
    detail(&db, &key)
}

#[tauri::command]
pub(crate) fn finish(
    chat: State<'_, Chat>,
    sessions: State<'_, Sessions>,
    key: String,
    expected_revision: i64,
) -> Result<CalendarItem> {
    let _guard = chat.changing()?;
    sessions.require_stopped(&key)?;
    database()?
        .finish(&key, expected_revision)
        .map_err(db_error)
}

#[tauri::command]
pub(crate) fn open_meeting_link(
    chat: State<'_, Chat>,
    key: String,
    expected_revision: i64,
    index: Option<usize>,
) -> Result<()> {
    let _guard = chat.changing()?;
    let link = database()?
        .meeting_link(&key, expected_revision, index)
        .map_err(db_error)?;
    open_web(&link, browser)
}

#[tauri::command(async)]
pub(crate) fn transcript_tracks(key: String) -> Result<Vec<SavedTrack>> {
    transcripts::tracks(&database()?, &key)
}

#[tauri::command(async)]
pub(crate) fn read_transcript(
    chat: State<'_, Chat>,
    sessions: State<'_, Sessions>,
    key: String,
    session: String,
    track: Track,
    offset: u64,
    version: Option<String>,
) -> Result<Page> {
    let _guard = chat.changing()?;
    sessions.require_stopped(&key)?;
    transcripts::read(
        &database()?,
        &key,
        &session,
        track,
        offset,
        version.as_deref(),
    )
}
