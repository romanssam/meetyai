use meetyai::knowledge::{
    EntryKind, KnowledgeBase, MeetingEntry, ProjectContext, Search, SourceFragment, SourceImport,
    WorkStep,
};
use tempfile::tempdir;

#[test]
fn upgrades_each_legacy_version_once_without_losing_stored_messages_or_notes() {
    let dir = tempdir().unwrap();
    for version in 0..=5 {
        let path = dir.path().join(format!("v{version}.sqlite"));
        let legacy = rusqlite::Connection::open(&path).unwrap();
        if version > 0 {
            legacy
                .execute_batch(include_str!("../src/knowledge/schema.sql"))
                .unwrap();
            legacy.execute_batch("PRAGMA user_version=1;
                INSERT INTO meetings(workspace,key,name,goal) VALUES ('work','old','Чат','');
                INSERT INTO fragments(meeting_id,kind,key,quote) VALUES (1,'note','n','Старая заметка')").unwrap();
        }
        if version >= 2 {
            legacy
                .execute_batch(include_str!("../src/knowledge/chat.sql"))
                .unwrap();
            legacy.execute_batch("INSERT INTO chat_messages(meeting_id,role,body,status) VALUES
                (1,'user','Что решили?','completed'),(1,'assistant','Текст [1]','completed');
                INSERT INTO chat_evidence(assistant_id,fragment_id,anchor_quote,kind,title,quote,cited)
                VALUES(2,1,'Старая заметка','note','Заметка','Старая заметка',1);
                INSERT INTO chat_dependencies VALUES(2,1)").unwrap();
        }
        if version >= 3 {
            legacy
                .execute_batch(include_str!("../src/knowledge/chat_access.sql"))
                .unwrap();
        }
        if version >= 4 {
            legacy
                .execute_batch(include_str!("../src/knowledge/linked.sql"))
                .unwrap();
            legacy
                .execute_batch(include_str!("../src/knowledge/work.sql"))
                .unwrap();
            legacy
                .execute_batch(include_str!("../src/knowledge/recordings.sql"))
                .unwrap();
        }
        if version >= 5 {
            legacy
                .execute_batch(include_str!("../src/knowledge/settings.sql"))
                .unwrap();
        }
        drop(legacy);
        for _ in 0..2 {
            let db = KnowledgeBase::open(&path, "work").unwrap();
            if version > 0 {
                assert_eq!(
                    db.open_meeting("old").unwrap().entries[0].quote,
                    "Старая заметка"
                );
            }
            if version >= 2 {
                assert_eq!(db.messages("old").unwrap()[1].text, "Текст [1]");
                assert_eq!(db.open_evidence("old", 1).unwrap().quote, "Старая заметка");
            }
            let raw = rusqlite::Connection::open(&path).unwrap();
            assert_eq!(
                raw.query_one("PRAGMA user_version", [], |row| row.get::<_, i32>(0))
                    .unwrap(),
                6
            );
        }
    }
}

fn doc(key: &str) -> SourceImport {
    SourceImport {
        key: key.into(),
        revision: 1,
        recorded_at: "2026-12-12".into(),
        related: vec![],
        fragments: vec![SourceFragment {
            key: "overview".into(),
            text: "Разрешённые действия возвращает API".into(),
            link: Some("https://example.test/actions".into()),
            time_ms: None,
        }],
    }
}

#[test]
fn citations_never_store_or_reveal_credentials_in_source_links() {
    let dir = tempdir().unwrap();
    let mut db = KnowledgeBase::open(dir.path().join("links.sqlite"), "test").unwrap();
    let mut source = doc("tasks");
    source.fragments[0].link = Some("https://example.test/docs/task-42?tab=docs#part".into());
    db.seed_context("demo", "Demo", &[source]).unwrap();
    for url in [
        "https://example.test/?token=qa-value",
        "https://example.test/?%61pi_key=qa-value",
        "https://example.test/#access_token=qa-value",
        "https://example.test/?data=Bearer%20qa-value",
        "https://example.test/#query=cookie%3A%20qa-value",
        "https://example.test/archive/ghp_qa-value",
        "https://example.test/docs;token=qa-value",
        "https://example.test/docs%3Btoken%3Dqa-value",
        "https://user:qa-value@example.test/",
    ] {
        let dir = tempdir().unwrap();
        let path = dir.path().join("qa.sqlite");
        let mut db = KnowledgeBase::open(&path, "test").unwrap();
        let mut source = doc("spec");
        source.fragments[0].link = Some(url.into());
        assert!(db.seed_context("demo", "Demo", &[source]).is_err());
        db.seed_context("demo", "Demo", &[doc("spec")]).unwrap();
        let raw = rusqlite::Connection::open(&path).unwrap();
        raw.execute(
            "UPDATE fragments SET link=?1 WHERE source_id IS NOT NULL",
            [url],
        )
        .unwrap();
        let key = db.create_meeting("Test", Some("demo")).unwrap();
        let turn = db
            .begin_question(&key, "API", None, None, None, false)
            .unwrap();
        let hit = db.search(&key, Search::Exact("spec")).unwrap().remove(0);
        let id = db.record_evidence(&key, turn, &hit).unwrap();
        db.cite(&key, turn, &[(1, id)]).unwrap();
        assert!(
            raw.query_one("SELECT link FROM chat_evidence WHERE id=?1", [id], |row| {
                row.get::<_, Option<String>>(0)
            })
            .unwrap()
            .is_none()
        );
        raw.execute("UPDATE chat_evidence SET link=?1 WHERE id=?2", (url, id))
            .unwrap();
        assert!(db.open_evidence(&key, id).unwrap().link.is_none());
    }
}

#[test]
fn membership_direct_link_and_collapse_survive_restarts_and_respect_workspace() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("groups.sqlite");
    let mut db = KnowledgeBase::open(&path, "main").unwrap();
    let mut other = KnowledgeBase::open(&path, "other").unwrap();
    let foreign = other.create_meeting("Чат", None).unwrap();
    let foreign_group = other.create_group("Группа").unwrap();
    let group = db.create_group("Группа").unwrap();
    assert!(db.create_group("  ").is_err());
    let a = db.create_meeting("Чат", None).unwrap();
    let b = db
        .create_meeting_with("Чат", None, Some(&group), Some(&a))
        .unwrap();
    assert!(
        db.create_meeting_with("В", None, Some(&group), Some(&foreign))
            .is_err()
    );
    assert!(
        db.create_meeting_with("В", None, Some(&foreign_group), Some(&a))
            .is_err()
    );
    assert!(db.move_meeting(&b, Some(&foreign_group)).is_err());
    assert!(other.delete_group(&group).is_err());
    db.move_meeting(&a, Some(&group)).unwrap();
    db.rename_group(&group, "Обновлено").unwrap();
    db.set_group_collapsed(&group, true).unwrap();
    drop(db);
    let db = KnowledgeBase::open(&path, "main").unwrap();
    let groups = db.list_groups().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].name, "Обновлено");
    assert!(groups[0].collapsed);
    let meetings = db.list_meetings().unwrap();
    assert_eq!(meetings.len(), 2);
    assert!(
        meetings
            .iter()
            .all(|m| m.group_key.as_ref() == Some(&group))
    );
    assert_eq!(meetings[0].linked_key.as_ref(), Some(&a));
    assert!(meetings[1].linked_key.is_none());
    let next = db.create_group("Другая").unwrap();
    db.move_meeting(&b, Some(&next)).unwrap();
    db.move_meeting(&a, None).unwrap();
    db.delete_group(&next).unwrap();
    let card = db.open_meeting(&b).unwrap();
    assert_eq!(card.linked_key, Some(a));
    assert!(card.group_key.is_none());
    db.unlink_meeting(&b).unwrap();
    assert!(db.open_meeting(&b).unwrap().linked_key.is_none());
}

#[test]
fn migrates_v1_and_recovers_clip_and_partial_response_across_restarts() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("v1.sqlite");
    let legacy = rusqlite::Connection::open(&path).unwrap();
    legacy
        .execute_batch(include_str!("../src/knowledge/schema.sql"))
        .unwrap();
    legacy.execute_batch("PRAGMA user_version=1;
        INSERT INTO meetings (workspace,key,context_key,name,goal) VALUES('work','old','demo','Демо','Цель')").unwrap();
    drop(legacy);
    let db = KnowledgeBase::open(&path, "work").unwrap();
    assert_eq!(
        db.list_meetings().unwrap()[0].context_name.as_deref(),
        Some("Демо")
    );
    let a = db
        .begin_speech_turn("old", "Вопрос из речи", 1000, 2000, "system")
        .unwrap();
    db.append_delta("old", a, "Часть").unwrap();
    assert!(db.begin_turn("old", "Позже", None).is_err());
    drop(db);
    let db = KnowledgeBase::open(&path, "work").unwrap();
    db.recover_interrupted().unwrap();
    let m = db.messages("old").unwrap();
    assert_eq!(
        (
            m[0].speech_time_ms,
            m[0].speech_end_ms,
            m[0].speech_source.as_deref()
        ),
        (Some(1000), Some(2000), Some("system"))
    );
    assert_eq!(
        (m[1].status.as_str(), m[1].text.as_str()),
        ("interrupted", "Часть")
    );
    assert!(db.append_delta("old", a, "Поздний текст").is_err());
    assert_eq!(db.retry_turn("old", a).unwrap(), a);
    assert_eq!(db.prompt_history("old", a).unwrap().len(), 1);
    db.append_delta("old", a, "Ответ").unwrap();
    db.finish_turn("old", a, "completed", None).unwrap();
    assert_eq!(db.messages("old").unwrap().len(), 2);
    assert!(db.retry_turn("old", a).is_err());
}

#[test]
fn opening_citations_and_replaying_derived_history_use_current_access() {
    let dir = tempdir().unwrap();
    let mut db = KnowledgeBase::open(dir.path().join("chat.sqlite"), "work").unwrap();
    db.seed_context("redesign", "Редизайн", &[doc("api"), doc("unquoted")])
        .unwrap();
    let a = db.create_meeting("А", Some("redesign")).unwrap();
    let b = db.create_meeting("Б", Some("redesign")).unwrap();
    let turn = db.begin_turn(&a, "Что делает API?", None).unwrap();
    db.prompt_history(&a, turn).unwrap();
    let hit = db.search_ranked(&a, "api", 1).unwrap().remove(0);
    let cited = db.record_evidence(&a, turn, &hit).unwrap();
    let side = db.search_ranked(&a, "unquoted", 1).unwrap().remove(0);
    db.record_evidence(&a, turn, &side).unwrap();
    db.cite(&a, turn, &[(2, cited)]).unwrap();
    db.append_delta(&a, turn, &hit.quote).unwrap();
    db.finish_turn(&a, turn, "completed", None).unwrap();
    assert_eq!(db.open_evidence(&a, cited).unwrap().quote, hit.quote);
    assert_eq!(db.messages(&a).unwrap()[1].evidence[0].number, 2);
    assert!(db.open_evidence(&b, cited).is_err());
    let follow = db
        .begin_turn(&a, &format!("Объясни цитату «{}»", hit.quote), None)
        .unwrap();
    assert_eq!(db.prompt_history(&a, follow).unwrap().len(), 3);
    db.append_delta(&a, follow, "Пересказ цитаты").unwrap();
    db.finish_turn(&a, follow, "completed", None).unwrap();
    db.set_access("unquoted", false).unwrap();
    let saved = db.messages(&a).unwrap();
    assert!(
        saved[1..]
            .iter()
            .all(|m| m.status == "restricted" && m.text.is_empty() && m.evidence.is_empty())
    );
    db.set_access("api", false).unwrap();
    assert!(db.open_evidence(&a, cited).is_err());
    let next = db.begin_turn(&a, "Новый вопрос", None).unwrap();
    let history = db.prompt_history(&a, next).unwrap();
    assert_eq!(
        history.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
        vec!["Что делает API?", "Новый вопрос"]
    );
    assert!(db.messages(&b).unwrap().is_empty());
}

#[test]
fn remote_observation_is_bound_to_the_permitted_handbook_and_not_replayed() {
    let dir = tempdir().unwrap();
    let mut db = KnowledgeBase::open(dir.path().join("chat.sqlite"), "work").unwrap();
    db.seed_context("redesign", "Редизайн", &[doc("handbook/project")])
        .unwrap();
    let a = db.create_meeting("А", Some("redesign")).unwrap();
    let turn = db.begin_turn(&a, "Какая ревизия?", None).unwrap();
    let anchor = db
        .search_ranked(&a, "handbook/project", 1)
        .unwrap()
        .remove(0);
    let id = db
        .record_handbook(&a, turn, &anchor, "Project Handbook", "Ревизия 8", None)
        .unwrap();
    db.cite(&a, turn, &[(1, id)]).unwrap();
    db.append_delta(&a, turn, "Опубликована ревизия 8").unwrap();
    db.finish_turn(&a, turn, "completed", None).unwrap();
    let next = db
        .begin_turn(&a, "Что известно о действиях?", None)
        .unwrap();
    assert_eq!(db.prompt_history(&a, next).unwrap().len(), 2);
    assert_eq!(db.open_evidence(&a, id).unwrap().kind, "mcp");
    db.delete_source("handbook/project").unwrap();
    assert!(db.open_evidence(&a, id).is_err());
    assert_eq!(db.messages(&a).unwrap()[2].status, "restricted");
}

#[test]
fn pasted_source_in_first_question_is_hidden_after_revocation() {
    let dir = tempdir().unwrap();
    let mut db = KnowledgeBase::open(dir.path().join("chat.sqlite"), "work").unwrap();
    db.seed_context("redesign", "Редизайн", &[doc("api")])
        .unwrap();
    let key = db.create_meeting("Разбор", Some("redesign")).unwrap();
    let turn = db
        .begin_turn(
            &key,
            "Поясни слова «разрешённые действия возвращает API»",
            None,
        )
        .unwrap();
    let hit = db.search_ranked(&key, "api", 1).unwrap().remove(0);
    db.record_evidence(&key, turn, &hit).unwrap();
    db.finish_turn(&key, turn, "completed", None).unwrap();
    db.set_access("api", false).unwrap();
    let next = db.begin_turn(&key, "Продолжим?", None).unwrap();
    let history = db.prompt_history(&key, next).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].text, "Продолжим?");
}

const DECISION: &str = "В пятницу проверим кнопки редактирования";
const PAST: &str = "О чём мы договорились в прошлый раз?";
const INDEPENDENT: &str = "Где хранится часовой пояс?";

fn note(key: &str, text: &str) -> MeetingEntry {
    MeetingEntry {
        kind: EntryKind::Note,
        key: key.into(),
        text: text.into(),
        anchor_source: None,
        time_ms: None,
    }
}

fn linked(path: &std::path::Path) -> (KnowledgeBase, String, String) {
    let mut db = KnowledgeBase::open(path, "work").unwrap();
    let mut shared = doc("api");
    shared.fragments[0].text = "В прошлый раз мы договорились обсудить API".into();
    db.seed_context("redesign", "Редизайн", &[shared, doc("side")])
        .unwrap();
    let group = db.create_group("Общие чаты").unwrap();
    let a = db
        .create_meeting_with("А", Some("redesign"), Some(&group), None)
        .unwrap();
    let b = db
        .create_meeting_with("Б", Some("redesign"), Some(&group), Some(&a))
        .unwrap();
    let mut anchored = note("decision", DECISION);
    anchored.anchor_source = Some("api".into());
    db.save_meeting(&a, &[anchored], &[]).unwrap();
    (db, a, b)
}

fn referenced(db: &KnowledgeBase, b: &str) -> (i64, i64) {
    let turn = db.begin_question(b, PAST, None, None, None, false).unwrap();
    let hit = db.search_for_turn(b, turn, PAST, 1).unwrap().remove(0);
    assert_eq!(hit.quote, DECISION);
    let evidence = db.record_evidence(b, turn, &hit).unwrap();
    db.cite(b, turn, &[(1, evidence)]).unwrap();
    db.append_delta(b, turn, "До выходных займёмся интерфейсом [1]")
        .unwrap();
    db.finish_turn(b, turn, "completed", None).unwrap();
    (turn, evidence)
}

#[test]
fn past_search_reserves_direct_notes_and_messages_despite_other_matches() {
    let dir = tempdir().unwrap();
    let (mut db, a, b) = linked(&dir.path().join("past.sqlite"));
    let group = db.list_groups().unwrap().remove(0).key;
    let c = db
        .create_meeting_with("А", Some("redesign"), Some(&group), None)
        .unwrap();
    let g = db.create_meeting_with("Г", None, None, Some(&b)).unwrap();
    let original = db
        .begin_speech_turn(&a, DECISION, 100, 500, "system")
        .unwrap();
    db.finish_turn(&a, original, "interrupted", None).unwrap();
    db.save_meeting(
        &b,
        &[note("distraction", "В прошлый раз мы договорились иначе")],
        &[],
    )
    .unwrap();
    let turn = db
        .begin_question(&b, PAST, None, None, None, false)
        .unwrap();
    let hits = db.search_for_turn(&b, turn, PAST, 3).unwrap();
    assert_eq!(hits.len(), 2);
    assert!(
        hits.iter()
            .all(|h| h.meeting_key.as_ref() == Some(&a) && h.quote == DECISION)
    );
    let speech = hits.iter().find(|h| h.kind == "message").unwrap();
    let entry = hits.iter().find(|h| h.kind == "note").unwrap();
    assert_eq!(speech.time_ms, Some(100));
    assert!(db.by_id(&b, entry.id).unwrap().is_none());
    assert!(db.search(&b, Search::Text("пятницу")).unwrap().is_empty());
    assert_eq!(db.open_meeting(&b).unwrap().entries.len(), 1);
    assert!(
        db.record_excerpt(&b, turn, speech, "Подменённая реплика")
            .is_err()
    );
    let link = db.record_excerpt(&b, turn, speech, "В пятницу").unwrap();
    let source = db.record_evidence(&b, turn, entry).unwrap();
    let mut step = WorkStep::search(3, 3);
    step.evidence_ids.push(source);
    db.write_step(&b, turn, &mut step).unwrap();
    db.cite(&b, turn, &[(1, link)]).unwrap();
    db.append_delta(&b, turn, "Отложили до пятницы [1]")
        .unwrap();
    db.finish_turn(&b, turn, "completed", None).unwrap();
    let opened = db.open_evidence(&b, link).unwrap();
    assert_eq!(opened.fragment_id, original - 1);
    assert_eq!(opened.quote, "В пятницу");
    assert_eq!(opened.meeting_name.as_deref(), Some("А"));
    assert_eq!(db.open_evidence(&b, source).unwrap().fragment_id, entry.id);
    for key in [&a, &c, &g] {
        let next = db.begin_turn(key, PAST, None).unwrap();
        let results = db.search_for_turn(key, next, PAST, 4).unwrap();
        assert!(results.iter().all(|h| !h.quote.contains("пятниц")));
        assert!(db.open_evidence(key, link).is_err());
        assert!(db.record_evidence(key, next, speech).is_err());
        assert!(db.check_turn(key, turn).is_err());
    }
    let auto = db.create_meeting("Авто", None).unwrap();
    let next = db.begin_turn(&auto, "пятницу", None).unwrap();
    assert!(
        db.search_for_turn(&auto, next, "пятницу", 3)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn linked_read_checks_both_contexts_source_version_and_all_answer_dependencies() {
    let dir = tempdir().unwrap();
    let (mut db, a, b) = linked(&dir.path().join("permissions.sqlite"));
    db.save_context(
        "empty",
        &ProjectContext {
            name: "Другой".into(),
            text: String::new(),
            goal: String::new(),
            sources: vec![],
        },
    )
    .unwrap();
    let foreign = db
        .create_meeting_with("Другой", Some("empty"), None, Some(&a))
        .unwrap();
    let hidden = db.begin_turn(&foreign, PAST, None).unwrap();
    assert!(
        db.search_for_turn(&foreign, hidden, PAST, 4)
            .unwrap()
            .is_empty()
    );
    let turn = db.begin_turn(&b, PAST, None).unwrap();
    let hit = db.search_for_turn(&b, turn, PAST, 1).unwrap().remove(0);
    assert!(db.record_evidence(&foreign, hidden, &hit).is_err());
    let cited = db.record_evidence(&b, turn, &hit).unwrap();
    db.cite(&b, turn, &[(1, cited)]).unwrap();
    let unquoted = db.search_ranked(&b, "side", 1).unwrap().remove(0);
    db.record_evidence(&b, turn, &unquoted).unwrap();
    db.set_access("side", false).unwrap();
    assert!(db.open_evidence(&b, cited).is_err());
    assert!(db.check_turn(&b, turn).is_err());
    assert!(db.current_question(&b, turn).is_err());
    assert!(db.prompt_history(&b, turn).is_err());
    assert!(db.append_delta(&b, turn, "Поздний текст").is_err());
    assert!(db.finish_turn(&b, turn, "completed", None).is_err());
    assert!(db.retry_turn(&b, turn).is_err());
    db.set_access("side", true).unwrap();
    db.retry_turn(&b, turn).unwrap();
    let mut revised = note("decision", "Проверка отменена");
    revised.anchor_source = Some("api".into());
    db.save_meeting(&a, &[revised], &[]).unwrap();
    let mut restored = note("decision", DECISION);
    restored.anchor_source = Some("api".into());
    db.save_meeting(&a, &[restored], &[]).unwrap();
    assert!(db.record_evidence(&b, turn, &hit).is_err());
    let fresh = db.search_for_turn(&b, turn, PAST, 1).unwrap().remove(0);
    db.record_evidence(&b, turn, &fresh).unwrap();
    let mut next = doc("api");
    next.revision = 2;
    db.import(&next).unwrap();
    assert!(db.check_turn(&b, turn).is_err());
}

#[test]
fn revocation_unlink_and_deletion_close_transfers_and_keep_independent_content() {
    for action in [
        "revoke",
        "unlink",
        "delete",
        "unlink_delete",
        "revoke_delete",
    ] {
        let dir = tempdir().unwrap();
        let path = dir.path().join("transfer.sqlite");
        let (mut db, a, b) = linked(&path);
        let g = db.create_meeting_with("Г", None, None, Some(&b)).unwrap();
        let (answer, origin) = referenced(&db, &b);
        assert_eq!(
            db.check_paste(Some(&b), DECISION).unwrap(),
            Some((origin, "А".into()))
        );
        assert!(db.validate_shared(&[DECISION], None, false).is_err());
        assert!(
            db.validate_shared(&["Другие слова"], Some(origin), true)
                .is_err()
        );
        db.validate_shared(&[DECISION], None, true).unwrap();
        let private = note("local", "Собственный материал");
        let mut copied = note("linked", "Производный пересказ о сроках");
        copied.kind = EntryKind::Text;
        db.save_entry(&b, &private, None, false).unwrap();
        assert!(db.save_entry(&b, &private, Some(origin), false).is_err());
        db.save_entry(&b, &copied, Some(origin), false).unwrap();
        assert!(db.save_entry(&b, &copied, None, true).is_err());
        assert!(db.save_entry(&g, &copied, Some(origin), false).is_err());
        copied.text = "Обновлённый пересказ о сроках".into();
        db.save_entry(&b, &copied, Some(origin), false).unwrap();
        let linked = db.search(&b, Search::Text("пересказ")).unwrap().remove(0);
        assert_eq!(linked.origin, Some(origin));
        let next = db.begin_turn(&g, "пересказ", None).unwrap();
        assert!(
            db.search_for_turn(&g, next, "пересказ", 3)
                .unwrap()
                .is_empty()
        );
        assert!(db.record_evidence(&g, next, &linked).is_err());
        assert!(
            db.begin_question(&b, "Чужая ссылка", Some(9999), None, None, false)
                .is_err()
        );
        let follow = db
            .begin_question(&b, INDEPENDENT, Some(answer), None, None, false)
            .unwrap();
        assert!(
            db.prompt_history(&b, follow)
                .unwrap()
                .iter()
                .any(|m| m.id == answer)
        );
        db.append_delta(&b, follow, "Зависимый пересказ").unwrap();
        let mut step = WorkStep::event("Результат обработки");
        db.write_step(&b, follow, &mut step).unwrap();
        db.record_trace(&b, follow, "thread", "turn", None).unwrap();
        db.finish_turn(&b, follow, "completed", None).unwrap();
        let cited = db
            .begin_question(&b, "Свой ввод", None, Some(origin), Some(DECISION), false)
            .unwrap();
        assert!(db.current_question(&b, cited).unwrap().contains(DECISION));
        db.append_delta(&b, cited, "Ответ с цитатой").unwrap();
        db.finish_turn(&b, cited, "completed", None).unwrap();
        let own = db
            .begin_question(&b, INDEPENDENT, None, None, None, false)
            .unwrap();
        assert!(
            db.search_for_turn(&b, own, "пятницу", 3)
                .unwrap()
                .is_empty()
        );
        let history = db.prompt_history(&b, own).unwrap();
        assert!(
            !history
                .iter()
                .any(|m| m.text.contains("пятницу") || m.id == answer)
        );
        db.append_delta(&b, own, "Свой ответ").unwrap();
        db.finish_turn(&b, own, "completed", None).unwrap();
        if action.starts_with("revoke") {
            db.set_access("api", false).unwrap();
        }
        if action.starts_with("unlink") {
            db.unlink_meeting(&b).unwrap();
        }
        if action.ends_with("delete") {
            db.delete_meeting(&a).unwrap();
        }
        drop(db);
        let mut db = KnowledgeBase::open(&path, "work").unwrap();
        assert!(db.open_evidence(&b, origin).is_err(), "{action}");
        assert!(db.by_id(&b, linked.id).unwrap().is_none());
        assert!(db.search(&b, Search::Exact("linked")).unwrap().is_empty());
        assert!(db.search(&b, Search::Text("пересказ")).unwrap().is_empty());
        assert!(db.save_entry(&b, &copied, Some(origin), false).is_err());
        assert_eq!(db.open_meeting(&b).unwrap().entries.len(), 1);
        let messages = db.messages(&b).unwrap();
        assert!(
            messages
                .iter()
                .any(|m| m.id == own && m.text == "Свой ответ")
        );
        assert!(
            messages
                .iter()
                .any(|m| m.id == cited - 1 && m.text == "Свой ввод" && m.excerpt.is_none())
        );
        assert!(
            messages
                .iter()
                .any(|m| m.id == follow - 1 && m.status == "restricted" && m.text.is_empty())
        );
        assert!(
            messages
                .iter()
                .filter(|m| [answer, follow, cited].contains(&m.id))
                .all(|m| m.status == "restricted" && m.steps.is_empty())
        );
        let next = db
            .begin_question(&b, "Следующий вопрос", None, None, None, false)
            .unwrap();
        let data = serde_json::to_string(&db.prompt_history(&b, next).unwrap()).unwrap();
        for marker in ["пересказ", "выходных", "пятницу", "обработки"]
        {
            assert!(!data.contains(marker), "{action} leaked {marker}");
        }
        if action.ends_with("delete") {
            let raw = rusqlite::Connection::open(&path).unwrap();
            assert_eq!(
                raw.query_one(
                    "SELECT body FROM chat_messages WHERE id=?1",
                    [follow - 1],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
                INDEPENDENT
            );
            for query in [
                "SELECT count(*) FROM chat_evidence",
                "SELECT count(*) FROM codex_traces",
                "SELECT count(*) FROM chat_steps",
                "SELECT count(*) FROM chat_dependencies",
                "SELECT count(*) FROM fragments WHERE origin IS NOT NULL",
                "SELECT count(*) FROM chat_messages WHERE excerpt IS NOT NULL",
                "SELECT count(*) FROM fragment_fts WHERE fragment_fts MATCH 'пересказ OR пятницу'",
                "SELECT count(*) FROM message_fts WHERE message_fts MATCH 'зависимый OR выходных'",
            ] {
                assert_eq!(
                    raw.query_one(query, [], |row| row.get::<_, i64>(0))
                        .unwrap(),
                    0,
                    "{query}"
                );
            }
            assert_eq!(db.messages(&g).unwrap()[0].text, "пересказ");
        }
    }
}

#[test]
fn pasted_independent_text_and_speech_do_not_inherit_a_by_coincidence() {
    let dir = tempdir().unwrap();
    let (mut db, a, b) = linked(&dir.path().join("coincidence.sqlite"));
    let (answer, origin) = referenced(&db, &b);
    let same = note("also", DECISION);
    assert!(db.save_entry(&b, &same, None, false).is_err());
    assert!(
        db.begin_question(&b, DECISION, None, None, None, false)
            .is_err()
    );
    db.save_entry(&b, &same, None, true).unwrap();
    let question = db
        .begin_question(&b, DECISION, None, None, None, true)
        .unwrap();
    db.finish_turn(&b, question, "completed", None).unwrap();
    let clip = db
        .begin_speech_turn(&b, DECISION, 10, 90, "system")
        .unwrap();
    db.finish_turn(&b, clip, "completed", None).unwrap();
    let dependent = db.messages(&b).unwrap()[1].origin.unwrap();
    assert_eq!(dependent, -answer);
    db.save_entry(
        &b,
        &note("dependent", "Подтверждённая вставка"),
        Some(dependent),
        false,
    )
    .unwrap();
    assert!(
        db.save_entry(&a, &note("bad", "Пересказ"), Some(origin), false)
            .is_err()
    );
    db.delete_meeting(&a).unwrap();
    let card = db.open_meeting(&b).unwrap();
    assert_eq!(card.entries.len(), 1);
    assert_eq!(card.entries[0].quote, DECISION);
    assert_eq!(
        db.messages(&b)
            .unwrap()
            .iter()
            .filter(|m| m.text == DECISION)
            .count(),
        2
    );
}

#[test]
fn retry_forgets_old_steps_and_rejects_an_interrupted_answer_after_unlink() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("retry.sqlite");
    let (db, _, b) = linked(&path);
    let turn = db
        .begin_question(&b, PAST, None, None, None, false)
        .unwrap();
    let hit = db.search_for_turn(&b, turn, PAST, 1).unwrap().remove(0);
    let old = db.record_evidence(&b, turn, &hit).unwrap();
    let mut step = WorkStep::search(2, 1);
    step.evidence_ids.push(old);
    db.write_step(&b, turn, &mut step).unwrap();
    db.append_delta(&b, turn, "Первая попытка").unwrap();
    db.finish_turn(&b, turn, "interrupted", None).unwrap();
    assert_eq!(db.open_evidence(&b, old).unwrap().quote, DECISION);
    db.retry_turn(&b, turn).unwrap();
    assert!(db.open_evidence(&b, old).is_err());
    let messages = db.messages(&b).unwrap();
    assert!(messages[1].steps.is_empty() && messages[1].text.is_empty());
    assert!(db.write_step(&b, turn, &mut step).is_err());
    let retry = db.record_evidence(&b, turn, &hit).unwrap();
    assert_ne!(retry, old);
    db.cite(&b, turn, &[(1, retry)]).unwrap();
    db.append_delta(&b, turn, "Вторая попытка").unwrap();
    db.finish_turn(&b, turn, "interrupted", None).unwrap();
    db.unlink_meeting(&b).unwrap();
    drop(db);
    let db = KnowledgeBase::open(&path, "work").unwrap();
    assert!(db.retry_turn(&b, turn).is_err());
    assert!(db.open_evidence(&b, retry).is_err());
    assert!(db.messages(&b).unwrap()[1].text.is_empty());
}

#[test]
fn unquoted_context_and_followups_cannot_be_found_through_a_chain() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("chain.sqlite");
    let (mut db, a, b) = linked(&path);
    let g = db.create_meeting_with("Г", None, None, Some(&b)).unwrap();
    let first = db
        .begin_question(&b, PAST, None, None, None, false)
        .unwrap();
    let hit = db.search_for_turn(&b, first, PAST, 1).unwrap().remove(0);
    db.record_evidence(&b, first, &hit).unwrap();
    db.append_delta(&b, first, "Ограниченный пересказ").unwrap();
    db.finish_turn(&b, first, "completed", None).unwrap();
    let follow = db
        .begin_question(
            &b,
            "Значит, скоро проверяем интерфейс?",
            Some(first),
            None,
            None,
            false,
        )
        .unwrap();
    db.prompt_history(&b, follow).unwrap();
    db.append_delta(&b, follow, "Вторичный вывод").unwrap();
    db.finish_turn(&b, follow, "completed", None).unwrap();
    let own = db
        .begin_question(&b, "Независимый вопрос", None, None, None, false)
        .unwrap();
    db.append_delta(&b, own, "Собственное решение").unwrap();
    db.finish_turn(&b, own, "completed", None).unwrap();
    let next = db.begin_turn(&g, "Какие решения?", None).unwrap();
    let results = db
        .search_for_turn(
            &g,
            next,
            "пятницу пересказ интерфейс Вторичный Собственное",
            10,
        )
        .unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].quote, "Собственное решение");
    let source = db.record_evidence(&g, next, &results[0]).unwrap();
    db.cite(&g, next, &[(1, source)]).unwrap();
    db.delete_meeting(&a).unwrap();
    assert!(db.open_evidence(&g, source).is_ok());
    db.delete_meeting(&b).unwrap();
    assert!(db.append_delta(&g, next, "Запоздалое событие").is_err());
    assert!(db.open_evidence(&g, source).is_err());
    assert!(db.retry_turn(&g, next).is_err());
    assert!(db.messages(&b).is_err());
    assert!(
        db.save_meeting(&b, &[note("late", "Позднее изменение")], &[])
            .is_err()
    );
}

#[test]
fn explicit_independence_survives_handbook_deletion_but_a_followup_does_not() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("handbook.sqlite");
    let mut db = KnowledgeBase::open(&path, "work").unwrap();
    db.seed_context("redesign", "Редизайн", &[doc("handbook/project")])
        .unwrap();
    let key = db.create_meeting("Справочник", Some("redesign")).unwrap();
    let first = db
        .begin_question(&key, "Какая ревизия?", None, None, None, false)
        .unwrap();
    let anchor = db
        .search_ranked(&key, "handbook/project", 1)
        .unwrap()
        .remove(0);
    db.record_handbook(&key, first, &anchor, "MCP", "Ревизия 12", None)
        .unwrap();
    db.append_delta(&key, first, "Ревизия 12").unwrap();
    db.finish_turn(&key, first, "completed", None).unwrap();
    let next = db
        .begin_question(&key, "Когда обновлялось?", Some(first), None, None, false)
        .unwrap();
    assert!(
        db.prompt_history(&key, next)
            .unwrap()
            .iter()
            .all(|m| !m.text.contains("12"))
    );
    db.finish_turn(&key, next, "completed", None).unwrap();
    let standalone = db
        .begin_question(&key, "Что известно о действиях?", None, None, None, false)
        .unwrap();
    db.prompt_history(&key, standalone).unwrap();
    db.append_delta(&key, standalone, "Независимый текст")
        .unwrap();
    db.finish_turn(&key, standalone, "completed", None).unwrap();
    db.delete_source("handbook/project").unwrap();
    drop(db);
    let db = KnowledgeBase::open(&path, "work").unwrap();
    let messages = db.messages(&key).unwrap();
    assert!(messages[1..=3].iter().all(|m| m.status == "restricted"));
    assert_eq!(messages[4].text, "Что известно о действиях?");
    assert_eq!(messages[5].text, "Независимый текст");
}

#[test]
fn note_request_prefers_a_match_or_the_latest_note_permitted_for_this_turn() {
    let dir = tempdir().unwrap();
    let (mut db, _, b) = linked(&dir.path().join("notes.sqlite"));
    let (answer, origin) = referenced(&db, &b);
    db.save_meeting(
        &b,
        &[
            note("first", "Янтарный цвет"),
            note("last", "Срок до среды"),
        ],
        &[],
    )
    .unwrap();
    db.save_entry(&b, &note("transfer", "Уточнили сроки"), Some(origin), false)
        .unwrap();
    let continued = db
        .begin_question(&b, "Прочитай заметку", Some(answer), None, None, false)
        .unwrap();
    let linked = db.search_for_turn(&b, continued, "заметку", 1).unwrap();
    assert_eq!(linked[0].origin, Some(origin));
    db.finish_turn(&b, continued, "completed", None).unwrap();
    let own = db
        .begin_question(&b, "Покажи заметку", None, None, None, false)
        .unwrap();
    let latest = db.search_for_turn(&b, own, "заметку", 1).unwrap();
    assert_eq!(latest[0].key, "last");
    let specific = db.search_for_turn(&b, own, "заметка янтарный", 1).unwrap();
    assert_eq!(specific[0].key, "first");
    assert!(db.record_evidence(&b, own, &linked[0]).is_err());
    db.unlink_meeting(&b).unwrap();
    assert_eq!(
        db.search_for_turn(&b, own, "заметку", 1).unwrap()[0].key,
        "last"
    );
}
