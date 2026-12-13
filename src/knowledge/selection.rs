use rusqlite::{Connection, OptionalExtension};

use super::{Hit, KnowledgeBase, Result, chat::active, read_hit};

pub(super) fn terms(query: &str) -> String {
    query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() > 1)
        .filter(|word| {
            !matches!(
                word.to_lowercase().as_str(),
                "как"
                    | "что"
                    | "где"
                    | "это"
                    | "по"
                    | "из"
                    | "the"
                    | "is"
                    | "мы"
                    | "вы"
                    | "чем"
                    | "чём"
                    | "на"
                    | "за"
                    | "раз"
                    | "про"
                    | "или"
                    | "для"
                    | "нам"
                    | "то"
            )
        })
        .take(32)
        .map(|word| format!("\"{word}\""))
        .collect::<Vec<_>>()
        .join(" OR ")
}

fn asks_about_past(text: &str, has_link: bool) -> bool {
    let lower = text.to_lowercase();
    if !has_link {
        return [
            "в прошлый раз",
            "на прошлой встреч",
            "в предыдущем чат",
            "last meeting",
            "last time",
        ]
        .iter()
        .any(|phrase| lower.contains(phrase));
    }
    [
        "прошл",
        "предыдущ",
        "договорил",
        "ранее",
        "раньше",
        "в тот раз",
        "на той встреч",
        "вчера",
        "last meeting",
        "last time",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

struct Scope {
    question: i64,
    past: bool,
    linked: bool,
}

fn scope(conn: &Connection, mid: i64, assistant: i64) -> Result<Scope> {
    Ok(conn.query_row(
        "SELECT id,mode,body,origin,(SELECT linked_id IS NOT NULL FROM meetings WHERE id=?1) FROM chat_messages
        WHERE meeting_id=?1 AND role='user' AND id<?2 ORDER BY id DESC LIMIT 1",
        (mid, assistant),
        |row| {
            let past = asks_about_past(&row.get::<_, String>(2)?,row.get(4)?);
            Ok(Scope {
                question: row.get(0)?,
                past,
                linked: past
                    || row.get::<_, String>(1)? != "independent"
                    || row.get::<_, Option<i64>>(3)?.is_some(),
            })
        },
    )?)
}

fn originals(
    conn: &Connection,
    mid: i64,
    scope: &Scope,
    terms: &str,
    limit: usize,
) -> Result<Vec<Hit>> {
    let mut hits = Vec::new();
    for (view, index, rowid) in [
        ("linked_notes", "fragment_fts", "h.id"),
        ("message_hits", "message_fts", "-h.id"),
    ] {
        if !scope.linked && view == "linked_notes" {
            continue;
        }
        let (join, filter, rank) = if terms.is_empty() {
            (String::new(), String::new(), String::new())
        } else {
            (
                format!("JOIN {index} ON {index}.rowid={rowid}"),
                format!("AND {index} MATCH ?4"),
                format!("{index}.rank,"),
            )
        };
        let sql = format!(
            "SELECT h.* FROM {view} h JOIN meetings r ON r.id=h.scope_id {join}
            WHERE h.scope_id=?1 AND -h.id<?2 AND
                (CASE WHEN h.meeting_key=r.key THEN ?3 ELSE ?5 END) {filter}
            ORDER BY {rank} {rowid} DESC LIMIT ?6"
        );
        let entries = conn
            .prepare_cached(&sql)?
            .query_map(
                (
                    mid,
                    scope.question,
                    !scope.past,
                    terms,
                    scope.linked,
                    limit as i64,
                ),
                read_hit,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if let Some((first, rest)) = entries.split_first() {
            hits.insert(hits.len().min(1), first.clone());
            hits.extend_from_slice(rest);
        }
    }
    hits.truncate(limit);
    Ok(hits)
}

pub(super) fn validate_hit(conn: &Connection, mid: i64, assistant: i64, hit: &Hit) -> Result<()> {
    let scope = scope(conn, mid, assistant)?;
    let now=conn.query_row(
        "SELECT * FROM permitted_fragments WHERE scope_id=?1 AND id=?2 AND (origin IS NULL OR ?3)
         UNION ALL SELECT * FROM linked_notes WHERE scope_id=?1 AND id=?2 AND ?3
         UNION ALL SELECT * FROM message_hits WHERE scope_id=?1 AND id=?2 AND -id<?4
             AND (?3 OR meeting_key=(SELECT key FROM meetings WHERE id=?1))",
        (mid,hit.id,scope.linked,scope.question),read_hit).optional()?;
    if now.as_ref() != Some(hit) {
        return Err("Источник изменился или доступ отозван".into());
    }
    Ok(())
}

impl KnowledgeBase {
    pub fn search_for_turn(
        &self,
        meeting: &str,
        assistant: i64,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Hit>> {
        let tx = self.conn.unchecked_transaction()?;
        let mid = active(&tx, &self.workspace, meeting, assistant)?;
        let limit = limit.min(32);
        if limit == 0 || query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let scope = scope(&tx, mid, assistant)?;
        let words = terms(query);
        if scope.past {
            let hits = originals(&tx, mid, &scope, &words, limit)?;
            if hits.is_empty() && !words.is_empty() {
                return originals(&tx, mid, &scope, "", limit.min(4));
            }
            return Ok(hits);
        }
        let mut hits = self.search_ranked(meeting, query, limit)?;
        hits.retain(|hit| scope.linked || hit.origin.is_none());
        if query.to_lowercase().contains("замет") {
            if let Some(index) = hits.iter().position(|hit| hit.kind == "note") {
                hits.swap(0, index);
            } else if let Some(note) = tx
                .query_row(
                    "SELECT * FROM permitted_fragments WHERE scope_id=?1 AND kind='note'
                 AND (origin IS NULL OR ?2) ORDER BY id DESC LIMIT 1",
                    (mid, scope.linked),
                    read_hit,
                )
                .optional()?
            {
                hits.insert(0, note);
            }
        }
        if !words.is_empty() {
            let more = originals(&tx, mid, &scope, &words, limit)?;
            if !more.is_empty() {
                let index = hits.len().min(1);
                hits.splice(index..index, more);
            }
        }
        hits.truncate(limit);
        Ok(hits)
    }
}
