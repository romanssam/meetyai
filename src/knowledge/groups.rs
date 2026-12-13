use rusqlite::{Connection, TransactionBehavior};

use super::{KnowledgeBase, Result};

#[derive(Debug, serde::Serialize)]
pub struct MeetingGroup {
    pub key: String,
    pub name: String,
    pub collapsed: bool,
}

pub(super) fn group_id(
    conn: &Connection,
    workspace: &str,
    key: Option<&str>,
) -> Result<Option<i64>> {
    Ok(key
        .map(|key| {
            conn.query_row(
                "SELECT id FROM meeting_groups WHERE workspace=?1 AND key=?2",
                (workspace, key),
                |row| row.get(0),
            )
        })
        .transpose()?)
}

fn existing(changed: usize) -> Result<()> {
    if changed != 1 {
        return Err("Группа или встреча недоступна".into());
    }
    Ok(())
}

fn group_name(name: &str) -> Result<&str> {
    if name.trim().is_empty() {
        return Err("Введите название группы".into());
    }
    Ok(name.trim())
}

impl KnowledgeBase {
    pub fn list_groups(&self) -> Result<Vec<MeetingGroup>> {
        Ok(self
            .conn
            .prepare(
                "SELECT key,name,collapsed FROM meeting_groups WHERE workspace=?1 ORDER BY id",
            )?
            .query_map([&self.workspace], |row| {
                Ok(MeetingGroup {
                    key: row.get(0)?,
                    name: row.get(1)?,
                    collapsed: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_group(&self, name: &str) -> Result<String> {
        Ok(self.conn.query_row(
            "INSERT INTO meeting_groups(workspace,name) VALUES(?1,?2) RETURNING key",
            (&self.workspace, group_name(name)?),
            |row| row.get(0),
        )?)
    }

    pub fn rename_group(&self, key: &str, name: &str) -> Result<()> {
        existing(self.conn.execute(
            "UPDATE meeting_groups SET name=?3 WHERE workspace=?1 AND key=?2",
            (&self.workspace, key, group_name(name)?),
        )?)
    }

    pub fn set_group_collapsed(&self, key: &str, collapsed: bool) -> Result<()> {
        existing(self.conn.execute(
            "UPDATE meeting_groups SET collapsed=?3 WHERE workspace=?1 AND key=?2",
            (&self.workspace, key, collapsed),
        )?)
    }

    pub fn delete_group(&self, key: &str) -> Result<()> {
        existing(self.conn.execute(
            "DELETE FROM meeting_groups WHERE workspace=?1 AND key=?2",
            (&self.workspace, key),
        )?)
    }

    pub fn move_meeting(&self, key: &str, group: Option<&str>) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let group = group_id(&tx, &self.workspace, group)?;
        existing(tx.execute(
            "UPDATE meetings SET group_id=?3 WHERE workspace=?1 AND key=?2",
            (&self.workspace, key, group),
        )?)?;
        tx.commit()?;
        Ok(())
    }

    pub fn unlink_meeting(&self, key: &str) -> Result<()> {
        existing(self.conn.execute("UPDATE meetings SET linked_id=NULL WHERE workspace=?1 AND key=?2 AND linked_id IS NOT NULL",
            (&self.workspace,key))?)
    }

    pub fn delete_meeting(&self, key: &str) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        existing(tx.execute(
            "DELETE FROM meetings WHERE workspace=?1 AND key=?2",
            (&self.workspace, key),
        )?)?;
        tx.commit()?;
        Ok(())
    }
}
