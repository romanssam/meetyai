use super::{KnowledgeBase, Result};
use rusqlite::params;

pub struct Recording {
    pub directory: String,
    pub identity: Vec<u8>,
    pub files: Vec<(String, Vec<u8>)>,
}

impl KnowledgeBase {
    pub fn validate_recording_owner(&self, meeting: &str) -> Result<()> {
        super::chat::meeting_id(&self.conn, &self.workspace, meeting)?;
        Ok(())
    }

    pub fn register_recording(
        &self,
        meeting: &str,
        directory: &str,
        identity: &[u8],
    ) -> Result<()> {
        let inserted = self.conn.execute(
            "INSERT INTO recording_archives(directory,identity,workspace,meeting_id)
             SELECT ?3,?4,workspace,id FROM meetings WHERE workspace=?1 AND key=?2 AND phase<>'planned'",
            params![self.workspace, meeting, directory, identity],
        )?;
        if inserted != 1 {
            return Err("Встреча для записи недоступна.".into());
        }
        Ok(())
    }

    pub fn register_recording_file(
        &self,
        meeting: &str,
        directory: &str,
        directory_id: &[u8],
        filename: &str,
        identity: &[u8],
    ) -> Result<()> {
        let inserted = self.conn.execute(
            "INSERT INTO recording_files(directory,filename,identity)
             SELECT a.directory,?5,?6 FROM recording_archives a JOIN meetings m ON m.id=a.meeting_id
             WHERE a.workspace=?1 AND m.workspace=?1 AND m.key=?2 AND a.directory=?3 AND a.identity=?4
             AND m.phase<>'planned'",
            params![self.workspace, meeting, directory, directory_id, filename, identity],
        )?;
        if inserted != 1 {
            return Err("Не удалось подтвердить владельца записи.".into());
        }
        Ok(())
    }

    pub fn recording_registered(&self, directory: &str) -> Result<bool> {
        Ok(self.conn.query_one(
            "SELECT EXISTS(SELECT 1 FROM recording_archives WHERE directory=?1)",
            [directory],
            |row| row.get(0),
        )?)
    }

    pub fn pending_recordings(&self) -> Result<Vec<Recording>> {
        self.recordings(None, None)
    }

    pub fn meeting_recordings(&self, key: &str, directory: Option<&str>) -> Result<Vec<Recording>> {
        let tx = self.conn.unchecked_transaction()?;
        let mid = super::chat::meeting_id(&tx, &self.workspace, key)?;
        let records = self.recordings(Some(mid), directory)?;
        tx.commit()?;
        Ok(records)
    }

    fn recordings(&self, meeting: Option<i64>, directory: Option<&str>) -> Result<Vec<Recording>> {
        let mut query = self.conn.prepare(
            "SELECT a.directory,a.identity,f.filename,f.identity
             FROM recording_archives a LEFT JOIN recording_files f ON a.directory=f.directory
             WHERE a.workspace=?1 AND a.meeting_id IS ?2 AND (?3 IS NULL OR a.directory=?3)
             ORDER BY a.directory,f.filename",
        )?;
        let mut rows = query.query((&self.workspace, meeting, directory))?;
        let mut archives: Vec<Recording> = Vec::new();
        while let Some(row) = rows.next()? {
            let directory: String = row.get(0)?;
            if archives.last().is_none_or(|a| a.directory != directory) {
                archives.push(Recording {
                    directory,
                    identity: row.get(1)?,
                    files: Vec::new(),
                });
            }
            if let Some(filename) = row.get(2)? {
                archives
                    .last_mut()
                    .unwrap()
                    .files
                    .push((filename, row.get(3)?));
            }
        }
        Ok(archives)
    }

    pub fn complete_recording_cleanup(&self, recording: &Recording) -> Result<()> {
        self.conn.execute(
            "DELETE FROM recording_archives
             WHERE workspace=?1 AND meeting_id IS NULL AND directory=?2 AND identity=?3",
            params![self.workspace, recording.directory, recording.identity],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_follows_the_owner_transaction_and_survives_reopen() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("db");
        let mut db = KnowledgeBase::open(&path, "one")?;
        let key = db.create_meeting("Meeting", None)?;
        let other = db.create_meeting("Other", None)?;
        db.register_recording(&key, "capture-11-1", b"dir")?;
        db.register_recording(&other, "capture-12-2", b"second")?;
        assert!(
            db.register_recording_file(&other, "capture-11-1", b"dir", "system.wav", b"bad")
                .is_err()
        );
        assert!(
            db.register_recording_file(&key, "capture-11-1", b"dir", "../system.wav", b"bad")
                .is_err()
        );
        db.register_recording_file(&key, "capture-11-1", b"dir", "system.wav", b"file")?;
        let tx = db.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM meetings WHERE key=?1", [&key])?;
        tx.rollback()?;
        assert!(db.pending_recordings()?.is_empty());
        db.delete_meeting(&key)?;
        assert!(db.validate_recording_owner(&key).is_err());
        db.validate_recording_owner(&other)?;
        assert!(
            db.register_recording_file(&key, "capture-11-1", b"dir", "system.txt", b"late")
                .is_err()
        );
        drop(db);
        let foreign = KnowledgeBase::open(&path, "two")?;
        assert!(foreign.pending_recordings()?.is_empty());
        let db = KnowledgeBase::open(&path, "one")?;
        let pending = db.pending_recordings()?;
        assert_eq!(pending.len(), 1);
        let archive = &pending[0];
        assert_eq!(archive.directory, "capture-11-1");
        assert_eq!(archive.files, [("system.wav".into(), b"file".to_vec())]);
        foreign.complete_recording_cleanup(archive)?;
        assert_eq!(db.pending_recordings()?.len(), 1);
        db.complete_recording_cleanup(archive)?;
        db.complete_recording_cleanup(archive)?;
        assert!(db.pending_recordings()?.is_empty());
        assert!(db.recording_registered("capture-12-2")?);
        Ok(())
    }
}
