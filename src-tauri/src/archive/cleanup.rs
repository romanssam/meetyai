use std::fs;
use std::io::{Error, ErrorKind};
use std::path::Path;

use meetyai::knowledge::{KnowledgeBase, Recording};
use serde::Serialize;

use super::{base, handles};

const UNKNOWN: &str =
    "У старых записей нет подтверждённого владельца. Они сохранены в папке записей.";
const CHANGED: &str = "Папка или файл записи изменились. Неподтверждённые файлы сохранены.";
const BLOCKED: &str =
    "Не удалось удалить часть записей. Закройте открытые файлы и повторите очистку.";
const UNAVAILABLE: &str = "Не удалось проверить записи. Повторите очистку.";

#[derive(Clone, Default, Serialize)]
pub(crate) struct Cleanup {
    pub pending: usize,
    pub retryable: bool,
    pub warnings: Vec<String>,
}

impl Cleanup {
    fn failed(pending: usize, message: &str) -> Self {
        Self {
            pending,
            retryable: true,
            warnings: vec![message.into()],
        }
    }

    fn warn(&mut self, message: &str) {
        self.retryable |= message != UNKNOWN;
        if !self.warnings.iter().any(|w| w == message) {
            self.warnings.push(message.into());
        }
    }
}

pub(crate) fn cleanup(db: &KnowledgeBase) -> Cleanup {
    match base() {
        Ok(path) => cleanup_at(db, &path),
        Err(_) => Cleanup::failed(0, UNAVAILABLE),
    }
}

fn cleanup_at(db: &KnowledgeBase, path: &Path) -> Cleanup {
    let mut report = Cleanup::default();
    let Ok(archives) = db.pending_recordings() else {
        return Cleanup::failed(0, UNAVAILABLE);
    };
    let root = match handles::Root::open(path, false) {
        Ok(root) => Some(root),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Cleanup::failed(archives.len(), warning(&e)),
    };
    if root.is_some() {
        match has_unregistered(db, path) {
            Ok(true) => report.warn(UNKNOWN),
            Ok(false) => {}
            Err(_) => report.warn(UNAVAILABLE),
        }
    }
    for archive in archives {
        if let Some(root) = &root
            && let Err(e) = remove_archive(root, &archive)
        {
            report.warn(warning(&e));
            report.pending += 1;
            continue;
        }
        if db.complete_recording_cleanup(&archive).is_err() {
            report.warn(UNAVAILABLE);
            report.pending += 1;
        }
    }
    report
}

fn warning(e: &Error) -> &'static str {
    match e.kind() {
        ErrorKind::InvalidData
        | ErrorKind::NotADirectory
        | ErrorKind::IsADirectory
        | ErrorKind::DirectoryNotEmpty => CHANGED,
        _ => BLOCKED,
    }
}

fn has_unregistered(db: &KnowledgeBase, path: &Path) -> meetyai::knowledge::Result<bool> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if let Some(name) = entry.file_name().to_str()
            && name.starts_with("capture-")
            && !db.recording_registered(name)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn remove_archive(root: &handles::Root, archive: &Recording) -> std::io::Result<()> {
    let valid = archive
        .directory
        .strip_prefix("capture-")
        .and_then(|name| name.split_once('-'))
        .is_some_and(|(ns, pid)| ns.parse::<u128>().is_ok() && pid.parse::<u32>().is_ok());
    if !valid {
        return Err(ErrorKind::InvalidData.into());
    }
    let dir = match root.directory(&archive.directory, false) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        opened => opened?,
    };
    if handles::identity(&dir)? != archive.identity {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut failure = None;
    for (name, expected) in &archive.files {
        let result = handles::track(&dir, name, false).and_then(|file| {
            if handles::identity(&file)? != *expected {
                return Err(ErrorKind::InvalidData.into());
            }
            handles::remove(&file)
        });
        if let Err(e) = result
            && e.kind() != ErrorKind::NotFound
        {
            failure = Some(e);
        }
    }
    match failure {
        Some(e) => Err(e),
        None => handles::remove(&dir),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Directory, TrackArchive};
    use super::*;
    use meetyai::device::Source;
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::PathBuf;
    use std::time::Duration;

    struct Fixture {
        root: tempfile::TempDir,
        db: KnowledgeBase,
        meeting: String,
    }

    impl Fixture {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let mut db = KnowledgeBase::open(root.path().join("db"), "test").unwrap();
            let meeting = db.create_meeting("A", None).unwrap();
            Self { root, db, meeting }
        }

        fn reopen(&self) -> KnowledgeBase {
            KnowledgeBase::open(self.root.path().join("db"), "test").unwrap()
        }

        fn base(&self) -> PathBuf {
            self.root.path().join("recordings")
        }

        fn record(&self, meeting: Option<&str>) -> PathBuf {
            let owner = meeting.map(|key| (self.reopen(), key.to_owned()));
            let dir = Directory::create(&self.base(), owner).unwrap();
            let mut track = TrackArchive::open(&dir, Source::System, 8000, 1, true, true).unwrap();
            track.write_audio(Duration::ZERO, &[0.25; 80]).unwrap();
            track.write_line("Private text").unwrap();
            track.close().unwrap();
            dir.path
        }

        fn delete(&self) -> Cleanup {
            self.db.delete_meeting(&self.meeting).unwrap();
            cleanup_at(&self.db, &self.base())
        }
    }

    #[test]
    fn removes_only_owned_archives_and_warns_about_unknown_legacy_owners() {
        let mut fx = Fixture::new();
        let other = fx.db.create_meeting("B", None).unwrap();
        let own = fx.record(Some(&fx.meeting));
        let missing = fx.record(Some(&fx.meeting));
        fs::remove_file(missing.join("system.txt")).unwrap();
        let foreign = fx.record(Some(&other));
        let offline = fx.record(None);
        let legacy = fx.base().join("capture-1-2");
        fs::create_dir(&legacy).unwrap();
        fs::write(legacy.join("system.txt"), "Private text").unwrap();
        let result = fx.delete();
        assert_eq!(result.pending, 0);
        assert_eq!(result.warnings, [UNKNOWN]);
        assert!(!result.retryable);
        assert!(!own.exists() && !missing.exists());
        for dir in [foreign, offline, legacy] {
            assert_eq!(
                fs::read_to_string(dir.join("system.txt")).unwrap().trim(),
                "Private text"
            );
        }
    }

    #[test]
    fn locked_file_retries_after_restart_without_losing_the_job() {
        let fx = Fixture::new();
        let dir = fx.record(Some(&fx.meeting));
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(dir.join("system.wav"))
            .unwrap();
        let result = fx.delete();
        assert_eq!(result.pending, 1);
        assert_eq!(result.warnings, [BLOCKED]);
        assert!(result.retryable);
        assert!(!dir.join("system.txt").exists());
        assert!(dir.join("system.wav").exists());
        drop(lock);
        let db = fx.reopen();
        for _ in 0..2 {
            let result = cleanup_at(&db, &fx.base());
            assert_eq!(result.pending, 0);
            assert!(result.warnings.is_empty());
            assert!(!dir.exists());
        }
    }

    #[test]
    fn replacement_unexpected_files_and_hard_links_are_preserved() {
        let fx = Fixture::new();
        let replaced = fx.record(Some(&fx.meeting));
        let linked = fx.record(Some(&fx.meeting));
        let extra = fx.record(Some(&fx.meeting));
        let moved = fx.record(Some(&fx.meeting));
        let external = fx.root.path().join("external.txt");
        fs::rename(replaced.join("system.txt"), &external).unwrap();
        fs::write(replaced.join("system.txt"), "replacement").unwrap();
        fs::hard_link(
            linked.join("system.txt"),
            fx.root.path().join("another.txt"),
        )
        .unwrap();
        fs::write(extra.join("other.txt"), "unrelated").unwrap();
        fs::rename(&moved, fx.root.path().join("moved")).unwrap();
        fs::create_dir(&moved).unwrap();
        fs::write(moved.join("system.wav"), "unrelated").unwrap();
        assert_eq!(fx.delete().pending, 4);
        let retry = cleanup_at(&fx.reopen(), &fx.base());
        assert_eq!(retry.pending, 4);
        assert!(retry.warnings.iter().any(|w| w == CHANGED));
        assert_eq!(
            fs::read_to_string(replaced.join("system.txt")).unwrap(),
            "replacement"
        );
        assert_eq!(
            fs::read_to_string(linked.join("system.txt"))
                .unwrap()
                .trim(),
            "Private text"
        );
        assert!(external.exists());
        assert!(extra.join("other.txt").exists());
        assert!(moved.join("system.wav").exists());
    }

    #[test]
    fn failed_owner_registration_never_writes_content() {
        let fx = Fixture::new();
        assert!(Directory::create(&fx.base(), Some((fx.reopen(), "stale".into()))).is_err());
        assert_eq!(fs::read_dir(fx.base()).unwrap().count(), 0);
        let dir = Directory::create(&fx.base(), Some((fx.reopen(), fx.meeting.clone()))).unwrap();
        fx.db.delete_meeting(&fx.meeting).unwrap();
        assert!(TrackArchive::open(&dir, Source::System, 8000, 1, true, true).is_err());
        assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 0);
        drop(dir);
        assert_eq!(cleanup_at(&fx.db, &fx.base()).pending, 0);
    }
}
