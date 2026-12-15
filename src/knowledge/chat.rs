use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::Serialize;

use super::{Attempt, Hit, KnowledgeBase, Result, settings};

pub const MCP_CONNECTION_ERROR: &str =
    "Не удалось получить ответ MCP. Проверьте подключение в настройках.";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    pub id: i64,
    pub number: i64,
    pub fragment_id: i64,
    pub kind: String,
    pub title: String,
    pub quote: String,
    pub link: Option<String>,
    pub time_ms: Option<i64>,
    pub meeting_key: Option<String>,
    pub meeting_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: i64,
    pub role: String,
    pub text: String,
    pub status: String,
    pub error: Option<String>,
    pub speech_time_ms: Option<i64>,
    pub speech_end_ms: Option<i64>,
    pub speech_source: Option<String>,
    pub evidence: Vec<Evidence>,
    pub origin: Option<i64>,
    pub excerpt: Option<String>,
    pub has_dependencies: bool,
    pub steps: Vec<super::WorkStep>,
    pub attempt: Option<Attempt>,
}

fn evidence_row(row: &Row<'_>) -> rusqlite::Result<Evidence> {
    Ok(Evidence {
        id: row.get("id")?,
        number: row.get("cited")?,
        fragment_id: row.get::<_, i64>("fragment_id")?.abs(),
        kind: row.get("kind")?,
        title: row.get("title")?,
        quote: row.get("quote")?,
        link: row
            .get::<_, Option<String>>("link")?
            .filter(|s| super::import::public_link(s)),
        time_ms: row.get("time_ms")?,
        meeting_key: row.get("meeting_key")?,
        meeting_name: row.get("meeting_name")?,
    })
}

pub(super) fn quotes_excerpt(question: &str, excerpt: &str) -> bool {
    fn words(text: &str) -> Vec<String> {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect()
    }
    let question = words(question);
    let excerpt = words(excerpt);
    if excerpt.is_empty() {
        return false;
    }
    let span = excerpt.len().min(4);
    question
        .windows(span)
        .any(|phrase| excerpt.windows(span).any(|part| part == phrase))
}

pub(super) fn meeting_id(conn: &Connection, workspace: &str, key: &str) -> Result<i64> {
    Ok(conn
        .query_row(
            "SELECT id FROM meetings WHERE workspace=?1 AND key=?2 AND phase<>'planned'",
            (workspace, key),
            |row| row.get(0),
        )
        .optional()?
        .ok_or("Чат недоступен. Проверьте, что встреча уже начата.")?)
}

pub(super) fn active(
    conn: &Connection,
    workspace: &str,
    meeting: &str,
    assistant: i64,
) -> Result<i64> {
    Ok(conn.query_row("SELECT a.meeting_id FROM readable_messages a JOIN meetings m ON m.id=a.meeting_id
        WHERE m.workspace=?1 AND m.key=?2 AND m.phase<>'planned' AND a.id=?3 AND a.role='assistant' AND a.status='streaming' AND a.readable",
        (workspace,meeting,assistant), |row| row.get(0)).optional()?.ok_or("Ответ уже завершён или принадлежит другой встрече")?)
}

#[derive(Default)]
struct Input<'a> {
    start: Option<i64>,
    end: Option<i64>,
    source: Option<&'a str>,
    continuation: Option<i64>,
    origin: Option<i64>,
    excerpt: Option<&'a str>,
    legacy: bool,
    confirmed_independent: bool,
}

struct Excerpt<'a> {
    title: &'a str,
    kind: &'a str,
    quote: &'a str,
    link: Option<&'a str>,
    time_ms: Option<i64>,
}

fn inherit(conn: &Connection, target: i64, source: i64) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO chat_dependencies(message_id,evidence_id)
        SELECT ?1,d.evidence_id FROM chat_dependencies d JOIN chat_evidence e ON e.id=d.evidence_id
        WHERE d.message_id=?2 AND e.kind<>'mcp'",
        (target, source),
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO message_tools(message_id,server_key,version,tool)
        SELECT ?1,server_key,version,tool FROM message_tools WHERE message_id=?2",
        (target, source),
    )?;
    conn.execute(
        "UPDATE chat_messages SET local_context=1 WHERE id=?1 AND
        EXISTS(SELECT 1 FROM chat_messages WHERE id=?2 AND local_context)",
        (target, source),
    )?;
    Ok(())
}

fn attach_question(conn: &Connection, mid: i64, assistant: i64) -> Result<()> {
    let (user,origin):(i64,Option<i64>)=conn.query_row(
        "SELECT id,origin FROM readable_messages WHERE meeting_id=?1 AND role='user' AND id<?2 AND readable
            AND id=(SELECT max(id) FROM chat_messages WHERE meeting_id=?1 AND id<?2 AND role='user')",
        (mid,assistant),|row|Ok((row.get(0)?,row.get(1)?)))?;
    inherit(conn, assistant, user)?;
    if let Some(origin) = origin {
        inherit(
            conn,
            assistant,
            super::provenance::source_message(conn, mid, origin)?,
        )?;
    }
    Ok(())
}

impl KnowledgeBase {
    pub fn begin_turn(
        &self,
        meeting: &str,
        question: &str,
        speech_time_ms: Option<i64>,
    ) -> Result<i64> {
        self.insert_turn(
            meeting,
            question,
            Input {
                start: speech_time_ms,
                legacy: true,
                ..Input::default()
            },
        )
    }

    pub fn begin_question(
        &self,
        meeting: &str,
        question: &str,
        continuation: Option<i64>,
        origin: Option<i64>,
        excerpt: Option<&str>,
        confirmed_independent: bool,
    ) -> Result<i64> {
        self.insert_turn(
            meeting,
            question,
            Input {
                continuation,
                origin,
                excerpt,
                confirmed_independent,
                ..Input::default()
            },
        )
    }

    pub fn begin_speech_turn(
        &self,
        meeting: &str,
        question: &str,
        start_ms: i64,
        end_ms: i64,
        source: &str,
    ) -> Result<i64> {
        if source.trim().is_empty() || end_ms < start_ms {
            return Err("Неверные границы или источник фрагмента".into());
        }
        self.insert_turn(
            meeting,
            question,
            Input {
                start: Some(start_ms),
                end: Some(end_ms),
                source: Some(source),
                ..Input::default()
            },
        )
    }

    fn insert_turn(&self, meeting: &str, question: &str, input: Input<'_>) -> Result<i64> {
        let excerpt = input.excerpt.map(str::trim).filter(|s| !s.is_empty());
        if question.trim().is_empty() && excerpt.is_none() || input.start.is_some_and(|t| t < 0) {
            return Err("Введите вопрос или выберите фрагмент речи".into());
        }
        if excerpt.is_some() != input.origin.is_some() {
            return Err("Укажите источник связанной части отдельно от вопроса".into());
        }
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mid = meeting_id(&tx, &self.workspace, meeting)?;
        if question.trim().is_empty()
            && let Some(origin) = input.origin
        {
            let source = super::provenance::source_message(&tx, mid, origin)?;
            if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM message_tools WHERE message_id=?1)",
                [source],
                |row| row.get::<_, bool>(0),
            )? {
                return Err(
                    "Введите новый вопрос. Старую выдачу MCP нельзя отправить повторно".into(),
                );
            }
        }
        let mode = if input.legacy {
            "legacy"
        } else if input.continuation.is_some() {
            "continuation"
        } else {
            "independent"
        };
        if input.source.is_none() && !input.confirmed_independent {
            super::provenance::require_choice(
                &tx,
                &self.workspace,
                Some(meeting),
                question,
                Some(mode),
            )?;
        }
        let user:i64=tx.query_row(
            "INSERT INTO chat_messages(meeting_id,role,body,status,speech_time_ms,speech_end_ms,speech_source,mode,origin,excerpt)
            VALUES(?1,'user',?2,'completed',?3,?4,?5,?6,?7,?8) RETURNING id",
            params![mid,question.trim(),input.start,input.end,input.source,mode,input.origin,excerpt],
            |row|row.get(0))?;
        if input.legacy || input.continuation.is_some() {
            let previous: Option<i64> = tx
                .query_row(
                    "SELECT id FROM readable_messages WHERE id=(SELECT max(id) FROM chat_messages
                 WHERE meeting_id=?1 AND role='assistant') AND readable AND status='completed'",
                    [mid],
                    |row| row.get(0),
                )
                .optional()?;
            if input.continuation.is_some() && input.continuation != previous {
                return Err("Ответ для продолжения изменился или недоступен".into());
            }
            if let Some(previous) = previous {
                inherit(&tx, user, previous)?;
            }
        }
        let assistant: i64 = tx.query_row(
            "INSERT INTO chat_messages(meeting_id,role,status,mode)
             VALUES(?1,'assistant','streaming',?2) RETURNING id",
            (mid, mode),
            |row| row.get(0),
        )?;
        attach_question(&tx, mid, assistant)?;
        tx.commit()?;
        Ok(assistant)
    }

    pub fn check_turn(&self, meeting: &str, assistant: i64) -> Result<()> {
        active(&self.conn, &self.workspace, meeting, assistant)?;
        Ok(())
    }

    pub fn current_question(&self, meeting: &str, assistant: i64) -> Result<String> {
        let tx = self.conn.unchecked_transaction()?;
        let mid = active(&tx, &self.workspace, meeting, assistant)?;
        let text = tx.query_row(
            "SELECT body||CASE WHEN EXISTS (
                SELECT 1 FROM transfers t JOIN message_tools g ON g.message_id=t.message_id
                WHERE t.origin=chat_messages.origin
            ) THEN '' ELSE coalesce(char(10)||excerpt,'') END FROM chat_messages
            WHERE meeting_id=?1 AND id<?2 AND role='user' ORDER BY id DESC LIMIT 1",
            (mid, assistant),
            |row| row.get(0),
        )?;
        tx.commit()?;
        Ok(text)
    }

    pub fn retry_turn(&self, meeting: &str, assistant: i64) -> Result<i64> {
        self.retry(meeting, assistant, None)
    }

    pub fn retry_checked(&self, meeting: &str, assistant: i64, attempt: &Attempt) -> Result<i64> {
        self.retry(meeting, assistant, Some(attempt))
    }

    fn retry(&self, meeting: &str, assistant: i64, expected: Option<&Attempt>) -> Result<i64> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mid = meeting_id(&tx, &self.workspace, meeting)?;
        if settings::read_attempt(&tx, &self.workspace, meeting, assistant)?.as_ref() != expected {
            return Err("Параметры ответа изменились. Отправьте новый вопрос".into());
        }
        let changed = tx.execute("UPDATE chat_messages SET status='streaming',error=NULL,body='',local_context=0 WHERE meeting_id=?1 AND id=?2
            AND role='assistant' AND status IN ('error','interrupted') AND id=(SELECT max(id) FROM chat_messages WHERE meeting_id=?1)
            AND EXISTS (SELECT 1 FROM readable_messages WHERE id=?2 AND readable)",
            (mid,assistant))?;
        if changed != 1 {
            return Err(
                "Можно повторить только последний доступный прерванный ответ или ответ с ошибкой"
                    .into(),
            );
        }
        tx.execute("DELETE FROM chat_steps WHERE assistant_id=?1", [assistant])?;
        tx.execute(
            "DELETE FROM codex_traces WHERE assistant_id=?1",
            [assistant],
        )?;
        tx.execute(
            "DELETE FROM chat_dependencies WHERE message_id=?1",
            [assistant],
        )?;
        tx.execute("DELETE FROM message_tools WHERE message_id=?1", [assistant])?;
        tx.execute(
            "UPDATE chat_evidence SET cited=0 WHERE assistant_id=?1",
            [assistant],
        )?;
        tx.execute(
            "DELETE FROM chat_evidence WHERE assistant_id=?1 AND NOT EXISTS (
            SELECT 1 FROM chat_dependencies d WHERE d.evidence_id=chat_evidence.id)",
            [assistant],
        )?;
        attach_question(&tx, mid, assistant)?;
        if let Some(attempt) = expected {
            settings::attach_tool(&tx, &self.workspace, assistant, attempt)?;
        }
        tx.commit()?;
        Ok(assistant)
    }

    pub fn append_delta(&self, meeting: &str, assistant: i64, delta: &str) -> Result<()> {
        let changed = self.conn.execute("UPDATE chat_messages SET body=body||?4 WHERE id=?3 AND status='streaming'
            AND role='assistant' AND meeting_id=(SELECT id FROM meetings WHERE workspace=?1 AND key=?2)
            AND EXISTS (SELECT 1 FROM readable_messages WHERE id=?3 AND readable)",
            params![self.workspace,meeting,assistant,delta])?;
        if changed != 1 {
            return Err("Ответ уже завершён или доступ закрыт".into());
        }
        Ok(())
    }

    pub fn finish_turn(
        &self,
        meeting: &str,
        assistant: i64,
        status: &str,
        error: Option<&str>,
    ) -> Result<()> {
        if !matches!(status, "completed" | "error" | "interrupted") {
            return Err("Неизвестный статус ответа".into());
        }
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let readable=tx.query_row(
            "SELECT a.readable FROM readable_messages a JOIN meetings m ON m.id=a.meeting_id
             WHERE m.workspace=?1 AND m.key=?2 AND a.id=?3 AND a.role='assistant' AND a.status='streaming'",
            (&self.workspace,meeting,assistant),|row|row.get::<_,bool>(0))?;
        let connection_failed = status == "error" && error == Some(MCP_CONNECTION_ERROR);
        if connection_failed {
            tx.execute(
                "UPDATE chat_steps SET status='error', detail=?2
                 WHERE assistant_id=?1 AND kind='tool' AND status='running'",
                (assistant, MCP_CONNECTION_ERROR),
            )?;
        }
        tx.execute(
            "UPDATE chat_messages SET status=?2,error=?3 WHERE id=?1",
            (
                assistant,
                if readable || connection_failed {
                    status
                } else {
                    "interrupted"
                },
                error.filter(|_| readable || connection_failed),
            ),
        )?;
        tx.commit()?;
        if !readable && status == "completed" {
            return Err("Доступ к ответу закрыт".into());
        }
        Ok(())
    }

    pub fn recover_interrupted(&self) -> Result<()> {
        self.conn.execute(
            "UPDATE chat_messages SET status='interrupted' WHERE status='streaming'
            AND meeting_id IN (SELECT id FROM meetings WHERE workspace=?1)",
            [&self.workspace],
        )?;
        Ok(())
    }

    pub fn record_trace(
        &self,
        meeting: &str,
        assistant: i64,
        thread: &str,
        turn: &str,
        call: Option<(&str, &str, &[i64])>,
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        active(&tx, &self.workspace, meeting, assistant)?;
        let hit_ids = call.map(|c| serde_json::to_string(c.2)).transpose()?;
        tx.execute(
            "INSERT INTO codex_traces(assistant_id,thread_id,turn_id,call_id,tool,hit_ids)
            VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                assistant,
                thread,
                turn,
                call.map(|c| c.0),
                call.map(|c| c.1),
                hit_ids
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn record_evidence(&self, meeting: &str, assistant: i64, hit: &Hit) -> Result<i64> {
        self.record_excerpt(meeting, assistant, hit, &hit.quote)
    }

    pub fn record_excerpt(
        &self,
        meeting: &str,
        assistant: i64,
        hit: &Hit,
        snippet: &str,
    ) -> Result<i64> {
        if snippet.trim().is_empty() || !hit.quote.starts_with(snippet) {
            return Err("Фрагмент не совпадает с источником".into());
        }
        let title = hit
            .source_key
            .as_deref()
            .unwrap_or(match hit.kind.as_str() {
                "note" => "Заметка",
                "prepared" => "Повестка встречи",
                "message" => "Реплика",
                _ => "Материал встречи",
            });
        self.store_evidence(
            meeting,
            assistant,
            hit,
            Excerpt {
                title,
                kind: &hit.kind,
                quote: snippet,
                link: hit.link.as_deref(),
                time_ms: hit.time_ms,
            },
        )
    }

    pub fn record_handbook(
        &self,
        meeting: &str,
        assistant: i64,
        anchor: &Hit,
        title: &str,
        quote: &str,
        link: Option<&str>,
    ) -> Result<i64> {
        if anchor.source_key.as_deref() != Some("handbook/project") || quote.trim().is_empty() {
            return Err("Нет разрешённой выдержки Project Handbook".into());
        }
        if let Some(attempt) = self.attempt(meeting, assistant)?
            && attempt
                .tool
                .as_ref()
                .is_none_or(|t| t.tool != "handbook_project")
        {
            return Err("Не удалось проверить подключение Project Handbook".into());
        }
        if let Some(link) = link {
            let url = url::Url::parse(link)?;
            if !matches!(url.scheme(), "https" | "http")
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return Err("Недопустимая ссылка Project Handbook".into());
            }
        }
        self.record_evidence(meeting, assistant, anchor)?;
        self.store_evidence(
            meeting,
            assistant,
            anchor,
            Excerpt {
                title,
                kind: "mcp",
                quote,
                link,
                time_ms: None,
            },
        )
    }

    fn store_evidence(
        &self,
        meeting: &str,
        assistant: i64,
        hit: &Hit,
        evidence: Excerpt<'_>,
    ) -> Result<i64> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mid = active(&tx, &self.workspace, meeting, assistant)?;
        super::selection::validate_hit(&tx, mid, assistant, hit)?;
        let owner = hit
            .meeting_key
            .as_ref()
            .map(|key| meeting_id(&tx, &self.workspace, key))
            .transpose()?;
        let id:i64=tx.query_row(
            "INSERT INTO chat_evidence(assistant_id,fragment_id,anchor_quote,anchor_revision,kind,title,quote,link,time_ms,owner_id,anchor_version)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
            ON CONFLICT(assistant_id,fragment_id,kind,quote) DO UPDATE SET title=excluded.title RETURNING id",
            params![assistant,hit.id,hit.quote,hit.revision,evidence.kind,evidence.title,
                evidence.quote,evidence.link.filter(|link| super::import::public_link(link)),evidence.time_ms,owner,hit.version],
            |row|row.get(0))?;
        tx.execute(
            "INSERT OR IGNORE INTO chat_dependencies(message_id,evidence_id) VALUES(?1,?2)",
            (assistant, id),
        )?;
        if let Some(origin) = hit.origin {
            inherit(
                &tx,
                assistant,
                super::provenance::source_message(&tx, mid, origin)?,
            )?;
        }
        if hit.kind == "prepared" {
            tx.execute(
                "UPDATE chat_messages SET local_context=1 WHERE id=?1",
                [assistant],
            )?;
        }
        if owner.is_none() {
            let (user,question):(i64,String)=tx.query_row(
                "SELECT id,body FROM chat_messages WHERE meeting_id=?1 AND role='user' AND id<?2 ORDER BY id DESC LIMIT 1",
                (mid,assistant),|row|Ok((row.get(0)?,row.get(1)?)))?;
            if quotes_excerpt(&question, evidence.quote) {
                tx.execute(
                    "INSERT OR IGNORE INTO chat_dependencies(message_id,evidence_id) VALUES(?1,?2)",
                    (user, id),
                )?;
            }
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn cite(&self, meeting: &str, assistant: i64, citations: &[(i64, i64)]) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        active(&tx, &self.workspace, meeting, assistant)?;
        tx.execute(
            "UPDATE chat_evidence SET cited=0 WHERE assistant_id=?1",
            [assistant],
        )?;
        for (number, id) in citations {
            if *number <= 0 {
                return Err("Некорректный номер цитаты".into());
            }
            if tx.execute(
                "UPDATE chat_evidence SET cited=?3 WHERE assistant_id=?1 AND id=?2 AND EXISTS(
               SELECT 1 FROM readable_evidence e JOIN chat_dependencies d ON e.id=d.evidence_id
               WHERE e.id=?2 AND d.message_id=?1)",
                (assistant, id, number),
            )? != 1
            {
                return Err("Цитата недоступна".into());
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn open_evidence(&self, meeting: &str, id: i64) -> Result<Evidence> {
        Ok(self.conn.query_row("SELECT e.* FROM readable_evidence e JOIN readable_messages a ON a.id=e.assistant_id AND a.readable
            JOIN meetings m ON m.id=a.meeting_id WHERE m.workspace=?1 AND m.key=?2 AND e.id=?3
            AND (e.cited>0 OR EXISTS (
                SELECT 1 FROM chat_step_evidence se JOIN chat_steps s ON s.id=se.step_id
                WHERE se.evidence_id=e.id AND s.assistant_id=a.id
            ))",
            (&self.workspace,meeting,id),evidence_row).optional()?.ok_or("Цитата недоступна. Источник изменился или доступ отозван.")?)
    }

    pub fn messages(&self, meeting: &str) -> Result<Vec<ChatMessage>> {
        let tx = self.conn.unchecked_transaction()?;
        let mid = meeting_id(&tx, &self.workspace, meeting)?;
        let messages = read_messages(&tx, mid, None)?;
        tx.commit()?;
        Ok(messages)
    }

    pub fn prompt_history(&self, meeting: &str, before_assistant: i64) -> Result<Vec<ChatMessage>> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mid = active(&tx, &self.workspace, meeting, before_assistant)?;
        let mut messages = read_messages(&tx, mid, Some(before_assistant))?;
        let current: i64 = tx.query_row(
            "SELECT max(id) FROM chat_messages WHERE meeting_id=?1 AND id<?2 AND role='user'",
            (mid, before_assistant),
            |row| row.get(0),
        )?;
        if messages.last().is_none_or(|m| m.id != current) {
            return Err("Вопрос содержит сведения из недоступного источника".into());
        }
        for message in &mut messages {
            inherit(&tx, before_assistant, message.id)?;
            if let (Some(origin), Some(excerpt)) = (message.origin, &message.excerpt) {
                let source = super::provenance::source_message(&tx, mid, origin)?;
                inherit(&tx, before_assistant, source)?;
                if !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM message_tools WHERE message_id=?1)",
                    [source],
                    |row| row.get::<_, bool>(0),
                )? {
                    message.text.push('\n');
                    message.text.push_str(excerpt);
                }
                message.excerpt = None;
            }
        }
        tx.commit()?;
        Ok(messages)
    }
}

fn read_messages(conn: &Connection, mid: i64, before: Option<i64>) -> Result<Vec<ChatMessage>> {
    let mut stmt=conn.prepare_cached(
        "SELECT m.*,EXISTS (SELECT 1 FROM chat_dependencies d WHERE d.message_id=m.id) AS dependent,
            EXISTS(SELECT 1 FROM message_tools t WHERE t.message_id=m.id) AS remote,
            EXISTS(SELECT 1 FROM transfers t WHERE t.message_id=m.id AND t.origin<0) AS linked
         FROM readable_messages m WHERE m.meeting_id=?1 AND (?2 IS NULL OR
            (m.id<?2 AND readable AND m.status='completed' AND
                (m.id=(SELECT max(id) FROM chat_messages WHERE meeting_id=?1 AND id<?2 AND role='user')
                 OR (NOT remote AND NOT EXISTS (
                    SELECT 1 FROM transfers t JOIN message_tools g ON g.message_id=t.message_id
                    WHERE t.origin=m.origin
                 ) AND NOT EXISTS (
                    SELECT 1 FROM chat_dependencies d JOIN chat_evidence e ON e.id=d.evidence_id
                    WHERE d.message_id=m.id AND e.kind='mcp'
                 ) AND ((SELECT mode FROM chat_messages WHERE id=?2)<>'independent' OR
                        (NOT dependent AND NOT m.local_context AND m.origin IS NULL))
            ))))
         ORDER BY m.id DESC LIMIT CASE WHEN ?2 IS NULL THEN -1 ELSE 7 END",
    )?;
    let mut cited = conn.prepare_cached(
        "SELECT * FROM readable_evidence WHERE assistant_id=?1 AND cited>0 ORDER BY cited,id",
    )?;
    let mut messages = Vec::new();
    let mut rows = stmt.query((mid, before))?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get("id")?;
        let readable = row.get::<_, bool>("readable")?;
        let role: String = row.get("role")?;
        let details = readable && before.is_none() && role == "assistant";
        let explicit = row.get::<_, Option<i64>>("origin")?;
        let attached = if let Some(origin) = explicit.filter(|_| readable) {
            conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM available_transfers WHERE origin=?1 AND meeting_id=?2)",
                (origin,mid),|row|row.get::<_,bool>(0))?
        } else {
            false
        };
        let local = row.get::<_, bool>("local_context")? || row.get::<_, bool>("remote")?;
        let linked = readable && (local || row.get::<_, bool>("linked")?);
        let completed = row.get::<_, String>("status")? == "completed";
        messages.push(ChatMessage {
            id,
            role,
            text: if readable {
                row.get("body")?
            } else {
                String::new()
            },
            status: if readable {
                row.get("status")?
            } else {
                "restricted".into()
            },
            error: row
                .get::<_, Option<String>>("error")?
                .filter(|error| readable || error == MCP_CONNECTION_ERROR),
            speech_time_ms: if readable {
                row.get("speech_time_ms")?
            } else {
                None
            },
            speech_end_ms: if readable {
                row.get("speech_end_ms")?
            } else {
                None
            },
            speech_source: if readable {
                row.get("speech_source")?
            } else {
                None
            },
            evidence: if details {
                cited
                    .query_map([id], evidence_row)?
                    .collect::<rusqlite::Result<_>>()?
            } else {
                Vec::new()
            },
            origin: if attached {
                explicit
            } else {
                linked.then_some(if completed { -id } else { 0 })
            },
            excerpt: if attached { row.get("excerpt")? } else { None },
            has_dependencies: readable && (local || attached || row.get::<_, bool>("dependent")?),
            attempt: if details {
                row.get::<_, Option<String>>("attempt")?
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()?
            } else {
                None
            },
            steps: if details {
                super::work::steps(conn, id)?
            } else {
                Vec::new()
            },
        });
    }
    messages.reverse();
    Ok(messages)
}
