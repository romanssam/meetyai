use rusqlite::{Connection, OptionalExtension};

use super::{KnowledgeBase, Result, chat::quotes_excerpt};

pub(super) fn source_message(conn: &Connection, mid: i64, origin: i64) -> Result<i64> {
    if origin == 0 {
        return Err("Материал другой встречи нельзя перенести в этот чат".into());
    }
    Ok(conn
        .query_row(
            "SELECT message_id FROM available_transfers WHERE meeting_id=?1 AND origin=?2",
            (mid, origin),
            |row| row.get(0),
        )
        .optional()?
        .ok_or("Источник связанного текста недоступен")?)
}

fn pasted(
    conn: &Connection,
    workspace: &str,
    meeting: Option<&str>,
    text: &str,
    repeating_question: bool,
    editing: Option<i64>,
) -> Result<Option<(i64, String)>> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let mut stmt = conn.prepare_cached(
        "WITH shown AS (
             SELECT t.origin,t.message_id,t.meeting_id,t.owner_id,t.body FROM transfers t
             WHERE t.origin<0 OR EXISTS(
                SELECT 1 FROM chat_evidence e WHERE e.id=t.origin AND
                    (e.cited>0 OR EXISTS(SELECT 1 FROM chat_step_evidence s WHERE s.evidence_id=e.id))
             )
             UNION ALL SELECT t.origin,t.message_id,t.meeting_id,t.owner_id,f.quote
                FROM transfers t JOIN fragments f ON f.origin=t.origin
             UNION ALL SELECT t.origin,t.message_id,t.meeting_id,t.owner_id,u.excerpt
                FROM transfers t JOIN chat_messages u ON u.origin=t.origin AND u.excerpt IS NOT NULL
             UNION ALL SELECT 0,NULL,id,id,goal FROM meetings WHERE workspace=?1 AND goal<>''
             UNION ALL SELECT 0,NULL,m.id,m.id,p.value FROM meetings m,json_each(m.preparation) p
                WHERE m.workspace=?1 AND m.id IS NOT ?5 AND p.type='text' AND p.value<>''
             UNION ALL SELECT 0,NULL,m.id,m.id,p.value FROM meetings m,json_each(m.preparation,'$.links') p
                WHERE m.workspace=?1 AND m.id IS NOT ?5
             UNION ALL SELECT 0,NULL,id,id,call_url FROM meetings WHERE workspace=?1 AND call_url IS NOT NULL
             UNION ALL SELECT 0,NULL,m.id,m.id,f.quote FROM meetings m
                JOIN fragments f ON f.meeting_id=m.id WHERE m.workspace=?1 AND
                    (f.kind='prepared' OR (f.anchor_source IS NOT NULL AND m.key IS NOT ?2))
         )
         SELECT DISTINCT CASE WHEN m.key IS NOT ?2 OR a.status IS NOT 'completed' THEN 0
             WHEN t.origin IN (SELECT origin FROM local_source_transfers) THEN -t.message_id
             ELSE t.origin END AS origin,t.body,
             o.name,m.key IS ?2 AS own
         FROM shown t
         JOIN meetings m ON m.id=t.meeting_id JOIN meetings o ON o.id=t.owner_id
         LEFT JOIN chat_messages a ON a.id=t.message_id
         WHERE m.workspace=?1 AND o.workspace=?1
            AND NOT (?3 AND m.key IS ?2 AND a.role IS 'user' AND t.body=?4)
         ORDER BY own DESC, origin DESC",
    )?;
    let mut rows = stmt.query((workspace, meeting, repeating_question, text.trim(), editing))?;
    while let Some(row) = rows.next()? {
        let body: String = row.get(1)?;
        if quotes_excerpt(text, &body) {
            let origin: i64 = row.get(0)?;
            if origin != 0
                && conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM available_transfers WHERE origin=?1)",
                    [origin],
                    |row| row.get::<_, bool>(0),
                )?
            {
                return Ok(Some((origin, row.get(2)?)));
            }
            return Ok(Some((0, "другой встречи".into())));
        }
    }
    Ok(None)
}

pub(super) fn require_choice(
    conn: &Connection,
    workspace: &str,
    meeting: Option<&str>,
    text: &str,
    question_mode: Option<&str>,
) -> Result<()> {
    let Some((origin, _)) = pasted(
        conn,
        workspace,
        meeting,
        text,
        question_mode.is_some(),
        None,
    )?
    else {
        return Ok(());
    };
    if question_mode == Some("legacy") && origin < 0 && conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM chat_messages a WHERE a.id=-?1
            AND a.id=(SELECT max(id) FROM chat_messages WHERE meeting_id=a.meeting_id AND role='assistant')
            AND NOT EXISTS(SELECT 1 FROM main.transfers WHERE origin=?1))",
        [origin],
        |row| row.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    Err("Выберите источник вставки или подтвердите самостоятельный текст".into())
}

impl KnowledgeBase {
    pub fn check_paste(&self, meeting: Option<&str>, text: &str) -> Result<Option<(i64, String)>> {
        pasted(&self.conn, &self.workspace, meeting, text, false, None)
    }

    pub fn check_preparation_change(&self, key: &str, text: &str) -> Result<Option<(i64, String)>> {
        let tx = self.conn.unchecked_transaction()?;
        let mid = tx
            .query_row(
                "SELECT id FROM meetings WHERE workspace=?1 AND key=?2",
                (&self.workspace, key),
                |row| row.get(0),
            )
            .optional()?
            .ok_or("Встреча недоступна.")?;
        let source = pasted(&tx, &self.workspace, None, text, false, Some(mid))?;
        tx.commit()?;
        Ok(source)
    }

    pub(super) fn validate_preparation_changes(&self, id: i64, values: &[&str]) -> Result<()> {
        for value in values {
            if pasted(&self.conn, &self.workspace, None, value, false, Some(id))?.is_some() {
                return Err(
                    "Выберите источник вставки или подтвердите самостоятельный текст".into(),
                );
            }
        }
        Ok(())
    }

    pub fn validate_shared(
        &self,
        values: &[&str],
        origin: Option<i64>,
        confirmed_independent: bool,
    ) -> Result<()> {
        if origin.is_some() {
            return Err("Связанный текст нельзя сохранить в общие поля".into());
        }
        if !confirmed_independent {
            for value in values {
                require_choice(&self.conn, &self.workspace, None, value, None)?;
            }
        }
        Ok(())
    }
}
