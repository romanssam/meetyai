use meetyai::knowledge::{
    Attempt, EntryKind, KnowledgeBase, MeetingContext, MeetingEntry, ProjectContext, Search,
    SourceFragment, SourceImport, ToolGrant, WorkStep,
};
use serde_json::json;
use tempfile::tempdir;

fn note(key: &str, text: &str) -> MeetingEntry {
    MeetingEntry {
        kind: EntryKind::Note,
        key: key.into(),
        text: text.into(),
        anchor_source: None,
        time_ms: None,
    }
}

fn grant(version: &str) -> ToolGrant {
    ToolGrant {
        server_key: "server/verified-environment".into(),
        version: version.into(),
        tool: "lookup".into(),
    }
}

fn attempt(tool: Option<ToolGrant>) -> Attempt {
    Attempt {
        agent: "test-cli".into(),
        fingerprint: "checked-executable-hash".into(),
        model: None,
        effort: None,
        summary: None,
        manual: tool.is_some(),
        tool,
    }
}

fn begin(db: &KnowledgeBase, key: &str, text: &str) -> i64 {
    db.begin_question(key, text, None, None, None, false)
        .unwrap()
}

fn complete(db: &KnowledgeBase, key: &str, assistant: i64, text: &str) {
    db.append_delta(key, assistant, text).unwrap();
    db.finish_turn(key, assistant, "completed", None).unwrap();
}

#[test]
fn local_context_and_dependent_turns_remain_protected_on_copy() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("protected.sqlite");
    let mut db = KnowledgeBase::open(&path, "work").unwrap();
    let private = "Контекст только для первой встречи";
    let a = db
        .create_meeting_in("А", None, None, MeetingContext::Text(private))
        .unwrap();
    let b = db
        .create_meeting_in("Б", None, None, MeetingContext::Chat(&a))
        .unwrap();
    assert!(
        db.save_entry(&a, &note("copy", private), None, false)
            .is_err()
    );
    let first = begin(&db, &a, "Какая цель?");
    db.context_for_turn(&a, first).unwrap();
    complete(&db, &a, first, "Результат обсуждения указан");
    let question = "Объясни особенности этого решения подробнее";
    let next = db
        .begin_question(&a, question, Some(first), None, None, false)
        .unwrap();
    let partial = "Незаконченный ответ с секретной фразой";
    db.append_delta(&a, next, partial).unwrap();
    db.finish_turn(&a, next, "interrupted", None).unwrap();
    drop(db);
    let db = KnowledgeBase::open(&path, "work").unwrap();
    assert_eq!(db.messages(&a).unwrap().last().unwrap().origin, Some(0));
    for text in [question, private, partial] {
        assert!(db.validate_shared(&[text], None, false).is_err());
        assert_eq!(db.check_paste(Some(&b), text).unwrap().unwrap().0, 0);
    }
    let id = begin(&db, &b, "Что обсуждали в прошлый раз?");
    assert!(
        db.search_for_turn(&b, id, "контекст особенности незаконченный", 4)
            .unwrap()
            .iter()
            .all(|hit| ![private, question, partial].contains(&hit.quote.as_str()))
    );
}

#[test]
fn changed_model_survives_restart_and_blocks_the_original_retry() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("models.sqlite");
    let mut db = KnowledgeBase::open(&path, "work").unwrap();
    let key = db.create_meeting("Встреча", None).unwrap();
    let id = begin(&db, &key, "Вопрос");
    let initial = Attempt {
        agent: "codex".into(),
        model: Some("first".into()),
        effort: Some("low".into()),
        ..attempt(None)
    };
    db.bind_attempt(&key, id, &initial).unwrap();
    assert!(db.change_model(&key, id, "other", "second").is_err());
    db.change_model(&key, id, "first", "second").unwrap();
    db.finish_turn(&key, id, "interrupted", None).unwrap();
    drop(db);
    let db = KnowledgeBase::open(&path, "work").unwrap();
    assert_eq!(
        db.attempt(&key, id).unwrap().unwrap().model.as_deref(),
        Some("second")
    );
    assert!(db.retry_checked(&key, id, &initial).is_err());
}

#[test]
fn yesterday_in_an_independent_meeting_finds_its_own_note() {
    let dir = tempdir().unwrap();
    let mut db = KnowledgeBase::open(dir.path().join("notes.sqlite"), "work").unwrap();
    let key = db.create_meeting("Чат", None).unwrap();
    db.save_entry(
        &key,
        &note("own", "Вчера сверили список задач"),
        None,
        false,
    )
    .unwrap();
    let query = "Что записано во вчерашней заметке?";
    let id = begin(&db, &key, query);
    let found = db.search_for_turn(&key, id, query, 3).unwrap();
    assert!(
        found
            .iter()
            .any(|hit| hit.quote == "Вчера сверили список задач")
    );
}

#[test]
fn todays_agreement_in_a_linked_meeting_uses_its_own_note() {
    let dir = tempdir().unwrap();
    let mut db = KnowledgeBase::open(dir.path().join("today.sqlite"), "work").unwrap();
    let a = db.create_meeting("А", None).unwrap();
    let b = db.create_meeting_with("Б", None, None, Some(&a)).unwrap();
    db.save_entry(
        &a,
        &note("old", "Вчера договорились о встрече"),
        None,
        false,
    )
    .unwrap();
    let today = "Сегодня договорились о поставке";
    db.save_entry(&b, &note("new", today), None, false).unwrap();
    let query = "О чём мы договорились сегодня?";
    let turn = begin(&db, &b, query);
    let hits = db.search_for_turn(&b, turn, query, 1).unwrap();
    assert_eq!(hits[0].quote, today);
    assert_eq!(hits[0].meeting_key.as_ref(), Some(&b));
}

#[test]
fn plain_text_transfer_across_meetings_requires_choice_and_hides_the_source() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("paste.sqlite");
    let mut db = KnowledgeBase::open(&path, "work").unwrap();
    let tool = grant("current");
    let grants = std::slice::from_ref(&tool);
    db.save_settings(0, &json!({}), grants).unwrap();
    db.set_verified_tools(grants).unwrap();
    let a = db.create_meeting("Частное название", None).unwrap();
    let b = db.create_meeting("Моя встреча", None).unwrap();
    let answer = "В пятницу проверим кнопки редактирования";
    let quote = "Подтверждённая версия проекта согласована";
    let first = begin(&db, &a, "Узнай о договорённостях");
    db.bind_attempt(&a, first, &attempt(Some(tool.clone())))
        .unwrap();
    let id = db
        .record_tool_excerpt(&a, first, &tool, "Поиск", quote)
        .unwrap();
    db.cite(&a, first, &[(1, id)]).unwrap();
    complete(&db, &a, first, answer);
    let foreign = Some((0, "другой встречи".to_owned()));
    for pasted in [answer, quote, "Срок? В пятницу проверим кнопки."] {
        assert_eq!(db.check_paste(Some(&b), pasted).unwrap(), foreign);
        assert_eq!(db.check_paste(None, pasted).unwrap(), foreign);
    }
    assert!(
        db.begin_question(&b, answer, None, None, None, false)
            .is_err()
    );
    assert!(
        db.save_entry(&b, &note("paste", answer), None, false)
            .is_err()
    );
    assert!(
        db.save_entry(&b, &note("invalid", answer), Some(0), true)
            .is_err()
    );
    assert!(
        db.begin_question(&b, "Моя часть", None, Some(0), Some(answer), true)
            .is_err()
    );
    assert!(db.validate_shared(&[quote], Some(0), true).is_err());
    assert!(db.messages(&b).unwrap().is_empty());
    assert!(db.open_meeting(&b).unwrap().entries.is_empty());
    let other = KnowledgeBase::open(&path, "other").unwrap();
    assert!(other.check_paste(None, answer).unwrap().is_none());
    db.save_entry(&b, &note("own", "В пятницу созвон с командой"), None, false)
        .unwrap();
    db.save_entry(&b, &note("same", answer), None, true)
        .unwrap();
    let own = begin(&db, &b, "Какие планы на пятницу?");
    db.bind_attempt(&b, own, &attempt(Some(tool.clone())))
        .unwrap();
    complete(&db, &b, own, answer);
    assert_eq!(
        db.check_paste(Some(&b), answer).unwrap(),
        Some((-own, "Моя встреча".to_owned()))
    );
    assert_eq!(
        db.check_paste(Some(&a), answer).unwrap(),
        Some((-first, "Частное название".to_owned()))
    );
    let standalone = db
        .begin_question(&b, quote, None, None, None, true)
        .unwrap();
    assert_eq!(db.current_question(&b, standalone).unwrap(), quote);
    db.set_verified_tools(&[]).unwrap();
    assert_eq!(db.check_paste(Some(&b), quote).unwrap(), foreign);
}

#[test]
fn verified_connection_and_persisted_grant_are_both_required_at_every_read() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("grant.sqlite");
    let mut db = KnowledgeBase::open(&path, "work").unwrap();
    let other = KnowledgeBase::open(&path, "other").unwrap();
    assert!(db.load_settings().unwrap().is_none());
    let tool = grant("version-1");
    let enabled = std::slice::from_ref(&tool);
    let config = json!({"selected":"example"});
    assert_eq!(db.save_settings(0, &config, enabled).unwrap(), 1);
    assert!(db.save_settings(0, &json!({}), &[]).is_err());
    assert!(other.load_settings().unwrap().is_none());
    let a = db.create_meeting("А", None).unwrap();
    let b = db
        .create_meeting_in("Б", None, None, MeetingContext::Chat(&a))
        .unwrap();
    let turn = begin(&db, &a, "Найди публикацию");
    let selected = attempt(Some(tool.clone()));
    assert!(db.bind_attempt(&a, turn, &selected).is_err());
    db.set_verified_tools(enabled).unwrap();
    db.bind_attempt(&a, turn, &selected).unwrap();
    assert_eq!(db.attempt(&a, turn).unwrap(), Some(selected.clone()));
    assert!(db.bind_attempt(&a, turn, &selected).is_err());
    assert!(
        db.record_tool_excerpt(&a, turn, &grant("version-2"), "Поиск", "Подмена")
            .is_err()
    );
    let id = db
        .record_tool_excerpt(&a, turn, &tool, "Поиск", "Выдержка киноварь")
        .unwrap();
    db.cite(&a, turn, &[(1, id)]).unwrap();
    let mut step = WorkStep::event("Поиск завершён");
    step.evidence_ids = vec![id];
    db.write_step(&a, turn, &mut step).unwrap();
    complete(&db, &a, turn, "Проверенный материал киноварь");
    assert!(db.open_evidence(&a, id).unwrap().link.is_none());
    assert!(db.open_evidence(&b, id).is_err());
    let follow = db
        .begin_question(&a, "Уточнение коралл", Some(turn), None, None, false)
        .unwrap();
    let prior = db.prompt_history(&a, follow).unwrap();
    assert!(!prior.iter().any(|m| m.id == turn));
    complete(&db, &a, follow, "Результат индиго");
    db.save_entry(&a, &note("copy", "Перенос киноварь"), Some(id), false)
        .unwrap();
    db.save_entry(&a, &note("derived", "Перенос индиго"), Some(-follow), false)
        .unwrap();
    assert!(
        db.validate_shared(&["Перенос индиго"], None, false)
            .is_err()
    );
    db.save_entry(&a, &note("ordinary", "Самостоятельная запись"), None, false)
        .unwrap();
    assert_eq!(db.open_meeting(&a).unwrap().entries.len(), 3);
    let quote = begin(&db, &a, "Обычный поиск");
    let query = "киноварь индиго коралл";
    let history = serde_json::to_string(&db.prompt_history(&a, quote).unwrap()).unwrap();
    assert!(
        !history.contains("киноварь") && !history.contains("индиго") && !history.contains("коралл")
    );
    assert!(db.search_for_turn(&a, quote, query, 5).unwrap().is_empty());
    complete(&db, &a, quote, "Собственный ответ");
    let linked = db.begin_turn(&b, "Что известно?", None).unwrap();
    assert!(db.search_for_turn(&b, linked, query, 5).unwrap().is_empty());
    let messages = db.messages(&a).unwrap();
    assert_eq!(messages[1].attempt, Some(selected));
    assert_eq!(messages[1].origin, Some(-turn));
    assert_eq!(messages[1].steps.len(), 1);
    assert!(messages[2].has_dependencies);
    assert!(
        db.begin_question(&a, "", None, Some(id), Some("Выдержка киноварь"), false)
            .is_err()
    );
    let linked_question = db
        .begin_question(
            &a,
            "Вопрос о данных",
            None,
            Some(id),
            Some("Выдержка киноварь"),
            false,
        )
        .unwrap();
    assert_eq!(
        db.current_question(&a, linked_question).unwrap(),
        "Вопрос о данных"
    );
    assert!(
        !serde_json::to_string(&db.prompt_history(&a, linked_question).unwrap())
            .unwrap()
            .contains("киноварь")
    );
    complete(&db, &a, linked_question, "Пересказ переноса");
    drop(db);
    let db = KnowledgeBase::open(&path, "work").unwrap();
    assert_eq!(db.load_settings().unwrap(), Some((1, config.clone())));
    assert!(db.open_evidence(&a, id).is_err());
    assert_eq!(db.open_meeting(&a).unwrap().entries.len(), 1);
    let closed = db.messages(&a).unwrap();
    assert!(
        closed[1..4]
            .iter()
            .all(|m| m.status == "restricted" && m.steps.is_empty() && m.attempt.is_none())
    );
    assert_eq!(closed[5].text, "Собственный ответ");
    db.set_verified_tools(enabled).unwrap();
    assert!(db.open_evidence(&a, id).is_ok());
    let admin = KnowledgeBase::open(&path, "work").unwrap();
    assert_eq!(admin.save_settings(1, &config, &[]).unwrap(), 2);
    assert!(db.open_evidence(&a, id).is_err());
    assert!(admin.save_settings(2, &config, enabled).is_err());
    assert_eq!(admin.load_settings().unwrap(), Some((2, config.clone())));
    let replacement = grant("version-2");
    let enabled = std::slice::from_ref(&replacement);
    admin.save_settings(2, &config, enabled).unwrap();
    db.set_verified_tools(enabled).unwrap();
    assert!(db.open_evidence(&a, id).is_err());
    assert_eq!(db.open_meeting(&a).unwrap().entries.len(), 1);
    drop(db);
    let db = KnowledgeBase::open(&path, "work").unwrap();
    db.set_verified_tools(enabled).unwrap();
    assert!(db.open_evidence(&a, id).is_err());
    assert!(db.search_for_turn(&b, linked, query, 5).unwrap().is_empty());
}

#[test]
fn retry_checks_exact_attempt_and_permission_before_resetting_any_prior_text() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("attempt.sqlite");
    let mut db = KnowledgeBase::open(&path, "work").unwrap();
    let key = db.create_meeting("А", None).unwrap();
    let tool = grant("first");
    let grants = std::slice::from_ref(&tool);
    db.save_settings(0, &json!({}), grants).unwrap();
    db.set_verified_tools(grants).unwrap();
    let expected = attempt(Some(tool.clone()));
    let turn = begin(&db, &key, "Проверка");
    db.bind_attempt(&key, turn, &expected).unwrap();
    db.append_delta(&key, turn, "Сохранённый ответ").unwrap();
    db.finish_turn(&key, turn, "interrupted", None).unwrap();
    drop(db);
    let db = KnowledgeBase::open(&path, "work").unwrap();
    assert!(db.retry_checked(&key, turn, &expected).is_err());
    db.set_verified_tools(grants).unwrap();
    assert!(db.retry_turn(&key, turn).is_err());
    for bad in [
        Attempt {
            fingerprint: "different-arguments".into(),
            ..expected.clone()
        },
        Attempt {
            agent: "another".into(),
            ..expected.clone()
        },
        Attempt {
            model: Some("different".into()),
            ..expected.clone()
        },
        Attempt {
            manual: false,
            ..expected.clone()
        },
        Attempt {
            tool: Some(grant("second")),
            ..expected.clone()
        },
    ] {
        assert!(db.retry_checked(&key, turn, &bad).is_err());
        assert_eq!(db.messages(&key).unwrap()[1].text, "Сохранённый ответ");
    }
    db.retry_checked(&key, turn, &expected).unwrap();
    assert!(db.messages(&key).unwrap()[1].text.is_empty());
    db.set_verified_tools(&[]).unwrap();
    assert!(db.check_turn(&key, turn).is_err());
    assert!(
        db.record_tool_excerpt(&key, turn, &tool, "Поиск", "Поздний текст")
            .is_err()
    );
    assert!(db.append_delta(&key, turn, "Поздний текст").is_err());
    db.delete_meeting(&key).unwrap();
    assert!(db.attempt(&key, turn).is_err());
    let raw = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(
        raw.query_one("SELECT count(*) FROM message_tools", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn local_context_is_separate_from_scope_and_its_derivatives_never_cross_meetings() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("context.sqlite");
    let mut db = KnowledgeBase::open(&path, "work").unwrap();
    db.save_context(
        "project",
        &ProjectContext {
            name: "Проект".into(),
            goal: "Посторонняя цель".into(),
            text: "Посторонняя заготовка".into(),
            sources: vec![],
        },
    )
    .unwrap();
    let a = db
        .create_meeting_in(
            "А",
            Some("project"),
            None,
            MeetingContext::Text("Маркер охра"),
        )
        .unwrap();
    let b = db
        .create_meeting_in("Б", Some("project"), None, MeetingContext::Chat(&a))
        .unwrap();
    let card = db.open_meeting(&a).unwrap();
    assert_eq!(card.goal, "Маркер охра");
    assert!(card.entries.is_empty() && card.linked_key.is_none());
    let card = db.open_meeting(&b).unwrap();
    assert_eq!(card.goal, "");
    assert_eq!(card.linked_key.as_ref(), Some(&a));
    assert!(card.entries.is_empty());
    let answer = begin(&db, &a, "Своя реплика");
    assert_eq!(db.context_for_turn(&a, answer).unwrap(), "Маркер охра");
    complete(&db, &a, answer, "Производная бирюза");
    let follow = db
        .begin_question(&a, "Уточнение лазурь", Some(answer), None, None, false)
        .unwrap();
    complete(&db, &a, follow, "Второй пересказ пурпур");
    db.save_entry(&a, &note("copied", "Заметка нефрит"), Some(-answer), false)
        .unwrap();
    db.save_entry(&a, &note("own", "Своя заметка"), None, false)
        .unwrap();
    let turn = db.begin_turn(&b, "Поищи маркеры", None).unwrap();
    assert_eq!(db.context_for_turn(&b, turn).unwrap(), "");
    drop(db);
    let db = KnowledgeBase::open(&path, "work").unwrap();
    let markers = "охра бирюза лазурь пурпур нефрит посторонняя";
    assert!(db.search_for_turn(&b, turn, markers, 5).unwrap().is_empty());
    let found = db.search_for_turn(&b, turn, "Своя", 5).unwrap();
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|h| h.quote.starts_with("Своя")));
    db.unlink_meeting(&b).unwrap();
    assert_eq!(db.context_for_turn(&b, turn).unwrap(), "");
}

fn legacy(path: &std::path::Path, version: i32) -> rusqlite::Connection {
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch(include_str!("../src/knowledge/schema.sql"))
        .unwrap();
    db.execute_batch(include_str!("../src/knowledge/chat.sql"))
        .unwrap();
    db.execute_batch(include_str!("../src/knowledge/chat_access.sql"))
        .unwrap();
    if version == 4 {
        db.execute_batch(include_str!("../src/knowledge/linked.sql"))
            .unwrap();
        db.execute_batch(include_str!("../src/knowledge/work.sql"))
            .unwrap();
        db.execute_batch(include_str!("../src/knowledge/recordings.sql"))
            .unwrap();
    }
    db
}

#[test]
fn migration_protects_old_handbook_and_anchor_only_continuations_under_same_server_name() {
    for version in [3, 4] {
        let dir = tempdir().unwrap();
        let path = dir.path().join("legacy.sqlite");
        let old = legacy(&path, version);
        old.execute_batch("INSERT INTO meetings(workspace,key,name,goal) VALUES('work','old','А','');
            INSERT INTO sources(workspace,key,allowed,revision) VALUES('work','handbook/project',1,1);
            INSERT INTO fragments(source_id,kind,key,quote,link) VALUES(1,'source','key','Справочник','https://example.test');
            INSERT INTO chat_messages(meeting_id,role,status,body) VALUES
                (1,'user','completed','Вопрос'),(1,'assistant','completed','Непроверенная публикация'),
                (1,'user','completed','Зависимое уточнение'),(1,'assistant','completed','Вторичный ответ'),
                (1,'user','completed','Свой новый вопрос'),(1,'assistant','completed','Самостоятельный ответ');
            INSERT INTO chat_evidence(assistant_id,fragment_id,anchor_quote,anchor_revision,kind,title,quote,cited) VALUES
                (2,1,'Справочник',1,'source','Локальная запись','Справочник',0),
                (2,1,'Справочник',1,'mcp','Handbook','Непроверенная публикация',1);
            INSERT INTO chat_dependencies VALUES (2,1),(2,2),(3,1),(4,1);").unwrap();
        if version == 4 {
            old.execute_batch("UPDATE chat_messages SET mode='independent' WHERE id IN (5,6);
                INSERT INTO fragments(meeting_id,kind,key,quote,origin) VALUES(1,'note','copy','Из старого источника',2);
                INSERT INTO chat_steps(assistant_id,kind,server,tool,params,status,detail)
                VALUES(2,'tool','server','handbook_project','','completed','Непроверенная публикация')").unwrap();
        }
        drop(old);
        let mut db = KnowledgeBase::open(&path, "work").unwrap();
        let tool = ToolGrant {
            tool: "handbook_project".into(),
            ..grant("v1")
        };
        db.save_settings(0, &json!({}), std::slice::from_ref(&tool))
            .unwrap();
        db.create_meeting_in("Б", None, None, MeetingContext::Chat("old"))
            .unwrap();
        let b = db.list_meetings().unwrap().remove(0).key;
        let turn = db.begin_turn(&b, "Проверка", None).unwrap();
        drop(db);
        for _ in 0..2 {
            let db = KnowledgeBase::open(&path, "work").unwrap();
            db.set_verified_tools(std::slice::from_ref(&tool)).unwrap();
            let messages = db.messages("old").unwrap();
            assert_eq!(messages[0].text, "Вопрос");
            assert!(
                messages[1..4]
                    .iter()
                    .all(|m| m.status == "restricted" && m.steps.is_empty())
            );
            assert_eq!(messages[4].text, "Свой новый вопрос");
            assert_eq!(messages[5].text, "Самостоятельный ответ");
            assert!(db.open_evidence("old", 2).is_err());
            assert!(db.open_meeting("old").unwrap().entries.is_empty());
            let hits = db
                .search_for_turn(&b, turn, "непроверенная зависимое вторичный", 4)
                .unwrap();
            assert!(hits.is_empty());
            assert!(
                db.search("old", Search::Text("источника"))
                    .unwrap()
                    .is_empty()
            );
        }
    }
}

#[test]
fn old_linked_goal_and_agenda_stay_in_the_card_only_even_after_unlink() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("mixed.sqlite");
    let old = legacy(&path, 4);
    old.execute_batch("INSERT INTO meetings(workspace,key,name,goal,linked_id)
        VALUES('work','a','А','',NULL),('work','b','Б','Маркер рубин',1);
        INSERT INTO fragments(meeting_id,kind,key,quote) VALUES(2,'prepared','agenda','Маркер опал');
        INSERT INTO chat_messages(meeting_id,role,status,body) VALUES
        (2,'user','completed','Вопрос'),(2,'assistant','completed','Маркер родонит');
        INSERT INTO chat_evidence(assistant_id,fragment_id,anchor_quote,kind,title,quote,cited,owner_id)
        VALUES(2,1,'Маркер опал','prepared','Повестка','Маркер опал',1,2);
        INSERT INTO chat_dependencies VALUES(2,1);").unwrap();
    drop(old);
    for linked in [true, false] {
        let db = KnowledgeBase::open(&path, "work").unwrap();
        let card = db.open_meeting("b").unwrap();
        assert_eq!(card.goal, "Маркер рубин");
        assert_eq!(card.linked_key.is_some(), linked);
        assert_eq!(card.entries[0].quote, "Маркер опал");
        assert!(db.search("b", Search::Exact("agenda")).unwrap().is_empty());
        assert!(db.search_ranked("b", "опал", 3).unwrap().is_empty());
        assert!(db.by_id("b", 1).unwrap().is_none());
        assert!(db.open_evidence("b", 1).is_err());
        assert_eq!(db.messages("b").unwrap()[1].status, "restricted");
        let turn = begin(&db, "b", "Новый вопрос");
        assert_eq!(db.context_for_turn("b", turn).unwrap(), "");
        assert!(
            db.search_for_turn("b", turn, "опал родонит рубин", 5)
                .unwrap()
                .is_empty()
        );
        assert!(db.record_evidence("b", turn, &card.entries[0]).is_err());
        let history = serde_json::to_string(&db.prompt_history("b", turn).unwrap()).unwrap();
        assert!(!history.contains("Маркер"));
        complete(&db, "b", turn, "Ответ");
        if linked {
            db.unlink_meeting("b").unwrap()
        }
    }
}

fn local_source(key: &str) -> SourceImport {
    SourceImport {
        key: key.into(),
        revision: 1,
        recorded_at: "2026-12-13".into(),
        related: vec![],
        fragments: vec![SourceFragment {
            key: "source".into(),
            text: "Доступ ограничен правилами проекта".into(),
            link: Some("https://example.test/project".into()),
            time_ms: None,
        }],
    }
}

#[test]
fn copied_local_answer_and_citation_stay_bound_to_the_source_after_restart() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("local-transfer.sqlite");
    let mut db = KnowledgeBase::open(&path, "work").unwrap();
    db.seed_context("project", "Проект", &[local_source("shared")])
        .unwrap();
    db.seed_context("other", "Другая область", &[]).unwrap();
    let a = db.create_meeting("А", Some("project")).unwrap();
    let b = db
        .create_meeting_with("Б", Some("other"), None, Some(&a))
        .unwrap();
    let question = begin(&db, &a, "Какие условия?");
    let source = db.search_ranked(&a, "shared", 1).unwrap().remove(0);
    let citation = db.record_evidence(&a, question, &source).unwrap();
    db.cite(&a, question, &[(1, citation)]).unwrap();
    let answer = "Секретный регламент предусматривает исключение";
    complete(&db, &a, question, answer);
    drop(db);

    let mut db = KnowledgeBase::open(&path, "work").unwrap();
    let origin = db.messages(&a).unwrap()[1].origin;
    assert_eq!(origin, Some(-question));
    for text in [answer, source.quote.as_str()] {
        assert_eq!(
            db.check_paste(Some(&a), text).unwrap(),
            Some((-question, "А".into()))
        );
        assert!(
            db.save_entry(&a, &note("plain", text), None, false)
                .is_err()
        );
        assert!(
            db.begin_question(&a, text, None, None, None, false)
                .is_err()
        );
        assert!(db.validate_shared(&[text], None, false).is_err());
        assert_eq!(
            db.check_paste(Some(&b), text).unwrap(),
            Some((0, "другой встречи".into()))
        );
    }
    db.save_entry(&a, &note("copy", answer), origin, false)
        .unwrap();
    db.save_entry(&a, &note("quote", &source.quote), Some(citation), false)
        .unwrap();
    assert_eq!(db.open_meeting(&a).unwrap().entries.len(), 2);
    let follow = db
        .begin_question(&a, "Уточни сроки", Some(question), None, None, false)
        .unwrap();
    complete(&db, &a, follow, "Секретный срок согласуют отдельно");
    assert_eq!(db.messages(&a).unwrap()[3].origin, Some(-follow));
    let past = begin(&db, &b, "Что решили в прошлый раз?");
    let search = |db: &KnowledgeBase| {
        db.search_for_turn(&b, past, "Секретный ограничен", 8)
            .unwrap()
    };
    assert!(
        search(&db)
            .iter()
            .all(|hit| hit.quote != answer && hit.quote != source.quote)
    );
    db.set_access("shared", false).unwrap();
    drop(db);

    let db = KnowledgeBase::open(&path, "work").unwrap();
    assert!(db.open_meeting(&a).unwrap().entries.is_empty());
    assert!(
        db.messages(&a).unwrap()[1..]
            .iter()
            .all(|m| m.status == "restricted")
    );
    assert!(db.search(&a, Search::Text("Секретный")).unwrap().is_empty());
    assert!(db.open_evidence(&a, citation).is_err());
    assert!(
        search(&db)
            .iter()
            .all(|hit| hit.quote != answer && hit.quote != source.quote)
    );
}

#[test]
fn revoked_origin_requires_confirmation_only_for_plain_text() {
    let dir = tempdir().unwrap();
    let mut db = KnowledgeBase::open(dir.path().join("revoked.sqlite"), "work").unwrap();
    db.seed_context("project", "Проект", &[local_source("shared")])
        .unwrap();
    let key = db.create_meeting("Название встречи", None).unwrap();
    let turn = begin(&db, &key, "Что выяснили?");
    let source = db.search_ranked(&key, "shared", 1).unwrap().remove(0);
    db.record_evidence(&key, turn, &source).unwrap();
    let text = "Согласовали новый срок поставки";
    complete(&db, &key, turn, text);
    db.set_access("shared", false).unwrap();
    assert_eq!(
        db.check_paste(Some(&key), text).unwrap(),
        Some((0, "другой встречи".into()))
    );
    let entry = note("own", text);
    assert!(db.save_entry(&key, &entry, Some(-turn), true).is_err());
    assert!(
        db.begin_question(&key, "Вопрос", None, Some(-turn), Some(text), true)
            .is_err()
    );
    assert_eq!(
        db.save_entry(&key, &entry, None, false)
            .unwrap_err()
            .to_string(),
        "Выберите источник вставки или подтвердите самостоятельный текст"
    );
    db.save_entry(&key, &entry, None, true).unwrap();
    assert_eq!(db.open_meeting(&key).unwrap().entries[0].origin, None);
}

#[test]
fn handbook_checks_its_local_anchor_and_registration_after_restart() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("handbook.sqlite");
    let mut db = KnowledgeBase::open(&path, "work").unwrap();
    let key = db.create_meeting("Чат", None).unwrap();
    db.seed_context("project", "Проект", &[local_source("handbook/project")])
        .unwrap();
    let grant = ToolGrant {
        tool: "handbook_project".into(),
        ..grant("v1")
    };
    let grants = std::slice::from_ref(&grant);
    db.save_settings(0, &json!({}), grants).unwrap();
    db.set_verified_tools(grants).unwrap();
    let answer = begin(&db, &key, "Ревизия?");
    db.bind_attempt(&key, answer, &attempt(Some(grant.clone())))
        .unwrap();
    let anchor = db
        .search_ranked(&key, "handbook/project", 1)
        .unwrap()
        .remove(0);
    let id = db
        .record_handbook(&key, answer, &anchor, "Справочник", "Публикация 12", None)
        .unwrap();
    db.cite(&key, answer, &[(1, id)]).unwrap();
    complete(&db, &key, answer, "Публикация 12");
    let follow = db
        .begin_question(&key, "Уточнение", Some(answer), None, None, false)
        .unwrap();
    complete(&db, &key, follow, "Пересказ");
    drop(db);
    let mut db = KnowledgeBase::open(&path, "work").unwrap();
    assert!(db.open_evidence(&key, id).is_err());
    db.set_verified_tools(grants).unwrap();
    assert_eq!(db.open_evidence(&key, id).unwrap().quote, "Публикация 12");
    db.set_access("handbook/project", false).unwrap();
    assert!(db.open_evidence(&key, id).is_err());
    assert!(
        db.messages(&key).unwrap()[1..]
            .iter()
            .all(|m| m.status == "restricted")
    );
}

#[test]
fn deleting_a_linked_answer_cannot_release_a_question_quoting_a_revoked_shared_source() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("cascade.sqlite");
    let mut db = KnowledgeBase::open(&path, "work").unwrap();
    db.seed_context("project", "Проект", &[local_source("shared")])
        .unwrap();
    let a = db.create_meeting("А", None).unwrap();
    db.save_meeting(&a, &[note("key", "Данные встречи")], &[])
        .unwrap();
    let b = db
        .create_meeting_in("Б", None, None, MeetingContext::Chat(&a))
        .unwrap();
    let turn = begin(&db, &b, "Прошлый раз. Доступ ограничен правилами проекта");
    let linked = db.search_for_turn(&b, turn, "Данные", 1).unwrap().remove(0);
    db.record_evidence(&b, turn, &linked).unwrap();
    let common = db.search_ranked(&b, "shared", 1).unwrap().remove(0);
    db.record_evidence(&b, turn, &common).unwrap();
    complete(&db, &b, turn, "Смешанный ответ");
    db.set_access("shared", false).unwrap();
    assert_eq!(db.messages(&b).unwrap()[0].status, "restricted");
    db.delete_meeting(&a).unwrap();
    drop(db);
    let db = KnowledgeBase::open(&path, "work").unwrap();
    assert_eq!(db.messages(&b).unwrap()[0].status, "restricted");
    let next = begin(&db, &b, "Заново");
    assert_eq!(db.prompt_history(&b, next).unwrap().len(), 1);
}

#[test]
fn model_history_inherits_only_the_six_previous_messages_and_current_question() {
    let dir = tempdir().unwrap();
    let mut db = KnowledgeBase::open(dir.path().join("window.sqlite"), "work").unwrap();
    db.seed_context(
        "scope",
        "Проект",
        &[local_source("old"), local_source("included")],
    )
    .unwrap();
    let key = db.create_meeting("Обсуждение", Some("scope")).unwrap();
    for n in 1..=4 {
        let turn = begin(&db, &key, &format!("Вопрос {n}"));
        if n <= 2 {
            let hit = db
                .search_ranked(&key, if n == 1 { "old" } else { "included" }, 1)
                .unwrap()
                .remove(0);
            db.record_evidence(&key, turn, &hit).unwrap();
        }
        complete(&db, &key, turn, &format!("Ответ {n}"));
    }
    let turn = db.begin_turn(&key, "Продолжим?", None).unwrap();
    assert_eq!(db.current_question(&key, turn).unwrap(), "Продолжим?");
    let history = db.prompt_history(&key, turn).unwrap();
    assert_eq!(history.len(), 7);
    assert_eq!(history[0].text, "Вопрос 2");
    assert_eq!(history[6].text, "Продолжим?");
    db.set_access("old", false).unwrap();
    db.check_turn(&key, turn).unwrap();
    db.set_access("included", false).unwrap();
    assert!(db.check_turn(&key, turn).is_err());
}
