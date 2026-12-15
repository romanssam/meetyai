mod backup;
mod calendar;
mod cards;
mod chat;
mod groups;
mod import;
mod provenance;
mod recordings;
pub mod safety;
mod selection;
mod settings;
mod work;

use std::path::Path;

use rusqlite::{Connection, Row, ToSql, TransactionBehavior, params};

pub use calendar::{
    Addition, CalendarDetail, CalendarInput, CalendarItem, CardInput, Color, CreateInput,
    CreateIntent, DeleteIntent, Phase, Placement, Preparation, RelatedMeeting, Slot, Timing,
    web_link,
};
pub use cards::{
    ContextSummary, EntryKind, MeetingCard, MeetingContext, MeetingEntry, MeetingSummary,
    ProjectContext,
};
pub use chat::{ChatMessage, Evidence, MCP_CONNECTION_ERROR};
pub use groups::MeetingGroup;
pub use import::{SourceFragment, SourceImport};
pub use recordings::Recording;
pub use settings::{Attempt, ToolGrant};
pub use work::WorkStep;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub struct KnowledgeBase {
    conn: Connection,
    workspace: String,
}

pub enum Search<'a> {
    Exact(&'a str),
    Text(&'a str),
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    #[serde(skip)]
    scope_id: i64,
    pub id: i64,
    pub key: String,
    pub quote: String,
    pub kind: String,
    pub source_key: Option<String>,
    pub revision: Option<i64>,
    pub recorded_at: Option<String>,
    pub link: Option<String>,
    pub time_ms: Option<i64>,
    pub anchor_source: Option<String>,
    pub meeting_key: Option<String>,
    pub origin: Option<i64>,
    pub version: i64,
}

fn read_hit(row: &Row<'_>) -> rusqlite::Result<Hit> {
    Ok(Hit {
        scope_id: row.get("scope_id")?,
        id: row.get("id")?,
        key: row.get("key")?,
        quote: row.get("quote")?,
        kind: row.get("kind")?,
        source_key: row.get("source_key")?,
        revision: row.get("revision")?,
        recorded_at: row.get("recorded_at")?,
        link: row
            .get::<_, Option<String>>("link")?
            .filter(|s| import::public_link(s)),
        time_ms: row.get("time_ms")?,
        anchor_source: row.get("anchor_source")?,
        meeting_key: row.get("meeting_key")?,
        origin: row.get("origin")?,
        version: row.get("version")?,
    })
}

impl KnowledgeBase {
    pub fn open(path: impl AsRef<Path>, workspace: &str) -> Result<Self> {
        if workspace.trim().is_empty() {
            return Err("workspace key is empty".into());
        }
        let path = path.as_ref();
        let mut conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA foreign_keys = ON")?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.query_one("PRAGMA user_version", [], |row| row.get(0))?;
        if !(0..=6).contains(&version) {
            return Err(format!("unsupported knowledge database version {version}").into());
        }
        if (1..=5).contains(&version) {
            backup::before_calendar(path)?;
        }
        if version == 0 {
            tx.execute_batch(include_str!("schema.sql"))?;
        }
        if version < 2 {
            tx.execute_batch(include_str!("chat.sql"))?;
        }
        if version < 3 {
            tx.execute_batch(include_str!("chat_access.sql"))?;
        }
        if version < 4 {
            tx.execute_batch(include_str!("linked.sql"))?;
            tx.execute_batch(include_str!("work.sql"))?;
            tx.execute_batch(include_str!("recordings.sql"))?;
        }
        if version < 5 {
            tx.execute_batch(include_str!("settings.sql"))?;
        }
        if version < 6 {
            tx.execute_batch(include_str!("calendar.sql"))?;
            if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
                return Err("Ошибка связей в базе знаний. Обновление отменено.".into());
            }
            tx.execute_batch(
                "SELECT rowid FROM fragment_fts WHERE fragment_fts MATCH 'probe' LIMIT 1;
                 SELECT rowid FROM message_fts WHERE message_fts MATCH 'probe' LIMIT 1;",
            )?;
        }
        tx.execute_batch(include_str!("rights.sql"))?;
        tx.commit()?;
        Ok(Self {
            conn,
            workspace: workspace.to_owned(),
        })
    }

    pub fn search(&self, meeting: &str, query: Search<'_>) -> Result<Vec<Hit>> {
        match query {
            Search::Exact(key) => self.hits(
                meeting,
                "WHERE (v.source_key = ?3 OR v.key = ?3) ORDER BY v.id",
                &key,
            ),
            Search::Text(text) => {
                let terms: Vec<_> = text
                    .split(|ch: char| !ch.is_alphanumeric())
                    .filter(|word| !word.is_empty())
                    .map(|word| format!("\"{word}\""))
                    .collect();
                if terms.is_empty() {
                    return Ok(Vec::new());
                }
                self.hits(
                    meeting,
                    "JOIN fragment_fts ON fragment_fts.rowid = v.id
                     WHERE fragment_fts MATCH ?3 ORDER BY fragment_fts.rank, v.id",
                    &terms.join(" AND "),
                )
            }
        }
    }

    pub fn by_id(&self, meeting: &str, id: i64) -> Result<Option<Hit>> {
        Ok(self.hits(meeting, "WHERE v.id = ?3", &id)?.pop())
    }

    pub fn search_ranked(&self, meeting: &str, query: &str, limit: usize) -> Result<Vec<Hit>> {
        let limit = limit.min(32);
        if limit == 0 || query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let exact = self.hits(
            meeting,
            &format!("WHERE (v.source_key = ?3 OR v.key = ?3) ORDER BY v.id LIMIT {limit}"),
            &query.trim(),
        )?;
        if !exact.is_empty() {
            return Ok(exact);
        }
        let terms = selection::terms(query);
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        self.hits(
            meeting,
            &format!(
                "JOIN fragment_fts ON fragment_fts.rowid = v.id
            WHERE fragment_fts MATCH ?3 ORDER BY fragment_fts.rank, v.id LIMIT {limit}"
            ),
            &terms,
        )
    }

    pub fn related(&self, meeting: &str, id: i64) -> Result<Vec<Hit>> {
        self.hits(
            meeting,
            "JOIN permitted_fragments origin ON origin.scope_id = v.scope_id AND origin.id = ?3
             WHERE v.source_key = origin.anchor_source OR EXISTS (
                 SELECT 1 FROM relations r
                 WHERE r.source_id = origin.source_id AND r.target_key = v.source_key
             )
             ORDER BY v.id",
            &id,
        )
    }

    fn hits(&self, meeting: &str, clause: &str, value: &dyn ToSql) -> Result<Vec<Hit>> {
        let sql = format!(
            "SELECT v.* FROM meetings m JOIN permitted_fragments v
             ON v.scope_id = m.id AND m.workspace = ?1 AND m.key = ?2 AND m.phase<>'planned' {clause}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        Ok(stmt
            .query_map(params![self.workspace, meeting, value], read_hit)?
            .collect::<rusqlite::Result<_>>()?)
    }
}
