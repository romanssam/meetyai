mod cards;
mod import;

use std::path::Path;

use rusqlite::{Connection, Row, ToSql, TransactionBehavior, params};

pub use cards::{EntryKind, MeetingCard, MeetingEntry, ProjectContext};
pub use import::{SourceFragment, SourceImport};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub struct KnowledgeBase {
    conn: Connection,
    workspace: String,
}

pub enum Search<'a> {
    Exact(&'a str),
    Text(&'a str),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Hit {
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
}

fn read_hit(row: &Row<'_>) -> rusqlite::Result<Hit> {
    Ok(Hit {
        id: row.get("id")?,
        key: row.get("key")?,
        quote: row.get("quote")?,
        kind: row.get("kind")?,
        source_key: row.get("source_key")?,
        revision: row.get("revision")?,
        recorded_at: row.get("recorded_at")?,
        link: row.get("link")?,
        time_ms: row.get("time_ms")?,
        anchor_source: row.get("anchor_source")?,
        meeting_key: row.get("meeting_key")?,
    })
}

impl KnowledgeBase {
    pub fn open(path: impl AsRef<Path>, workspace: &str) -> Result<Self> {
        if workspace.trim().is_empty() {
            return Err("workspace key is empty".into());
        }
        let mut conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA foreign_keys = ON")?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.query_one("PRAGMA user_version", [], |row| row.get(0))?;
        match version {
            0 => {
                tx.execute_batch(include_str!("schema.sql"))?;
                tx.execute_batch("PRAGMA user_version = 1")?;
            }
            1 => {}
            other => return Err(format!("unsupported knowledge database version {other}").into()),
        }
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

    pub fn related(&self, meeting: &str, id: i64) -> Result<Vec<Hit>> {
        self.hits(
            meeting,
            "JOIN visible_fragments origin ON origin.scope_id = v.scope_id AND origin.id = ?3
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
            "SELECT v.* FROM meetings m JOIN visible_fragments v
             ON v.scope_id = m.id AND m.workspace = ?1 AND m.key = ?2 {clause}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        Ok(stmt
            .query_map(params![self.workspace, meeting, value], read_hit)?
            .collect::<rusqlite::Result<_>>()?)
    }
}
