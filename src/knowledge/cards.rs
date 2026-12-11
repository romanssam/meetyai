use rusqlite::{Connection, TransactionBehavior, params};

use super::{Hit, KnowledgeBase, Result, read_hit};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectContext {
    pub name: String,
    pub goal: String,
    pub text: String,
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Note,
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingEntry {
    pub kind: EntryKind,
    pub key: String,
    pub text: String,
    pub anchor_source: Option<String>,
    pub time_ms: Option<i64>,
}

#[derive(Debug)]
pub struct MeetingCard {
    pub name: String,
    pub goal: String,
    pub context_key: Option<String>,
    pub entries: Vec<Hit>,
    pub sources: Vec<String>,
}

fn available_source(conn: &Connection, workspace: &str, key: &str) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT id FROM sources
         WHERE workspace = ?1 AND key = ?2 AND allowed = 1 AND revision IS NOT NULL",
        (workspace, key),
        |row| row.get(0),
    )
}

impl KnowledgeBase {
    pub fn save_context(&mut self, key: &str, context: &ProjectContext) -> Result<()> {
        if key.trim().is_empty() || context.name.trim().is_empty() {
            return Err("A project context needs a key and a name".into());
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id: i64 = tx.query_row(
            "INSERT INTO contexts (workspace, key, name, goal, body)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (workspace, key) DO UPDATE SET
             name = excluded.name, goal = excluded.goal, body = excluded.body
             RETURNING id",
            params![
                self.workspace,
                key,
                context.name,
                context.goal,
                context.text
            ],
            |row| row.get(0),
        )?;
        tx.execute("DELETE FROM context_sources WHERE context_id = ?1", [id])?;
        for source in &context.sources {
            let source_id = available_source(&tx, &self.workspace, source)?;
            tx.execute(
                "INSERT INTO context_sources (context_id, source_id) VALUES (?1, ?2)
                 ON CONFLICT (context_id, source_id) DO NOTHING",
                (id, source_id),
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn open_context(&self, key: &str) -> Result<ProjectContext> {
        let tx = self.conn.unchecked_transaction()?;
        let (id, mut context) = tx.query_row(
            "SELECT id, name, goal, body FROM contexts WHERE workspace = ?1 AND key = ?2",
            (&self.workspace, key),
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    ProjectContext {
                        name: row.get(1)?,
                        goal: row.get(2)?,
                        text: row.get(3)?,
                        sources: Vec::new(),
                    },
                ))
            },
        )?;
        context.sources = tx
            .prepare(
                "SELECT s.key FROM context_sources cs JOIN sources s ON s.id = cs.source_id
                 WHERE cs.context_id = ?1 AND s.workspace = ?2 AND s.allowed = 1
                 AND s.revision IS NOT NULL ORDER BY s.key",
            )?
            .query_map((id, &self.workspace), |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        tx.commit()?;
        Ok(context)
    }

    pub fn start_meeting(&mut self, key: &str, context_key: Option<&str>) -> Result<()> {
        if key.trim().is_empty() {
            return Err("A meeting needs a key".into());
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(context_key) = context_key {
            let (context_id, name, goal, body): (i64, String, String, String) = tx.query_row(
                "SELECT id, name, goal, body FROM contexts WHERE workspace = ?1 AND key = ?2",
                (&self.workspace, context_key),
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
            let meeting_id: i64 = tx.query_row(
                "INSERT INTO meetings (workspace, key, context_key, name, goal)
                 VALUES (?1, ?2, ?3, ?4, ?5) RETURNING id",
                params![self.workspace, key, context_key, name, goal],
                |row| row.get(0),
            )?;
            tx.execute(
                "INSERT INTO meeting_sources (meeting_id, source_id)
                 SELECT ?1, cs.source_id FROM context_sources cs JOIN sources s ON s.id = cs.source_id
                 WHERE cs.context_id = ?2 AND s.workspace = ?3 AND s.allowed = 1
                 AND s.revision IS NOT NULL",
                params![meeting_id, context_id, self.workspace],
            )?;
            if !body.trim().is_empty() {
                tx.execute(
                    "INSERT INTO fragments (meeting_id, kind, key, quote)
                     VALUES (?1, 'prepared', 'agenda', ?2)",
                    (meeting_id, body),
                )?;
            }
        } else {
            tx.execute(
                "INSERT INTO meetings (workspace, key, context_key, name, goal)
                 VALUES (?1, ?2, NULL, ?2, '')",
                (&self.workspace, key),
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn save_meeting(
        &mut self,
        meeting: &str,
        entries: &[MeetingEntry],
        sources: &[&str],
    ) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let meeting_id: i64 = tx.query_row(
            "SELECT id FROM meetings WHERE workspace = ?1 AND key = ?2",
            (&self.workspace, meeting),
            |row| row.get(0),
        )?;
        for key in sources {
            let source_id = available_source(&tx, &self.workspace, key)?;
            tx.execute(
                "INSERT INTO meeting_sources (meeting_id, source_id) VALUES (?1, ?2)
                 ON CONFLICT (meeting_id, source_id) DO NOTHING",
                (meeting_id, source_id),
            )?;
        }
        for entry in entries {
            if entry.key.trim().is_empty() || entry.text.trim().is_empty() {
                return Err("A meeting entry needs a key and text".into());
            }
            if entry.time_ms.is_some_and(|time| time < 0) {
                return Err("A timecode must be nonnegative".into());
            }
            let kind = match entry.kind {
                EntryKind::Note => "note",
                EntryKind::Text => "text",
            };
            let anchor_id: Option<i64> = match &entry.anchor_source {
                Some(key) => Some(tx.query_row(
                    "SELECT s.id FROM visible_sources v JOIN sources s ON s.id = v.source_id
                     WHERE v.scope_id = ?1 AND s.key = ?2",
                    (meeting_id, key),
                    |row| row.get(0),
                )?),
                None => None,
            };
            let saved = tx.execute(
                "INSERT INTO fragments (meeting_id, kind, key, quote, time_ms, anchor_source)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (meeting_id, kind, key) DO UPDATE SET
                 quote = excluded.quote, time_ms = excluded.time_ms,
                 anchor_source = excluded.anchor_source
                 WHERE fragments.anchor_source IS NULL OR EXISTS (
                    SELECT 1 FROM visible_sources
                    WHERE scope_id = fragments.meeting_id AND source_id = fragments.anchor_source
                 )",
                params![
                    meeting_id,
                    kind,
                    entry.key,
                    entry.text,
                    entry.time_ms,
                    anchor_id
                ],
            )?;
            if saved == 0 {
                return Err("the source of this entry is no longer available".into());
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn open_meeting(&self, key: &str) -> Result<MeetingCard> {
        let tx = self.conn.unchecked_transaction()?;
        let (id, mut card) = tx.query_row(
            "SELECT id, name, goal, context_key FROM meetings WHERE workspace = ?1 AND key = ?2",
            (&self.workspace, key),
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    MeetingCard {
                        name: row.get(1)?,
                        goal: row.get(2)?,
                        context_key: row.get(3)?,
                        entries: Vec::new(),
                        sources: Vec::new(),
                    },
                ))
            },
        )?;
        card.sources = tx
            .prepare(
                "SELECT s.key FROM meeting_sources ms
                 JOIN visible_sources v ON v.source_id = ms.source_id AND v.scope_id = ms.meeting_id
                 JOIN sources s ON s.id = ms.source_id WHERE ms.meeting_id = ?1 ORDER BY s.key",
            )?
            .query_map([id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        card.entries = tx
            .prepare(
                "SELECT * FROM visible_fragments
                 WHERE scope_id = ?1 AND meeting_key IS NOT NULL ORDER BY id",
            )?
            .query_map([id], read_hit)?
            .collect::<rusqlite::Result<_>>()?;
        tx.commit()?;
        Ok(card)
    }
}
