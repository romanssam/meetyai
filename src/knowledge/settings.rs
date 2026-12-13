use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{KnowledgeBase, Result, chat::active};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolGrant {
    pub server_key: String,
    pub version: String,
    pub tool: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Attempt {
    pub agent: String,
    pub fingerprint: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub summary: Option<String>,
    pub tool: Option<ToolGrant>,
    pub manual: bool,
}

fn valid(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 1024 && !value.contains(char::is_control)
}

impl ToolGrant {
    fn validate(&self) -> Result<()> {
        if !valid(&self.server_key) || !valid(&self.version) || !valid(&self.tool) {
            return Err("Не удалось определить версию подключения".into());
        }
        Ok(())
    }

    fn require(&self, conn: &Connection, workspace: &str) -> Result<()> {
        self.validate()?;
        let allowed = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM usable_tools
            WHERE workspace=?1 AND server_key=?2 AND version=?3 AND tool=?4)",
            (workspace, &self.server_key, &self.version, &self.tool),
            |row| row.get::<_, bool>(0),
        )?;
        if !allowed {
            return Err("Подключение или инструмент недоступны".into());
        }
        Ok(())
    }
}

pub(super) fn read_attempt(
    conn: &Connection,
    workspace: &str,
    key: &str,
    assistant: i64,
) -> Result<Option<Attempt>> {
    let value: Option<String> = conn.query_row(
        "SELECT a.attempt FROM readable_messages a JOIN meetings m ON m.id=a.meeting_id
         WHERE m.workspace=?1 AND m.key=?2 AND a.id=?3 AND a.role='assistant' AND a.readable",
        (workspace, key, assistant),
        |row| row.get(0),
    )?;
    Ok(value.as_deref().map(serde_json::from_str).transpose()?)
}

pub(super) fn attach_tool(
    conn: &Connection,
    workspace: &str,
    assistant: i64,
    attempt: &Attempt,
) -> Result<()> {
    if let Some(grant) = &attempt.tool {
        grant.require(conn, workspace)?;
        conn.execute(
            "INSERT OR IGNORE INTO message_tools(message_id,server_key,version,tool)
            VALUES(?1,?2,?3,?4)",
            (assistant, &grant.server_key, &grant.version, &grant.tool),
        )?;
    }
    Ok(())
}

impl KnowledgeBase {
    pub fn load_settings(&self) -> Result<Option<(i64, Value)>> {
        let data: Option<(i64, String)> = self
            .conn
            .query_row(
                "SELECT revision, config FROM workspace_settings WHERE workspace=?1",
                [&self.workspace],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        data.map(|(rev, json)| Ok((rev, serde_json::from_str(&json)?)))
            .transpose()
    }

    pub fn save_settings(
        &self,
        expected_revision: i64,
        sanitized: &Value,
        enabled: &[ToolGrant],
    ) -> Result<i64> {
        if !sanitized.is_object() {
            return Err("Неверный формат настроек".into());
        }
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let revision: i64 = tx.query_row(
            "SELECT coalesce((SELECT revision FROM workspace_settings WHERE workspace=?1),0)",
            [&self.workspace],
            |row| row.get(0),
        )?;
        if revision != expected_revision {
            return Err("Настройки изменились. Откройте их заново".into());
        }
        tx.execute(
            "INSERT INTO workspace_settings(workspace,revision,config) VALUES(?1,?2,?3)
            ON CONFLICT(workspace) DO UPDATE SET revision=excluded.revision,config=excluded.config",
            (&self.workspace, revision + 1, sanitized.to_string()),
        )?;
        let previous = tx
            .prepare(
                "SELECT server_key,version,tool FROM enabled_tools WHERE workspace=?1 AND active",
            )?
            .query_map([&self.workspace], |row| {
                Ok(ToolGrant {
                    server_key: row.get(0)?,
                    version: row.get(1)?,
                    tool: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for grant in previous.iter().filter(|grant| !enabled.contains(grant)) {
            tx.execute("UPDATE enabled_tools SET active=0 WHERE workspace=?1 AND server_key=?2 AND version=?3 AND tool=?4",
                (&self.workspace,&grant.server_key,&grant.version,&grant.tool))?;
        }
        for grant in enabled.iter().filter(|grant| !previous.contains(grant)) {
            grant.validate()?;
            let added = tx.execute(
                "INSERT OR IGNORE INTO enabled_tools(workspace,server_key,version,tool,active)
                VALUES(?1,?2,?3,?4,1)",
                (
                    &self.workspace,
                    &grant.server_key,
                    &grant.version,
                    &grant.tool,
                ),
            )?;
            if added != 1 {
                return Err("Повторное подключение требует новой версии".into());
            }
        }
        tx.commit()?;
        Ok(revision + 1)
    }

    pub fn set_verified_tools(&self, tools: &[ToolGrant]) -> Result<()> {
        self.conn.execute("DELETE FROM verified_tools", [])?;
        let tx = self.conn.unchecked_transaction()?;
        for grant in tools {
            grant.validate()?;
            tx.execute(
                "INSERT INTO verified_tools(server_key,version,tool) VALUES(?1,?2,?3)",
                (&grant.server_key, &grant.version, &grant.tool),
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn bind_attempt(&self, meeting: &str, assistant: i64, attempt: &Attempt) -> Result<()> {
        if !valid(&attempt.agent)
            || !valid(&attempt.fingerprint)
            || (attempt.manual && attempt.tool.is_none())
        {
            return Err("Параметры запуска не подтверждены".into());
        }
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        active(&tx, &self.workspace, meeting, assistant)?;
        if tx.execute(
            "UPDATE chat_messages SET attempt=?2 WHERE id=?1 AND attempt IS NULL AND body=''",
            (assistant, serde_json::to_string(attempt)?),
        )? != 1
        {
            return Err("Для этого ответа параметры уже выбраны".into());
        }
        attach_tool(&tx, &self.workspace, assistant, attempt)?;
        tx.commit()?;
        Ok(())
    }

    pub fn attempt(&self, meeting: &str, assistant: i64) -> Result<Option<Attempt>> {
        read_attempt(&self.conn, &self.workspace, meeting, assistant)
    }

    pub fn change_model(&self, meeting: &str, assistant: i64, from: &str, to: &str) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        active(&tx, &self.workspace, meeting, assistant)?;
        if !valid(to) || tx.execute(
            "UPDATE chat_messages SET attempt=json_set(attempt,'$.model',?3)
             WHERE id=?1 AND json_extract(attempt,'$.agent')='codex' AND json_extract(attempt,'$.model')=?2",
            (assistant,from,to),
        )? != 1 {
            return Err("Не удалось подтвердить смену модели".into());
        }
        tx.commit()?;
        Ok(())
    }

    pub fn record_tool_excerpt(
        &self,
        meeting: &str,
        assistant: i64,
        grant: &ToolGrant,
        title: &str,
        quote: &str,
    ) -> Result<i64> {
        if !valid(title) || quote.trim().is_empty() {
            return Err("Не удалось проверить выдержку инструмента".into());
        }
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mid = active(&tx, &self.workspace, meeting, assistant)?;
        let attempt = read_attempt(&tx, &self.workspace, meeting, assistant)?;
        if attempt
            .as_ref()
            .filter(|a| a.manual)
            .and_then(|a| a.tool.as_ref())
            != Some(grant)
        {
            return Err("Инструмент не соответствует запросу".into());
        }
        grant.require(&tx, &self.workspace)?;
        let evidence:i64=tx.query_row(
            "INSERT INTO chat_evidence(assistant_id,fragment_id,anchor_quote,kind,title,quote,owner_id)
             VALUES(?1,0,'','mcp',?2,?3,?4) RETURNING id",
            (assistant,title,quote,mid),|row|row.get(0))?;
        tx.execute(
            "INSERT INTO chat_dependencies(message_id,evidence_id) VALUES(?1,?2)",
            (assistant, evidence),
        )?;
        tx.commit()?;
        Ok(evidence)
    }
}
