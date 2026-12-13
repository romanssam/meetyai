use super::{KnowledgeBase, Result, chat::active};
use rusqlite::{Connection, TransactionBehavior, params};

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkStep {
    pub id: i64,
    pub kind: String,
    pub server: String,
    pub tool: String,
    pub params: String,
    pub status: String,
    pub duration_ms: Option<i64>,
    pub detail: String,
    pub evidence_ids: Vec<i64>,
}

impl WorkStep {
    pub fn event(detail: &str) -> Self {
        Self {
            id: 0,
            kind: "event".into(),
            server: String::new(),
            tool: String::new(),
            params: String::new(),
            status: "completed".into(),
            duration_ms: None,
            detail: detail.into(),
            evidence_ids: Vec::new(),
        }
    }

    pub fn search(words: usize, limit: usize) -> Self {
        Self {
            kind: "tool".into(),
            server: "MeetyAI".into(),
            tool: "search_knowledge".into(),
            params: format!("Слов в запросе — {words}, лимит — {limit}"),
            status: "running".into(),
            ..Self::event("Поиск в доступных материалах")
        }
    }

    pub fn handbook() -> Self {
        Self {
            kind: "tool".into(),
            server: "project_handbook".into(),
            tool: "handbook_project".into(),
            params: "Проект accountingsystemfrontend".into(),
            status: "running".into(),
            ..Self::event("Проверка опубликованной ревизии")
        }
    }
}

impl KnowledgeBase {
    pub fn write_step(&self, meeting: &str, assistant: i64, step: &mut WorkStep) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        active(&tx, &self.workspace, meeting, assistant)?;

        if step.id == 0 {
            step.id=tx.query_row("INSERT INTO chat_steps(assistant_id,kind,server,tool,params,status,duration_ms,detail)
                VALUES(?1,?2,?3,?4,?5,?6,?7,?8) RETURNING id",
                params![assistant,step.kind,step.server,step.tool,step.params,step.status,step.duration_ms,step.detail],|row|row.get(0))?;
        } else if tx.execute(
            "UPDATE chat_steps SET status=?3,duration_ms=?4,detail=?5
            WHERE assistant_id=?1 AND id=?2 AND status='running'",
            params![
                assistant,
                step.id,
                step.status,
                step.duration_ms,
                step.detail
            ],
        )? != 1
        {
            return Err("Вызов уже завершён".into());
        }
        for evidence in &step.evidence_ids {
            if tx.execute(
                "INSERT INTO chat_step_evidence(step_id,evidence_id)
                SELECT ?1,id FROM readable_evidence WHERE assistant_id=?2 AND id=?3",
                (step.id, assistant, evidence),
            )? != 1
            {
                return Err("Источник недоступен".into());
            }
        }
        tx.commit()?;
        Ok(())
    }
}

pub(super) fn steps(conn: &Connection, assistant: i64) -> Result<Vec<WorkStep>> {
    let mut stmt=conn.prepare_cached("SELECT id,kind,server,tool,params,status,duration_ms,detail FROM chat_steps WHERE assistant_id=?1 ORDER BY id")?;
    let mut evidence=conn.prepare_cached("SELECT l.evidence_id FROM chat_step_evidence l
        JOIN readable_evidence e ON e.id=l.evidence_id WHERE l.step_id=?1 AND e.assistant_id=?2 ORDER BY l.evidence_id")?;
    let mut out = Vec::new();
    let mut rows = stmt.query([assistant])?;
    while let Some(row) = rows.next()? {
        let id = row.get(0)?;
        let evidence_ids = evidence
            .query_map((id, assistant), |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        out.push(WorkStep {
            id,
            kind: row.get(1)?,
            server: row.get(2)?,
            tool: row.get(3)?,
            params: row.get(4)?,
            status: row.get(5)?,
            duration_ms: row.get(6)?,
            detail: row.get(7)?,
            evidence_ids,
        });
    }
    Ok(out)
}
