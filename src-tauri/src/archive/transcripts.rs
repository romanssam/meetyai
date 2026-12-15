use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::MetadataExt;
use std::path::Path;

use meetyai::knowledge::KnowledgeBase;
use serde::{Deserialize, Serialize};

use super::{base, handles, valid_session};
use crate::settings::digest;

const PAGE_SIZE: u64 = 32 * 1024;
const UNAVAILABLE: &str =
    "Расшифровка недоступна. Проверьте, что запись завершена и файл не изменялся.";
const CHANGED: &str = "Расшифровка изменилась. Откройте её заново.";

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Track {
    System,
    Microphone,
}

impl Track {
    fn filename(self) -> &'static str {
        match self {
            Self::System => "system.txt",
            Self::Microphone => "microphone.txt",
        }
    }
}

#[derive(Serialize)]
pub(crate) struct SavedTrack {
    session: String,
    track: Track,
}

#[derive(Serialize)]
pub(crate) struct Page {
    text: String,
    next: Option<u64>,
    version: String,
}

pub(crate) fn tracks(db: &KnowledgeBase, key: &str) -> Result<Vec<SavedTrack>, String> {
    let mut result = Vec::new();
    for recording in db.meeting_recordings(key, None).map_err(|_| UNAVAILABLE)? {
        if !valid_session(&recording.directory) {
            return Err(UNAVAILABLE.into());
        }
        for track in [Track::System, Track::Microphone] {
            if recording
                .files
                .iter()
                .any(|(name, _)| name == track.filename())
            {
                result.push(SavedTrack {
                    session: recording.directory.clone(),
                    track,
                });
            }
        }
    }
    Ok(result)
}

pub(crate) fn read(
    db: &KnowledgeBase,
    key: &str,
    session: &str,
    track: Track,
    offset: u64,
    version: Option<&str>,
) -> Result<Page, String> {
    read_at(
        &base().map_err(|_| UNAVAILABLE)?,
        db,
        key,
        session,
        track,
        offset,
        version,
    )
}

fn read_at(
    path: &Path,
    db: &KnowledgeBase,
    key: &str,
    session: &str,
    track: Track,
    offset: u64,
    version: Option<&str>,
) -> Result<Page, String> {
    if !valid_session(session) || offset > 9_007_199_254_740_991 {
        return Err(UNAVAILABLE.into());
    }
    let filename = track.filename();
    let owner = || {
        let mut rows = db
            .meeting_recordings(key, Some(session))
            .map_err(|_| UNAVAILABLE)?;
        let recording = rows
            .pop()
            .filter(|r| r.directory == session)
            .ok_or(UNAVAILABLE)?;
        let (_, file_id) = recording
            .files
            .into_iter()
            .find(|(name, _)| name == filename)
            .ok_or(UNAVAILABLE)?;
        Ok::<_, &str>((recording.identity, file_id))
    };
    let ids = owner()?;
    let root = handles::Root::open(path, false).map_err(|_| UNAVAILABLE)?;
    let directory = root
        .directory(session, handles::Operation::Read)
        .map_err(|_| UNAVAILABLE)?;
    let mut file =
        handles::track(&directory, filename, handles::Operation::Read).map_err(|_| UNAVAILABLE)?;
    let check = |file: &File| {
        if handles::identity(&directory).map_err(|_| UNAVAILABLE)? != ids.0
            || handles::identity(file).map_err(|_| UNAVAILABLE)? != ids.1
        {
            return Err(UNAVAILABLE);
        }
        let info = file.metadata().map_err(|_| UNAVAILABLE)?;
        Ok((info.file_size(), info.last_write_time()))
    };
    let (size, modified) = check(&file)?;
    let stamp = digest((key, session, track, &ids, size, modified));
    if offset > size || (offset != 0 || version.is_some()) && version != Some(&stamp) {
        return Err(CHANGED.into());
    }
    let count = PAGE_SIZE.min(size - offset);
    let mut buffer = vec![0; count as usize];
    file.seek(SeekFrom::Start(offset))
        .map_err(|_| UNAVAILABLE)?;
    file.read_exact(&mut buffer).map_err(|_| UNAVAILABLE)?;
    if check(&file)? != (size, modified) || owner()? != ids {
        return Err(CHANGED.into());
    }
    if let Err(error) = str::from_utf8(&buffer) {
        if error.error_len().is_some() || offset + count == size {
            return Err("Не удалось прочитать текст расшифровки в UTF-8.".into());
        }
        buffer.truncate(error.valid_up_to());
    }
    let end = offset + buffer.len() as u64;
    Ok(Page {
        text: String::from_utf8(buffer).map_err(|_| UNAVAILABLE)?,
        next: (end < size).then_some(end),
        version: stamp,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{Directory, TrackArchive};
    use meetyai::device::Source;
    use std::fs;

    struct Fixture {
        root: tempfile::TempDir,
        db: KnowledgeBase,
        key: String,
        session: String,
    }

    impl Fixture {
        fn new(text: &str) -> Self {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("db");
            let mut db = KnowledgeBase::open(&path, "qa").unwrap();
            let key = db.create_meeting("Test", None).unwrap();
            let owner = KnowledgeBase::open(&path, "qa").unwrap();
            let dir = Directory::create(root.path(), Some((owner, key.clone()))).unwrap();
            let mut system =
                TrackArchive::open(&dir, Source::System, 8000, 1, false, true).unwrap();
            system.write_line(text).unwrap();
            system.close().unwrap();
            TrackArchive::open(&dir, Source::Microphone, 8000, 1, true, true)
                .unwrap()
                .close()
                .unwrap();
            let session = dir.path.file_name().unwrap().to_string_lossy().into_owned();
            Self {
                root,
                db,
                key,
                session,
            }
        }

        fn read(&self, offset: u64, version: Option<&str>) -> Result<Page, String> {
            read_at(
                self.root.path(),
                &self.db,
                &self.key,
                &self.session,
                Track::System,
                offset,
                version,
            )
        }
    }

    #[test]
    fn only_registered_text_tracks_are_listed_and_utf8_pages_preserve_text() {
        let text = format!("{}😀Завершили", "x".repeat(PAGE_SIZE as usize - 1));
        let fx = Fixture::new(&text);
        let items = tracks(&fx.db, &fx.key).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].session, fx.session);
        assert!(matches!(items[0].track, Track::System));
        assert!(matches!(items[1].track, Track::Microphone));
        let first = fx.read(0, None).unwrap();
        let offset = first.next.unwrap();
        assert_eq!(offset, PAGE_SIZE - 1);
        assert!(fx.read(offset, None).is_err());
        assert!(fx.read(offset, Some("wrong")).is_err());
        assert!(fx.read(offset + 1, Some(&first.version)).is_err());
        assert!(fx.read(u64::MAX, Some(&first.version)).is_err());
        let last = fx.read(offset, Some(&first.version)).unwrap();
        assert_eq!(first.text + &last.text, text + "\n");
        assert_eq!(last.next, None);
        let empty = read_at(
            fx.root.path(),
            &fx.db,
            &fx.key,
            &fx.session,
            Track::Microphone,
            0,
            None,
        )
        .unwrap();
        assert!(empty.text.is_empty() && empty.next.is_none());
        assert!(serde_json::from_str::<Track>(r#""system.wav""#).is_err());
        let root = handles::Root::open(fx.root.path(), false).unwrap();
        let dir = root
            .directory(&fx.session, handles::Operation::Read)
            .unwrap();
        assert!(handles::track(&dir, "microphone.wav", handles::Operation::Read).is_err());
    }

    #[test]
    fn foreign_and_deleted_meetings_cannot_read_even_with_an_issued_version() {
        let mut fx = Fixture::new(&"я".repeat(PAGE_SIZE as usize));
        let first = fx.read(0, None).unwrap();
        let foreign = KnowledgeBase::open(fx.root.path().join("db"), "foreign").unwrap();
        let other = fx.db.create_meeting("Other", None).unwrap();
        for (db, key, session) in [
            (&foreign, fx.key.as_str(), fx.session.as_str()),
            (&fx.db, other.as_str(), fx.session.as_str()),
            (&fx.db, fx.key.as_str(), "../"),
            (&fx.db, fx.key.as_str(), "capture-100-200"),
        ] {
            assert!(read_at(fx.root.path(), db, key, session, Track::System, 0, None).is_err());
        }
        assert!(tracks(&fx.db, &other).unwrap().is_empty());
        fx.db.delete_meeting(&fx.key).unwrap();
        assert!(fx.read(first.next.unwrap(), Some(&first.version)).is_err());
    }

    #[test]
    fn refuses_active_writer_bad_utf8_and_file_changes_between_pages() {
        let fx = Fixture::new(&"я".repeat(PAGE_SIZE as usize));
        let path = fx.root.path().join(&fx.session).join("system.txt");
        let first = fx.read(0, None).unwrap();
        let writer = fs::OpenOptions::new().append(true).open(&path).unwrap();
        assert!(fx.read(0, None).is_err());
        drop(writer);
        fs::write(&path, "x".repeat(PAGE_SIZE as usize + 1)).unwrap();
        assert!(fx.read(first.next.unwrap(), Some(&first.version)).is_err());
        fs::write(&path, [0xf0, 0x9f]).unwrap();
        assert!(fx.read(0, None).is_err());
        fs::write(&path, [0xff]).unwrap();
        assert!(fx.read(0, None).is_err());
    }

    #[test]
    fn missing_replaced_and_multiply_linked_files_and_replaced_directories_are_not_read() {
        let fx = Fixture::new("Original");
        let path = fx.root.path().join(&fx.session);
        let text = path.join("system.txt");
        let old = fx.root.path().join("old.txt");
        fs::hard_link(&text, &old).unwrap();
        assert!(fx.read(0, None).is_err());
        fs::remove_file(&old).unwrap();
        fs::rename(&text, &old).unwrap();
        assert!(fx.read(0, None).is_err());
        fs::write(&text, "Other").unwrap();
        assert!(fx.read(0, None).is_err());
        fs::rename(&path, fx.root.path().join("previous")).unwrap();
        fs::create_dir(&path).unwrap();
        fs::rename(&old, &text).unwrap();
        assert!(fx.read(0, None).is_err());
    }
}
