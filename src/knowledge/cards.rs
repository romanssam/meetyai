use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Serialize;

use super::{Hit, KnowledgeBase, Preparation, Result, Timing, read_hit};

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

#[derive(Debug, Clone, Copy)]
pub enum MeetingContext<'a> {
    Text(&'a str),
    Chat(&'a str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingEntry {
    pub kind: EntryKind,
    pub key: String,
    pub text: String,
    pub anchor_source: Option<String>,
    pub time_ms: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingCard {
    #[serde(flatten)]
    pub timing: Timing,
    pub preparation: Preparation,
    pub call_url: Option<String>,
    pub key: String,
    pub name: String,
    pub goal: String,
    pub context_key: Option<String>,
    pub context_name: Option<String>,
    pub group_key: Option<String>,
    pub linked_key: Option<String>,
    pub linked_name: Option<String>,
    pub entries: Vec<Hit>,
    pub sources: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextSummary {
    pub key: String,
    pub name: String,
    pub goal: String,
    pub text: String,
    pub sources: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingSummary {
    #[serde(flatten)]
    pub timing: Timing,
    pub key: String,
    pub name: String,
    pub context_key: Option<String>,
    pub context_name: Option<String>,
    pub group_key: Option<String>,
    pub linked_key: Option<String>,
    pub linked_name: Option<String>,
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
    pub fn list_contexts(&self) -> Result<Vec<ContextSummary>> {
        let keys = self
            .conn
            .prepare("SELECT key FROM contexts WHERE workspace=?1 ORDER BY name")?
            .query_map([&self.workspace], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        keys.into_iter()
            .map(|key| {
                let ProjectContext {
                    name,
                    goal,
                    text,
                    sources,
                } = self.open_context(&key)?;
                Ok(ContextSummary {
                    key,
                    name,
                    goal,
                    text,
                    sources,
                })
            })
            .collect()
    }

    pub fn list_meetings(&self) -> Result<Vec<MeetingSummary>> {
        Ok(self
            .conn
            .prepare(
                "SELECT key,name,context_key,context_name,group_key,linked_key,linked_name,
                    phase,placement,revision,color,plan_start_ms,plan_end_ms,started_ms,finished_ms,zone
            FROM meeting_directory WHERE workspace=?1 AND phase<>'planned' ORDER BY opened_ms DESC,id DESC",
            )?
            .query_map([&self.workspace], |row| {
                Ok(MeetingSummary {
                    timing: Timing::read(row)?,
                    key: row.get(0)?,
                    name: row.get(1)?,
                    context_key: row.get(2)?,
                    context_name: row.get(3)?,
                    group_key: row.get(4)?,
                    linked_key: row.get(5)?,
                    linked_name: row.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn list_sources(&self) -> Result<Vec<String>> {
        Ok(self.conn.prepare("SELECT key FROM sources WHERE workspace=?1 AND allowed=1 AND revision IS NOT NULL ORDER BY key")?
            .query_map([&self.workspace], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_meeting(&mut self, name: &str, context_key: Option<&str>) -> Result<String> {
        self.create_meeting_with(name, context_key, None, None)
    }

    pub fn create_meeting_with(
        &mut self,
        name: &str,
        context_key: Option<&str>,
        group: Option<&str>,
        linked: Option<&str>,
    ) -> Result<String> {
        self.create_card(name, context_key, group, linked.map(MeetingContext::Chat))
    }

    pub fn create_meeting_in(
        &mut self,
        name: &str,
        scope: Option<&str>,
        group: Option<&str>,
        context: MeetingContext<'_>,
    ) -> Result<String> {
        self.create_card(name, scope, group, Some(context))
    }

    fn create_card(
        &mut self,
        name: &str,
        scope: Option<&str>,
        group: Option<&str>,
        context: Option<MeetingContext<'_>>,
    ) -> Result<String> {
        if name.trim().is_empty() {
            return Err("Введите название встречи".into());
        }
        let key: String = self
            .conn
            .query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))?;
        self.start_named_meeting(&key, scope, Some(name.trim()), group, context)?;
        Ok(key)
    }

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
        self.start_named_meeting(key, context_key, None, None, None)
    }

    fn start_named_meeting(
        &mut self,
        key: &str,
        context_key: Option<&str>,
        title: Option<&str>,
        group: Option<&str>,
        context: Option<MeetingContext<'_>>,
    ) -> Result<()> {
        if key.trim().is_empty() {
            return Err("A meeting needs a key".into());
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        self.insert_card(&tx, key, context_key, title, group, context)?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn insert_card(
        &self,
        tx: &Transaction<'_>,
        key: &str,
        context_key: Option<&str>,
        title: Option<&str>,
        group: Option<&str>,
        context: Option<MeetingContext<'_>>,
    ) -> Result<i64> {
        let group_id = super::groups::group_id(tx, &self.workspace, group)?;
        let opened = jiff::Timestamp::now().as_millisecond();
        let (linked_id, explicit) = match context {
            Some(MeetingContext::Chat(key)) => (
                Some(super::chat::meeting_id(tx, &self.workspace, key)?),
                Some(""),
            ),
            Some(MeetingContext::Text(text)) => (None, Some(text)),
            None => (None, None),
        };
        if let Some(context_key) = context_key {
            let (context_id, name, goal, body): (i64, String, String, String) = tx
                .query_row(
                    "SELECT id, name, goal, body FROM contexts WHERE workspace = ?1 AND key = ?2",
                    (&self.workspace, context_key),
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()?
                .ok_or("Набор знаний недоступен.")?;
            let meeting_id: i64 = tx.query_row(
                "INSERT INTO meetings (workspace, key, context_key, name, goal, context_name,group_id,linked_id,placement,opened_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6,?7,?8,'none',?9) RETURNING id",
                params![
                    self.workspace,
                    key,
                    context_key,
                    title.unwrap_or(&name),
                    explicit.unwrap_or(&goal),
                    name,group_id,linked_id,opened
                ],
                |row| row.get(0),
            )?;
            self.snapshot_sources(tx, meeting_id, context_id)?;
            if explicit.is_none() && !body.trim().is_empty() {
                tx.execute(
                    "INSERT INTO fragments (meeting_id, kind, key, quote)
                     VALUES (?1, 'prepared', 'agenda', ?2)",
                    (meeting_id, body),
                )?;
            }
            Ok(meeting_id)
        } else {
            Ok(tx.query_row(
                "INSERT INTO meetings (workspace, key, context_key, name, goal,group_id,linked_id,placement,opened_ms)
                 VALUES (?1, ?2, NULL, ?3, ?6,?4,?5,'none',?7) RETURNING id",
                (
                    &self.workspace,
                    key,
                    title.unwrap_or(key),
                    group_id,
                    linked_id,
                    explicit.unwrap_or_default(),
                    opened,
                ),
                |row| row.get(0),
            )?)
        }
    }

    pub(super) fn snapshot_sources(
        &self,
        tx: &Transaction<'_>,
        meeting_id: i64,
        context_id: i64,
    ) -> Result<()> {
        tx.execute(
            "INSERT INTO meeting_sources (meeting_id, source_id)
             SELECT ?1, cs.source_id FROM context_sources cs JOIN sources s ON s.id = cs.source_id
             WHERE cs.context_id = ?2 AND s.workspace = ?3 AND s.allowed = 1
             AND s.revision IS NOT NULL",
            params![meeting_id, context_id, self.workspace],
        )?;
        Ok(())
    }

    pub fn context_for_turn(&self, meeting: &str, assistant: i64) -> Result<String> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mid = super::chat::active(&tx, &self.workspace, meeting, assistant)?;
        let text = self.turn_preparation(mid)?;
        if !text.trim().is_empty() {
            tx.execute(
                "UPDATE chat_messages SET local_context=1 WHERE id=?1",
                [assistant],
            )?;
        }
        tx.commit()?;
        Ok(text)
    }

    pub fn save_meeting(
        &mut self,
        meeting: &str,
        entries: &[MeetingEntry],
        sources: &[&str],
    ) -> Result<()> {
        self.save_entries(meeting, entries, sources, None, false)
    }

    pub fn save_entry(
        &mut self,
        meeting: &str,
        entry: &MeetingEntry,
        origin: Option<i64>,
        confirmed_independent: bool,
    ) -> Result<()> {
        self.save_entries(
            meeting,
            std::slice::from_ref(entry),
            &[],
            origin,
            confirmed_independent,
        )
    }

    fn save_entries(
        &mut self,
        meeting: &str,
        entries: &[MeetingEntry],
        sources: &[&str],
        origin: Option<i64>,
        confirmed_independent: bool,
    ) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let meeting_id = super::chat::meeting_id(&tx, &self.workspace, meeting)?;
        for key in sources {
            let source_id = available_source(&tx, &self.workspace, key)?;
            tx.execute(
                "INSERT INTO meeting_sources (meeting_id, source_id) VALUES (?1, ?2)
                 ON CONFLICT (meeting_id, source_id) DO NOTHING",
                (meeting_id, source_id),
            )?;
        }
        self.write_entries(
            &tx,
            (meeting, meeting_id),
            entries,
            origin,
            confirmed_independent,
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn write_entries(
        &self,
        tx: &Transaction<'_>,
        (meeting, meeting_id): (&str, i64),
        entries: &[MeetingEntry],
        origin: Option<i64>,
        confirmed_independent: bool,
    ) -> Result<()> {
        if let Some(origin) = origin {
            super::provenance::source_message(tx, meeting_id, origin)?;
        }
        for entry in entries {
            if origin.is_none() && !confirmed_independent {
                super::provenance::require_choice(
                    tx,
                    &self.workspace,
                    Some(meeting),
                    &entry.text,
                    None,
                )?;
            }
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
                "INSERT INTO fragments (meeting_id, kind, key, quote, time_ms, anchor_source,origin)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6,?7)
                 ON CONFLICT (meeting_id, kind, key) DO UPDATE SET
                 quote = excluded.quote, time_ms = excluded.time_ms,
                 anchor_source = excluded.anchor_source
                 WHERE fragments.origin IS excluded.origin AND (fragments.anchor_source IS NULL OR EXISTS (
                    SELECT 1 FROM visible_sources
                    WHERE scope_id = fragments.meeting_id AND source_id = fragments.anchor_source
                 ))",
                params![
                    meeting_id,
                    kind,
                    entry.key,
                    entry.text,
                    entry.time_ms,
                    anchor_id,origin
                ],
            )?;
            if saved == 0 {
                return Err(
                    "Источник недоступен или изменился. Сохраните дополнение отдельной записью"
                        .into(),
                );
            }
        }
        Ok(())
    }

    pub fn open_meeting(&self, key: &str) -> Result<MeetingCard> {
        let tx = self.conn.unchecked_transaction()?;
        let (_, card) = self.read_card(&tx, key, false)?;
        tx.commit()?;
        Ok(card)
    }

    pub(super) fn read_card(
        &self,
        tx: &Transaction<'_>,
        key: &str,
        include_plan: bool,
    ) -> Result<(i64, MeetingCard)> {
        let (id, mut card) = tx.query_row(
            "SELECT id,name,goal,context_key,context_name,group_key,linked_key,linked_name,
                phase,placement,revision,color,plan_start_ms,plan_end_ms,started_ms,finished_ms,zone,
                preparation,call_url
             FROM meeting_directory WHERE workspace=?1 AND key=?2 AND (?3 OR phase<>'planned')",
            (&self.workspace, key, include_plan),
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    MeetingCard {
                        timing: Timing::read(row)?,
                        preparation: Preparation::read(row)?,
                        call_url: row.get("call_url")?,
                        key: key.to_owned(),
                        name: row.get(1)?,
                        goal: row.get(2)?,
                        context_key: row.get(3)?,
                        context_name: row.get(4)?,
                        group_key: row.get(5)?,
                        linked_key: row.get(6)?,
                        linked_name: row.get(7)?,
                        entries: Vec::new(),
                        sources: Vec::new(),
                    },
                ))
            },
        ).optional()?.ok_or("Встреча удалена или недоступна.")?;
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
                "SELECT * FROM card_fragments
                 WHERE scope_id = ?1 AND meeting_key IS NOT NULL ORDER BY id",
            )?
            .query_map([id], read_hit)?
            .collect::<rusqlite::Result<_>>()?;
        Ok((id, card))
    }
}
