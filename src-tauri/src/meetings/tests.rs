use super::*;
use crate::{Active, Sessions, Stop};
use meetyai::knowledge::CalendarInput;
use serde_json::json;

fn plan(db: &KnowledgeBase) -> (String, i64) {
    let input: CalendarInput = serde_json::from_value(json!({
        "name":"План", "groupKey":null, "context":null, "linkedKey":null, "color":"blue",
        "callUrl":"https://meet.example.test/call?token=local-only",
        "preparation":{"goal":"","description":"","agenda":"Сверить сроки",
                       "questions":"","links":["https://docs.example.test/notes"]},
        "confirmedValues":[], "entries":[], "key":null, "expectedRevision":null,
        "requestId":"1f9b3015-19fb-406d-a634-552f49c68b22",
        "slot":{"planStartMs":1735689600000_i64,"planEndMs":1735693200000_i64,
                "startLocal":"2025-01-01T00:00:00+00:00","endLocal":"2025-01-01T01:00:00+00:00",
                "zone":"UTC"}
    }))
    .unwrap();
    let card = db.save_calendar(&input).unwrap().card;
    (card.key, card.timing.revision)
}

fn answering(chat: &Chat, key: &str, linked: Option<&str>) -> Arc<AtomicBool> {
    let cancel = Arc::new(AtomicBool::new(false));
    *chat.active.lock().unwrap() = Some(ActiveTurn {
        meeting: key.to_owned(),
        linked: linked.map(str::to_owned),
        attempt: "test".into(),
        cancel: cancel.clone(),
        revoked: false,
    });
    cancel
}

#[test]
fn planned_meeting_has_no_chat_capture_or_provider_access() {
    let root = tempfile::tempdir().unwrap();
    let db = KnowledgeBase::open(root.path().join("db"), "qa").unwrap();
    let (key, revision) = plan(&db);
    assert!(detail(&db, &key).is_err());
    assert!(db.validate_recording_owner(&key).is_err());
    assert!(archive::transcripts::tracks(&db, &key).is_err());
    assert!(db.validate_preparation(&key).is_err());
    assert!(db.list_meetings().unwrap().is_empty());
    db.activate(&key, revision, "UTC").unwrap();
    db.validate_recording_owner(&key).unwrap();
    let room = serde_json::to_value(detail(&db, &key).unwrap()).unwrap();
    assert_eq!(room["phase"], "active");
    assert_eq!(room["planStartMs"], 1735689600000_i64);
    assert_eq!(room["preparation"]["agenda"], "Сверить сроки");
    assert_eq!(room["messages"], json!([]));
    assert!(room["revision"].as_i64().unwrap() > revision);
}

#[test]
fn obsolete_confirmation_cannot_stop_capture_or_the_answer_of_an_activated_plan() {
    let root = tempfile::tempdir().unwrap();
    let db = KnowledgeBase::open(root.path().join("db"), "qa").unwrap();
    let (key, revision) = plan(&db);
    let item = db.activate(&key, revision, "UTC").unwrap();
    let sessions = Sessions::default();
    let stop = Arc::new(Stop::default());
    stop.completed.set(Ok(())).unwrap();
    sessions.0.lock().unwrap().active = Some(Active {
        attempt: "current".into(),
        meeting_key: Some(key.clone()),
        stop: stop.clone(),
        thread: None,
    });
    let chat = Chat::default();
    let cancel = answering(&chat, &key, None);
    assert!(sessions.require_stopped(&key).is_err());
    sessions.require_stopped("other").unwrap();
    assert!(
        remove_confirmed(
            &db,
            &chat,
            &sessions,
            &key,
            revision,
            Phase::Planned,
            DeleteIntent::Plan
        )
        .is_err()
    );
    assert!(
        remove_confirmed(
            &db,
            &chat,
            &sessions,
            &key,
            item.timing.revision,
            Phase::Active,
            DeleteIntent::Plan
        )
        .is_err()
    );
    assert!(!stop.requested());
    assert!(!cancel.load(Ordering::Acquire));
    assert!(detail(&db, &key).is_ok());
    assert!(sessions.0.lock().unwrap().deleting.is_none());
}

#[test]
fn deletion_revokes_a_dependent_turn_and_excludes_edits_until_it_exits() {
    let root = tempfile::tempdir().unwrap();
    let mut db = KnowledgeBase::open(root.path().join("db"), "qa").unwrap();
    let key = db.create_meeting("A", None).unwrap();
    let linked = db.create_meeting_with("B", None, None, Some(&key)).unwrap();
    let revision = db.open_meeting(&key).unwrap().timing.revision;
    let sessions = Sessions::default();
    let chat = Chat::default();
    let cancel = answering(&chat, &linked, Some(&key));
    assert!(chat.edit(&key).is_err());
    assert!(chat.edit(&linked).is_err());
    assert!(chat.edit("unrelated").is_ok());
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !cancel.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
                std::thread::yield_now();
            }
            let blocked = chat.changing().is_err();
            let active = chat.active.lock().unwrap().take().unwrap();
            chat.finished.notify_all();
            assert!(blocked && active.revoked && active.cancel.load(Ordering::Acquire));
        });
        remove_confirmed(
            &db,
            &chat,
            &sessions,
            &key,
            revision,
            Phase::Chat,
            DeleteIntent::Chat,
        )
        .unwrap();
    });
    assert!(detail(&db, &key).is_err());
    assert!(detail(&db, &linked).unwrap().card.linked_key.is_none());
    assert!(chat.edit(&linked).is_ok());
}

#[test]
fn saved_link_must_match_revision_and_browser_errors_never_disclose_the_url() {
    let root = tempfile::tempdir().unwrap();
    let db = KnowledgeBase::open(root.path().join("db"), "qa").unwrap();
    let (key, revision) = plan(&db);
    let link = db.meeting_link(&key, revision, None).unwrap();
    open_web(&link, |url| {
        assert_eq!(url, "https://meet.example.test/call?token=local-only");
        Ok(())
    })
    .unwrap();
    let error = open_web(&link, |url| Err(std::io::Error::other(url.to_owned()))).unwrap_err();
    assert!(!error.contains("local-only"));
    assert_eq!(
        db.meeting_link(&key, revision, Some(0)).unwrap(),
        "https://docs.example.test/notes"
    );
    assert!(db.meeting_link(&key, revision, Some(1)).is_err());
    assert!(db.meeting_link(&key, revision + 1, None).is_err());
    assert_eq!(
        db.calendar_detail(&key).unwrap().card.timing.phase,
        Phase::Planned
    );
    for link in [
        "file:///C:/local-only",
        "javascript:local-only",
        "https://user:local-only@host",
        "https://@host",
        "https://example.org/\nlocal-only",
        "https:///local-only",
    ] {
        assert!(
            !open_web(link, |_| panic!("unexpected browser launch"))
                .unwrap_err()
                .contains("local-only")
        );
    }
}
