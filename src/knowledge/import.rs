use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Read;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Deserialize;
use url::Url;

use super::{KnowledgeBase, Result};

pub(super) fn public_link(link: &str) -> bool {
    let Ok(url) = Url::parse(link) else {
        return false;
    };
    let path = percent_encoding::percent_decode_str(url.path()).decode_utf8_lossy();
    matches!(url.scheme(), "file" | "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && super::safety::check(&path).is_ok()
        && [url.query(), url.fragment()]
            .into_iter()
            .flatten()
            .all(|part| {
                url::form_urlencoded::parse(part.as_bytes()).all(|(name, value)| {
                    !super::safety::credential_field(&name)
                        && super::safety::check(&name).is_ok()
                        && super::safety::check(&value).is_ok()
                })
            })
}

#[derive(Debug, Clone, Deserialize)]
pub struct SourceImport {
    pub key: String,
    pub revision: i64,
    pub recorded_at: String,
    pub fragments: Vec<SourceFragment>,
    #[serde(default)]
    pub related: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SourceFragment {
    pub key: String,
    pub text: String,
    pub link: Option<String>,
    pub time_ms: Option<i64>,
}

fn validate_key(key: &str) -> Result<()> {
    if key.is_empty() || key != key.trim() || key.contains(char::is_control) {
        return Err("invalid source or fragment key".into());
    }
    Ok(())
}

impl SourceImport {
    fn validate(&self) -> Result<()> {
        validate_key(&self.key)?;
        if self.revision < 1 || self.recorded_at.trim().is_empty() {
            return Err("a source needs a positive revision and a recording date".into());
        }
        let mut keys = HashSet::new();
        for fragment in &self.fragments {
            validate_key(&fragment.key)?;
            if !keys.insert(&fragment.key) {
                return Err("duplicate fragment key in source revision".into());
            }
            if fragment.text.trim().is_empty() {
                return Err("an imported fragment needs a quote".into());
            }
            if fragment.link.is_none() && fragment.time_ms.is_none() {
                return Err("an imported fragment needs a link or timecode".into());
            }
            if fragment.time_ms.is_some_and(|ms| ms < 0) {
                return Err("a fragment timecode must be nonnegative".into());
            }
            if fragment
                .link
                .as_deref()
                .is_some_and(|link| !public_link(link))
            {
                return Err("unsupported source link or embedded credentials".into());
            }
        }
        for target in &self.related {
            validate_key(target)?;
        }
        Ok(())
    }
}

impl KnowledgeBase {
    pub fn allow_new_source(&mut self, key: &str) -> Result<()> {
        allow_new_source(&self.conn, &self.workspace, key)
    }

    pub fn set_access(&mut self, key: &str, allowed: bool) -> Result<()> {
        validate_key(key)?;
        self.conn.execute(
            "INSERT INTO sources(workspace, key, allowed) VALUES (?1, ?2, ?3)
             ON CONFLICT(workspace, key) DO UPDATE SET allowed = excluded.allowed",
            params![self.workspace, key, allowed],
        )?;
        Ok(())
    }

    pub fn import_json(&mut self, reader: impl Read) -> Result<()> {
        self.import(&serde_json::from_reader(reader)?)
    }

    pub fn import(&mut self, source: &SourceImport) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        import_revision(&tx, &self.workspace, source)?;
        tx.commit()?;
        Ok(())
    }

    pub fn seed_context(&mut self, key: &str, name: &str, sources: &[SourceImport]) -> Result<()> {
        validate_key(key)?;
        if name.trim().is_empty() {
            return Err("a project context needs a name".into());
        }
        let keys: BTreeSet<_> = sources.iter().map(|source| source.key.as_str()).collect();
        if keys.len() != sources.len() {
            return Err("duplicate source keys in bundle".into());
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let created = tx.execute(
            "INSERT INTO contexts (workspace, key, name, goal, body) VALUES (?1, ?2, ?3, '', '')
             ON CONFLICT(workspace, key) DO NOTHING",
            params![self.workspace, key, name],
        )? == 1;
        let (context_id, saved_name): (i64, String) = tx.query_row(
            "SELECT id, name FROM contexts WHERE workspace = ?1 AND key = ?2",
            params![self.workspace, key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if !created {
            let existing = tx
                .prepare(
                    "SELECT s.key FROM context_sources cs JOIN sources s ON s.id = cs.source_id
                 WHERE cs.context_id = ?1 ORDER BY s.key",
                )?
                .query_map([context_id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if saved_name != name || !keys.iter().copied().eq(existing.iter().map(String::as_str)) {
                return Err("a different project context already uses this key".into());
            }
        }
        for source in sources {
            allow_new_source(&tx, &self.workspace, &source.key)?;
            import_revision(&tx, &self.workspace, source)?;
            if created {
                tx.execute(
                    "INSERT INTO context_sources (context_id, source_id)
                     SELECT ?1, id FROM sources WHERE workspace = ?2 AND key = ?3",
                    params![context_id, self.workspace, source.key],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_source(&mut self, key: &str) -> Result<()> {
        validate_key(key)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM relations WHERE target_key = ?2
             AND source_id IN (SELECT id FROM sources WHERE workspace = ?1)",
            params![self.workspace, key],
        )?;
        tx.execute(
            "DELETE FROM sources WHERE workspace = ?1 AND key = ?2",
            params![self.workspace, key],
        )?;
        tx.commit()?;
        Ok(())
    }
}

fn allow_new_source(conn: &Connection, workspace: &str, key: &str) -> Result<()> {
    validate_key(key)?;
    conn.execute(
        "INSERT INTO sources(workspace, key, allowed) VALUES (?1, ?2, 1)
         ON CONFLICT(workspace, key) DO NOTHING",
        (workspace, key),
    )?;
    Ok(())
}

fn import_revision(tx: &Transaction<'_>, workspace: &str, source: &SourceImport) -> Result<()> {
    source.validate()?;
    let (id, revision): (i64, Option<i64>) = tx
        .query_row(
            "SELECT id, revision FROM sources WHERE workspace = ?1 AND key = ?2 AND allowed = 1",
            params![workspace, source.key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or("source import requires current access")?;

    if revision == Some(source.revision) {
        return Ok(());
    }
    if revision.is_some_and(|current| current > source.revision) {
        return Err("source revision is older than the imported revision".into());
    }

    let mut previous = tx
        .prepare("SELECT key, id FROM fragments WHERE source_id = ?1")?
        .query_map([id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<HashMap<_, _>>>()?;

    {
        let mut write = tx.prepare(
            "INSERT INTO fragments(source_id, kind, key, quote, link, time_ms)
                 VALUES (?1, 'source', ?2, ?3, ?4, ?5)
                 ON CONFLICT(source_id, key) DO UPDATE SET
                    quote = excluded.quote, link = excluded.link, time_ms = excluded.time_ms",
        )?;
        for fragment in &source.fragments {
            write.execute(params![
                id,
                fragment.key,
                fragment.text,
                fragment.link,
                fragment.time_ms
            ])?;
            previous.remove(&fragment.key);
        }
    }
    for stale in previous.values() {
        tx.execute("DELETE FROM fragments WHERE id = ?1", [stale])?;
    }
    tx.execute("DELETE FROM relations WHERE source_id = ?1", [id])?;
    for target in &source.related {
        tx.execute(
            "INSERT INTO relations(source_id, target_key) VALUES (?1, ?2)
                 ON CONFLICT(source_id, target_key) DO NOTHING",
            params![id, target],
        )?;
    }
    tx.execute(
        "UPDATE sources SET revision = ?2, recorded_at = ?3 WHERE id = ?1",
        params![id, source.revision, source.recorded_at],
    )?;
    Ok(())
}
