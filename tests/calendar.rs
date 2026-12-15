use jiff::Timestamp;
use meetyai::knowledge::{
    CalendarInput, CreateInput, CreateIntent, DeleteIntent, KnowledgeBase, Phase, Placement,
    ProjectContext, Result, Search, Slot, SourceFragment, SourceImport, web_link,
};
use rusqlite::Connection;
use serde_json::json;
use std::time::{Duration, Instant};
use tempfile::tempdir;

const ZONE: &str = "Asia/Yekaterinburg";
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

fn instant(text: &str) -> i64 {
    text.parse::<Timestamp>().unwrap().as_millisecond()
}

fn slot(start: &str, end: &str, zone: &str) -> Slot {
    Slot {
        plan_start_ms: instant(start),
        plan_end_ms: instant(end),
        zone: zone.into(),
        start_local: start.into(),
        end_local: end.into(),
    }
}

fn plan(n: u64) -> CalendarInput {
    serde_json::from_value(json!({
        "key":null,"requestId":format!("9f24ab3c-9758-4fd5-a542-{n:012}"),"expectedRevision":null,
        "name":"Встреча","color":"lilac","context":null,"groupKey":null,"linkedKey":null,
        "preparation":{"goal":"","description":"","agenda":"","questions":"","links":[]},
        "entries":[], "confirmedValues":[],"callUrl":null,
        "slot":slot("2099-12-31T23:30:00+05:00","2100-01-01T00:30:00+05:00",ZONE),
    }))
    .unwrap()
}

fn quick(n: u64, intent: CreateIntent) -> CreateInput {
    let input = plan(n);
    let quick = CreateInput {
        card: input.card,
        zone: ZONE.into(),
        request_id: input.request_id.unwrap(),
        intent,
    };
    serde_json::from_value(serde_json::to_value(quick).unwrap()).unwrap()
}

fn edit(input: &CalendarInput, key: &str, revision: i64) -> CalendarInput {
    CalendarInput {
        key: Some(key.into()),
        request_id: None,
        expected_revision: Some(revision),
        ..input.clone()
    }
}

#[test]
fn hidden_plan_rejects_chat_commands_and_stale_confirmation_even_when_started_elsewhere()
-> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("calendar.sqlite3");
    let mut a = KnowledgeBase::open(&path, "a")?;
    let b = KnowledgeBase::open(&path, "a")?;
    let foreign = KnowledgeBase::open(&path, "b")?;
    let mut input = plan(1);
    let group = a.create_group("Команда")?;
    input.card.group_key = Some(group.clone());
    input.card.entries.push(serde_json::from_value(
        json!({"kind":"note","key":"one","text":"Мой вопрос"}),
    )?);
    let saved = a.save_calendar(&input)?.card;
    assert_eq!(saved.timing.phase, Phase::Planned);
    let revision = saved.timing.revision;
    let key = &saved.key;
    assert_eq!(b.save_calendar(&input)?.card.key, *key);
    input.card.name = "Другой запрос".into();
    assert!(b.save_calendar(&input).is_err());
    assert!(a.list_meetings()?.is_empty());
    assert!(a.open_meeting(key).is_err());
    assert!(a.messages(key).is_err());
    assert!(a.begin_turn(key, "Вопрос", None).is_err());
    assert!(a.validate_preparation(key).is_err());
    assert!(
        a.create_meeting_with("Ссылка", None, None, Some(key))
            .is_err()
    );
    assert!(a.save_meeting(key, &[], &[]).is_err());
    assert!(a.move_meeting(key, None).is_err());
    assert!(a.delete_meeting(key).is_err());
    assert!(a.unschedule(key, revision).is_err());
    assert!(a.validate_recording_owner(key).is_err());
    assert!(a.register_recording(key, "session", b"directory").is_err());
    assert!(a.meeting_recordings(key, None).is_err());
    assert!(a.search(key, Search::Text("вопрос"))?.is_empty());
    assert!(foreign.upcoming()?.is_empty());
    assert!(foreign.calendar_detail(key).is_err());
    assert!(foreign.activate(key, revision, ZONE).is_err());
    assert!(
        a.validate_delete(key, revision, Phase::Planned, DeleteIntent::Chat)
            .is_err()
    );
    a.validate_delete(key, revision, Phase::Planned, DeleteIntent::Plan)?;
    let first = b.activate(key, revision, "Europe/Berlin")?;
    let second = a.activate(key, revision, ZONE)?;
    assert_eq!(first.timing.started_ms, second.timing.started_ms);
    assert_eq!(first.timing.revision, second.timing.revision);
    assert_eq!(first.timing.zone.as_deref(), Some(ZONE));
    assert!(a.upcoming()?.is_empty());
    assert_eq!(a.list_meetings()?.len(), 1);
    let opened = a.open_meeting(key)?;
    assert_eq!(opened.group_key.as_deref(), Some(group.as_str()));
    assert_eq!(opened.entries[0].quote, "Мой вопрос");
    a.register_recording(key, "session", b"directory")?;
    a.register_recording_file(key, "session", b"directory", "system.txt", b"txt")?;
    assert_eq!(
        a.meeting_recordings(key, Some("session"))?[0].files[0].1,
        b"txt"
    );
    assert!(a.meeting_recordings(key, Some("other"))?.is_empty());
    assert!(foreign.meeting_recordings(key, None).is_err());
    assert!(
        a.delete_confirmed(key, revision, Phase::Planned, DeleteIntent::Plan)
            .is_err()
    );
    assert!(a.pending_recordings()?.is_empty());
    assert!(
        a.reschedule(key, revision, input.slot.as_ref().unwrap())
            .is_err()
    );
    let current = first.timing.revision;
    let active = a.unschedule(key, current)?;
    assert_eq!(active.timing.placement, Placement::Undated);
    assert_eq!(a.undated(0, 10)?[0].key, *key);
    assert_eq!(a.unfinished(0, 10)?[0].key, *key);
    assert!(a.pending_recordings()?.is_empty());
    let back = a.reschedule(key, active.timing.revision, input.slot.as_ref().unwrap())?;
    assert_eq!(back.timing.started_ms, first.timing.started_ms);
    assert!(a.undated(0, 10)?.is_empty());
    a.delete_confirmed(key, back.timing.revision, Phase::Active, DeleteIntent::Chat)?;
    assert_eq!(a.pending_recordings()?.len(), 1);
    assert!(b.calendar_detail(key).is_err());
    Ok(())
}

#[test]
fn tombstones_survive_restart_but_keep_no_key_or_content() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("removed.sqlite3");
    let input = plan(11);
    let quick = quick(12, CreateIntent::Chat);
    {
        let db = KnowledgeBase::open(&path, "one")?;
        let saved = db.save_calendar(&input)?.card;
        db.delete_confirmed(
            &saved.key,
            saved.timing.revision,
            Phase::Planned,
            DeleteIntent::Plan,
        )?;
        let key = db.create_quick(&quick)?;
        assert_eq!(db.create_quick(&quick)?, key);
        db.delete_meeting(&key)?;
    }
    let db = KnowledgeBase::open(&path, "one")?;
    assert!(
        db.save_calendar(&input)
            .unwrap_err()
            .to_string()
            .contains("удалена")
    );
    assert!(
        db.create_quick(&quick)
            .unwrap_err()
            .to_string()
            .contains("удалена")
    );
    let raw = Connection::open(&path)?;
    assert_eq!(
        raw.prepare("SELECT * FROM retired_create_ids")?
            .column_names()
            .collect::<Vec<_>>(),
        ["workspace", "create_request_id"]
    );
    assert_eq!(
        raw.query_one("SELECT count(*) FROM retired_create_ids", [], |r| r
            .get::<_, i64>(0))?,
        2
    );
    assert!(db.list_meetings()?.is_empty());
    KnowledgeBase::open(&path, "other")?.save_calendar(&input)?;
    Ok(())
}

#[test]
fn direct_chat_activation_points_reopen_and_idempotent_finish_are_independent() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("active.sqlite3");
    let db = KnowledgeBase::open(&path, "a")?;
    let chat = db.create_quick(&quick(20, CreateIntent::Chat))?;
    let c = db.open_meeting(&chat)?;
    assert_eq!(c.timing.phase, Phase::Chat);
    assert_eq!(c.timing.placement, Placement::None);
    assert!(db.undated(0, 10)?.is_empty());
    assert!(db.unfinished(0, 10)?.is_empty());
    assert!(db.finish(&chat, c.timing.revision).is_err());
    let planned = db.reschedule(&chat, c.timing.revision, plan(21).slot.as_ref().unwrap())?;
    assert_eq!(planned.timing.phase, Phase::Chat);
    assert_eq!(planned.timing.started_ms, None);
    assert!(db.upcoming()?.is_empty());
    let undated = db.unschedule(&chat, planned.timing.revision)?;
    let a = db.activate(&chat, undated.timing.revision, ZONE)?;
    let start = a.timing.started_ms.unwrap();
    assert!(db.calendar_range(start - 1, start)?.is_empty());
    assert_eq!(db.calendar_range(start, start + 1)?[0].key, chat);
    assert!(db.calendar_range(start + 1, start + DAY)?.is_empty());
    let direct = quick(22, CreateIntent::Start);
    let other = db.create_quick(&direct)?;
    assert_eq!(db.create_quick(&direct)?, other);
    drop(db);
    let db = KnowledgeBase::open(&path, "a")?;
    assert_eq!(db.unfinished(0, 10)?.len(), 2);
    assert_ne!(db.unfinished(0, 1)?[0].key, db.unfinished(1, 1)?[0].key);
    std::thread::sleep(Duration::from_millis(5));
    let done = db.finish(&chat, a.timing.revision)?;
    let end = done.timing.finished_ms.unwrap();
    assert!(end > start);
    assert_eq!(
        db.finish(&chat, a.timing.revision)?.timing.finished_ms,
        Some(end)
    );
    assert!(
        db.calendar_range(end, end + DAY)?
            .iter()
            .all(|m| m.key != chat)
    );
    assert!(
        db.calendar_range(end - 1, end)?
            .iter()
            .any(|m| m.key == chat)
    );
    assert!(db.activate(&chat, done.timing.revision, ZONE).is_err());
    let hidden = db.unschedule(&chat, done.timing.revision)?;
    assert_eq!(hidden.timing.finished_ms, Some(end));
    assert!(db.calendar_range(start, end)?.iter().all(|m| m.key != chat));
    assert_eq!(db.unfinished(0, 10)?[0].key, other);
    let raw = Connection::open(path)?;
    raw.execute(
        "UPDATE meetings SET started_ms=started_ms+3600000 WHERE key=?1",
        [&other],
    )?;
    assert!(
        db.finish(&other, db.open_meeting(&other)?.timing.revision)
            .is_err()
    );
    assert_eq!(db.unfinished(0, 10)?.len(), 1);
    Ok(())
}

#[test]
fn zone_validation_rejects_gaps_and_inconsistent_offset_and_preserves_both_folds() -> Result<()> {
    let db = KnowledgeBase::open(":memory:", "test")?;
    let mut input = plan(30);
    let valid = slot(
        "2026-10-25T02:30:00+02:00",
        "2026-10-25T02:30:00+01:00",
        "Europe/Berlin",
    );
    assert_eq!(valid.plan_end_ms - valid.plan_start_ms, HOUR);
    for bad in [
        slot(
            "2026-03-29T02:30:00+01:00",
            "2026-03-29T05:00:00+02:00",
            "Europe/Berlin",
        ),
        Slot {
            zone: "Unknown/City".into(),
            ..valid.clone()
        },
        Slot {
            start_local: "2026-10-25T02:30:00".into(),
            ..valid.clone()
        },
        Slot {
            start_local: "2026-10-25T02:30:00+03:00".into(),
            ..valid.clone()
        },
        Slot {
            plan_start_ms: valid.plan_start_ms + 1,
            ..valid.clone()
        },
        Slot {
            plan_end_ms: valid.plan_start_ms,
            ..valid.clone()
        },
        Slot {
            plan_end_ms: valid.plan_start_ms - 1,
            ..valid.clone()
        },
    ] {
        input.slot = Some(bad);
        assert!(db.save_calendar(&input).is_err());
    }
    input.slot = Some(valid.clone());
    let item = db.save_calendar(&input)?.card;
    assert_eq!(item.timing.plan_start_ms, Some(valid.plan_start_ms));
    let after = db.reschedule(
        &item.key,
        item.timing.revision,
        &slot(
            "2026-10-25T05:30:00+05:00",
            "2026-10-25T06:30:00+05:00",
            ZONE,
        ),
    )?;
    assert_eq!(item.timing.plan_start_ms, after.timing.plan_start_ms);
    assert_eq!(item.timing.plan_end_ms, after.timing.plan_end_ms);
    assert_eq!(after.timing.zone.as_deref(), Some(ZONE));
    Ok(())
}

#[test]
fn upcoming_and_half_open_ranges_use_one_interval_per_key() -> Result<()> {
    let db = KnowledgeBase::open(":memory:", "test")?;
    let mut input = plan(40);
    input.card.call_url = Some("https://example.test/invite?token=protected".into());
    let item = db.save_calendar(&input)?.card;
    let start = item.timing.plan_start_ms.unwrap();
    let end = item.timing.plan_end_ms.unwrap();
    let midnight = instant("2100-01-01T00:00:00+05:00");
    assert!(db.calendar_range(end, end + HOUR)?.is_empty());
    assert!(db.calendar_range(start - HOUR, start)?.is_empty());
    assert_eq!(db.calendar_range(start, midnight)?.len(), 1);
    assert_eq!(db.calendar_range(midnight, end)?.len(), 1);
    let summary = serde_json::to_string(&db.calendar_range(start, end)?)?;
    assert!(!summary.contains("protected") && !summary.contains("preparation"));
    assert!(db.calendar_range(start, start).is_err());
    let mut ongoing = plan(41);
    ongoing.slot = Some(slot(
        "2000-01-01T00:00:00+05:00",
        "2099-12-31T12:00:00+05:00",
        ZONE,
    ));
    let first = db.save_calendar(&ongoing)?.card.key;
    let mut old = plan(42);
    old.slot = Some(slot(
        "2000-01-01T12:00:00+05:00",
        "2000-01-02T00:00:00+05:00",
        ZONE,
    ));
    db.save_calendar(&old)?;
    assert!(
        db.calendar_range(
            instant("2000-01-02T00:00:00+05:00"),
            instant("2000-01-03T00:00:00+05:00")
        )?
        .len()
            == 1
    );
    db.save_calendar(&plan(43))?;
    db.save_calendar(&plan(44))?;
    assert_eq!(db.upcoming()?.len(), 3);
    assert_eq!(db.upcoming()?[0].key, first);
    let active = db.activate(&item.key, item.timing.revision, ZONE)?;
    let fact = active.timing.started_ms.unwrap();
    assert!(
        db.calendar_range(fact, fact + 1)?
            .iter()
            .all(|m| m.key != item.key)
    );
    assert_eq!(
        db.calendar_range(start, end)?
            .iter()
            .filter(|m| m.key == item.key)
            .count(),
        1
    );
    Ok(())
}

fn source(key: &str) -> SourceImport {
    SourceImport {
        key: key.into(),
        revision: 1,
        recorded_at: "2026-12-15".into(),
        related: vec![],
        fragments: vec![SourceFragment {
            key: "source-material".into(),
            text: format!("Документ {key}"),
            time_ms: Some(0),
            link: None,
        }],
    }
}

#[test]
fn editing_a_plan_keeps_the_source_snapshot_and_private_preparation_across_links() -> Result<()> {
    let mut db = KnowledgeBase::open(":memory:", "test")?;
    db.seed_context("project", "Проект", &[source("blue")])?;
    db.seed_context("other", "Другое", &[source("green")])?;
    let mut previous = quick(50, CreateIntent::Chat);
    previous.card.preparation.agenda = "Только ведущий знает обозначение яшма".into();
    let a = db.create_quick(&previous)?;
    let mut plan = plan(51);
    plan.card.linked_key = Some(a.clone());
    plan.card.context = Some("project".into());
    plan.card.preparation.goal = "Сверить задачи".into();
    plan.card.preparation.description = "Обсуждение текущей итерации".into();
    plan.card.preparation.agenda = "Порядок выступлений и сроки".into();
    plan.card.preparation.questions = "Есть ли препятствия?".into();
    plan.card.preparation.links = vec![
        " https://doc.example.test/file ".into(),
        "".into(),
        "https://doc.example.test/file".into(),
    ];
    plan.card.call_url = Some("https://call.example.test/id?token=invitation".into());
    plan.card.entries.push(serde_json::from_value(
        json!({"kind":"text","text":"Образец бронза","key":"material"}),
    )?);
    let b = db.save_calendar(&plan)?.card;
    let revision = b.timing.revision;
    let key = b.key;
    assert_eq!(b.sources, ["blue"]);
    assert_eq!(b.preparation.links, ["https://doc.example.test/file"]);
    assert_eq!(b.entries.len(), 1);
    assert!(b.goal.is_empty());
    assert_eq!(db.calendar_detail(&a)?.related[0].key, key);
    assert_eq!(
        db.meeting_link(&key, revision, None)?,
        "https://call.example.test/id?token=invitation"
    );
    assert_eq!(
        db.meeting_link(&key, revision, Some(0))?,
        "https://doc.example.test/file"
    );
    assert!(db.meeting_link(&key, revision, Some(1)).is_err());
    db.save_context(
        "project",
        &ProjectContext {
            name: "Новый".into(),
            goal: "Шаблон".into(),
            text: "Нельзя подставлять".into(),
            sources: vec!["green".into()],
        },
    )?;
    let mut updated = edit(&plan, &key, revision);
    updated.card.preparation.agenda.push_str(" сдачи");
    updated.card.entries.clear();
    let agenda = &updated.card.preparation.agenda;
    assert!(db.check_paste(None, agenda)?.is_some());
    assert!(db.check_preparation_change(&key, agenda)?.is_none());
    assert!(db.check_preparation_change(&a, agenda)?.is_some());
    assert!(db.check_preparation_change("missing", agenda).is_err());
    assert!(
        db.check_preparation_change(&key, &previous.card.preparation.agenda)?
            .is_some()
    );
    let fresh = db.save_calendar(&updated)?.card;
    assert_eq!(fresh.context_name.as_deref(), Some("Проект"));
    assert_eq!(fresh.sources, ["blue"]);
    assert_eq!(fresh.entries.len(), 1);
    assert!(db.save_calendar(&updated).is_err());
    assert!(db.meeting_link(&key, revision, None).is_err());
    db.activate(&key, fresh.timing.revision, ZONE)?;
    assert_eq!(db.search(&key, Search::Exact("blue"))?.len(), 1);
    assert!(db.search(&key, Search::Exact("green"))?.is_empty());
    let active = db.open_meeting(&key)?;
    let mut illegal = edit(&updated, &key, active.timing.revision);
    illegal.card.context = None;
    assert!(db.save_calendar(&illegal).is_err());
    illegal.card.context = updated.card.context.clone();
    illegal.card.linked_key = None;
    assert!(db.save_calendar(&illegal).is_err());
    for question in ["Какие задачи должны подготовить?", "Продолжим обсуждение"]
    {
        let assistant = db.begin_turn(&key, question, None)?;
        let prompt = db.context_for_turn(&key, assistant)?;
        for expected in [
            "задачи",
            "итерации",
            "сдачи",
            "препятствия",
            "doc.example.test",
        ] {
            assert!(prompt.contains(expected), "{prompt}");
        }
        for forbidden in [
            "call.example.test",
            "invitation",
            "яшма",
            "Шаблон",
            "подставлять",
        ] {
            assert!(!prompt.contains(forbidden));
        }
        db.append_delta(&key, assistant, "Приватное решение гелиотроп")?;
        db.finish_turn(&key, assistant, "completed", None)?;
    }
    let c = db.create_meeting_with("Третья", None, None, Some(&key))?;
    let turn = db.begin_turn(&c, "В прошлый раз", None)?;
    let hits = db.search_for_turn(&c, turn, "гелиотроп яшма сроки бронза", 8)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].quote, "Образец бронза");
    assert!(
        db.check_paste(None, "Порядок выступлений и сроки сдачи")?
            .is_some()
    );
    db.set_access("blue", false)?;
    assert!(db.open_meeting(&key)?.sources.is_empty());
    assert!(db.search(&key, Search::Exact("green"))?.is_empty());
    assert!(db.search(&key, Search::Exact("blue"))?.is_empty());
    db.unlink_meeting(&key)?;
    let unlinked = db.open_meeting(&key)?;
    assert!(unlinked.linked_key.is_none());
    assert_eq!(unlinked.preparation, fresh.preparation);
    assert!(unlinked.timing.revision > active.timing.revision);
    Ok(())
}

#[test]
fn only_plans_can_replace_the_link_and_set_while_retaining_local_notes() -> Result<()> {
    let mut db = KnowledgeBase::open(":memory:", "test")?;
    db.seed_context("project", "Проект", &[source("permitted")])?;
    db.save_context(
        "empty",
        &ProjectContext {
            name: "Пустой набор".into(),
            goal: "Шаблон".into(),
            text: "Черновая повестка".into(),
            sources: vec![],
        },
    )?;
    let previous = db.create_meeting("Предыдущая", None)?;
    let another = db.create_meeting("Другая", None)?;
    let mut input = plan(52);
    input.card.context = Some("project".into());
    input.card.linked_key = Some(previous.clone());
    input.card.entries.push(serde_json::from_value(json!({
        "kind":"note", "key":"manual", "text":"Собственная заметка"
    }))?);
    let planned = db.save_calendar(&input)?.card;
    assert_eq!(planned.sources, ["permitted"]);
    let mut change = edit(&input, &planned.key, planned.timing.revision);
    change.card.entries.clear();
    change.card.linked_key = Some(planned.key.clone());
    change.card.context = Some("empty".into());
    assert!(db.save_calendar(&change).is_err());
    assert_eq!(
        db.calendar_detail(&planned.key)?.card.sources,
        ["permitted"]
    );
    change.card.linked_key = Some(another.clone());
    let replaced = db.save_calendar(&change)?.card;
    assert_eq!(replaced.linked_key.as_deref(), Some(another.as_str()));
    assert!(db.calendar_detail(&previous)?.related.is_empty());
    assert_eq!(db.calendar_detail(&another)?.related[0].key, planned.key);
    assert_eq!(replaced.context_key.as_deref(), Some("empty"));
    assert!(replaced.sources.is_empty() && replaced.goal.is_empty());
    assert_eq!(replaced.entries.len(), 1);
    assert_eq!(replaced.entries[0].quote, "Собственная заметка");
    db.activate(&planned.key, replaced.timing.revision, ZONE)?;
    assert!(
        db.search(&planned.key, Search::Exact("permitted"))?
            .is_empty()
    );
    Ok(())
}

#[test]
fn direct_chat_changes_revoke_stale_edits_and_retain_own_preparation() -> Result<()> {
    let mut db = KnowledgeBase::open(":memory:", "test")?;
    let previous = db.create_meeting("Первая", None)?;
    let mut draft = quick(60, CreateIntent::Chat);
    draft.card.linked_key = Some(previous.clone());
    draft.card.preparation.goal = "Собственные цели".into();
    let key = db.create_quick(&draft)?;
    let initial = db.open_meeting(&key)?;
    let group = db.create_group("Тест")?;
    db.move_meeting(&key, Some(&group))?;
    let moved = db.open_meeting(&key)?;
    assert!(moved.timing.revision > initial.timing.revision);
    db.delete_group(&group)?;
    let no_group = db.open_meeting(&key)?;
    assert!(no_group.group_key.is_none());
    assert!(no_group.timing.revision > moved.timing.revision);
    db.delete_meeting(&previous)?;
    let unlinked = db.open_meeting(&key)?;
    assert!(unlinked.timing.revision > no_group.timing.revision && unlinked.linked_key.is_none());
    assert_eq!(unlinked.preparation.goal, "Собственные цели");
    db.seed_context("extra", "Набор", &[source("violet")])?;
    db.save_meeting(&key, &[], &["violet"])?;
    let source_added = db.open_meeting(&key)?;
    assert!(source_added.timing.revision > unlinked.timing.revision);
    let mut input = edit(&plan(61), &key, source_added.timing.revision);
    input.card.preparation = unlinked.preparation;
    input.card.entries.push(serde_json::from_value(
        json!({"kind":"note","text":"Обнаружено","key":"q","anchorSource":"violet"}),
    )?);
    let note = db.save_calendar(&input)?.card;
    assert!(note.timing.revision > source_added.timing.revision);
    let mut next = plan(62);
    next.card.preparation.agenda = "Обнаружено".into();
    assert!(db.check_paste(None, "Обнаружено")?.is_some());
    assert!(db.save_calendar(&next).is_err());
    db.set_access("violet", false)?;
    assert!(db.save_calendar(&next).is_err());
    assert!(db.calendar_detail(&key)?.card.entries.is_empty());
    input.expected_revision = Some(note.timing.revision);
    input.card.entries[0].anchor_source = None;
    input.card.name = "Не сохранять".into();
    assert!(db.save_calendar(&input).is_err());
    assert_eq!(db.open_meeting(&key)?.name, note.name);
    Ok(())
}

#[test]
fn new_note_can_repeat_its_own_agenda_but_never_the_call_invitation() -> Result<()> {
    let db = KnowledgeBase::open(":memory:", "test")?;
    let mut input = plan(69);
    let text = "Проверить договор";
    input.card.preparation.agenda = text.into();
    let call = "https://call.example.test/meeting/2026";
    input.card.call_url = Some(call.into());
    input.card.entries.push(serde_json::from_value(
        json!({"kind":"note","key":"one","text":call,"confirmedIndependent":true}),
    )?);
    assert!(db.save_calendar(&input).is_err());
    input.card.entries[0].text = text.into();
    input.card.entries[0].confirmed_independent = None;
    let saved = db.save_calendar(&input)?.card;
    assert_eq!(saved.preparation.agenda, text);
    assert_eq!(saved.entries[0].quote, text);
    Ok(())
}

#[test]
fn rejected_inputs_do_not_save_partial_data_or_leak_sensitive_values() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("private.sqlite3");
    let db = KnowledgeBase::open(&path, "test")?;
    let mut original = plan(70);
    original.card.call_url = Some("https://call.example.org/j/7?pwd=local".into());
    for bad in [
        "https://user@domain.test",
        "file:///local",
        "javascript:alert(1)",
        "https://x.test/a%0Db",
        "https://x.test\n/a",
        "https:/host",
        "https://@host/",
    ] {
        assert!(web_link(bad).is_err(), "{bad}");
    }
    for bad in [
        "token=private",
        "Bearer private",
        "https://domain.test/path?%74oken=private",
        "https://call.example.org/j/8?pwd=private",
        "https://call.example.org/j/8?%70Wd=private",
        "https://domain.test/%2570assword=private",
        "https://domain.test/path?sid=secret-private",
        "https://user:private@domain.test/",
    ] {
        let mut input = original.clone();
        input.card.preparation.description = bad.into();
        assert!(
            !db.save_calendar(&input)
                .unwrap_err()
                .to_string()
                .contains("private")
        );
        input.card.preparation.description.clear();
        input.card.preparation.links = vec![bad.into()];
        assert!(db.save_calendar(&input).is_err());
    }
    let mut illegal = serde_json::to_value(&original)?;
    illegal["origin"] = json!(-123);
    assert!(serde_json::from_value::<CalendarInput>(illegal).is_err());
    let mut input = original.clone();
    input.card.preparation.goal = "ы".repeat(16385);
    assert!(db.save_calendar(&input).is_err());
    for name in [" ".into(), "я".repeat(151)] {
        input = original.clone();
        input.card.name = name;
        assert!(db.save_calendar(&input).is_err());
    }
    input = original.clone();
    input.card.entries.push(serde_json::from_value(
        json!({"kind":"note","key":"one","text":"Текст"}),
    )?);
    input.card.entries.push(serde_json::from_value(
        json!({"kind":"note","key":"two","text":"Ещё","origin":654}),
    )?);
    assert!(db.save_calendar(&input).is_err());
    assert!(db.upcoming()?.is_empty());
    let raw = Connection::open(&path)?;
    assert_eq!(
        raw.query_one("SELECT count(*) FROM fragments", [], |r| r.get::<_, i64>(0))?,
        0
    );
    let mut quick = quick(71, CreateIntent::Chat);
    quick.card.preparation.goal = "Приватная формулировка важного решения".into();
    let key = db.create_quick(&quick)?;
    let mut copy = original.clone();
    copy.card.preparation.agenda = quick.card.preparation.goal.clone();
    assert!(db.save_calendar(&copy).is_err());
    copy.card.confirmed_values = vec![copy.card.preparation.agenda.clone()];
    let saved = db.save_calendar(&copy)?.card;
    assert_eq!(
        db.meeting_link(&saved.key, saved.timing.revision, None)?,
        "https://call.example.org/j/7?pwd=local"
    );
    let turn = db.begin_turn(&key, "Вопрос", None)?;
    raw.execute("UPDATE meetings SET preparation=json_set(preparation,'$.agenda','password=private') WHERE key=?1",[&key])?;
    assert!(db.validate_preparation(&key).is_err());
    assert!(db.context_for_turn(&key, turn).is_err());
    Ok(())
}

fn legacy(path: &std::path::Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    for script in [
        include_str!("../src/knowledge/schema.sql"),
        include_str!("../src/knowledge/chat.sql"),
        include_str!("../src/knowledge/chat_access.sql"),
        include_str!("../src/knowledge/linked.sql"),
        include_str!("../src/knowledge/work.sql"),
        include_str!("../src/knowledge/recordings.sql"),
        include_str!("../src/knowledge/settings.sql"),
    ] {
        db.execute_batch(script)?;
    }
    db.execute_batch(
        "INSERT INTO meeting_groups(workspace,key,name) VALUES('test','g','Группа');
         INSERT INTO meetings(workspace,key,name,goal,group_id,linked_id)
            VALUES('test','a','Первая','',1,NULL),('test','b','Вторая','',1,1);
         INSERT INTO recording_archives VALUES('session',x'01','test',2);
         INSERT INTO recording_files VALUES('session','system.txt',x'02');
         INSERT INTO fragments(meeting_id,kind,key,quote) VALUES(2,'note','n','Бирюза');
         INSERT INTO chat_messages(meeting_id,role,body,status) VALUES(2,'user','Что увидели?','completed');")?;
    Ok(db)
}

#[test]
fn sqlite_backup_contains_the_previous_committed_state_including_wal() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("v5.sqlite3");
    let old = legacy(&path)?;
    old.execute_batch(
        "PRAGMA journal_mode=WAL; UPDATE meetings SET name='Уточнение' WHERE key='b';",
    )?;
    for _ in 0..2 {
        let db = KnowledgeBase::open(&path, "test")?;
        assert_eq!(db.undated(0, 10)?.len(), 2);
        let second = db.open_meeting("b")?;
        assert_eq!(second.timing.phase, Phase::Chat);
        assert_eq!(second.timing.started_ms, None);
        assert_eq!(second.timing.plan_start_ms, None);
        assert_eq!(second.name, "Уточнение");
        assert_eq!(second.group_key.as_deref(), Some("g"));
        assert_eq!(second.linked_key.as_deref(), Some("a"));
        assert!(db.unfinished(0, 10)?.is_empty());
        assert_eq!(db.messages("b")?[0].text, "Что увидели?");
        assert_eq!(db.search("b", Search::Text("Бирюза"))?.len(), 1);
        assert_eq!(db.meeting_recordings("b", None)?[0].files[0].1, [2]);
        assert!(!old.prepare("PRAGMA foreign_key_check")?.exists([])?);
    }
    drop(old);
    let copies: Vec<_> = std::fs::read_dir(dir.path())?
        .filter_map(|f| f.ok())
        .filter(|f| {
            f.file_name()
                .to_string_lossy()
                .starts_with("knowledge-before-v6-")
        })
        .collect();
    assert_eq!(copies.len(), 1);
    let copy = copies[0].path();
    let restored = Connection::open(&copy)?;
    assert_eq!(
        restored.query_one("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
        5
    );
    assert_eq!(
        restored.query_one("SELECT name FROM meetings WHERE key='b'", [], |r| r
            .get::<_, String>(0))?,
        "Уточнение"
    );
    drop(restored);
    let reopened = KnowledgeBase::open(&copy, "test")?;
    assert_eq!(reopened.meeting_recordings("b", None)?.len(), 1);
    assert_eq!(reopened.undated(0, 10)?.len(), 2);
    Ok(())
}

#[test]
fn interrupted_upgrade_rolls_back_and_future_schema_is_untouched() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("stopped.sqlite3");
    let old = legacy(&path)?;
    old.execute_batch("CREATE TABLE retired_create_ids(dummy);")?;
    assert!(KnowledgeBase::open(&path, "test").is_err());
    assert_eq!(
        old.query_one("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
        5
    );
    assert!(
        !old.prepare("SELECT * FROM pragma_table_info('meetings') WHERE name='phase'")?
            .exists([])?
    );
    assert!(
        !old.prepare("SELECT * FROM sqlite_schema WHERE name='meeting_chats'")?
            .exists([])?
    );
    assert_eq!(
        old.query_one("SELECT count(*) FROM meetings", [], |r| r.get::<_, i64>(0))?,
        2
    );
    old.execute_batch("PRAGMA user_version=7;")?;
    drop(old);
    let before = std::fs::read(&path)?;
    assert!(KnowledgeBase::open(&path, "test").is_err());
    assert_eq!(before, std::fs::read(&path)?);
    Ok(())
}

#[test]
fn two_connections_replay_one_creation_and_only_one_concurrent_edit_wins() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("race.sqlite3");
    let a = KnowledgeBase::open(&path, "test")?;
    let b = KnowledgeBase::open(&path, "test")?;
    let barrier = std::sync::Barrier::new(2);
    let worker = |db: KnowledgeBase, color| -> Result<(String, i64, bool)> {
        let input = plan(80);
        barrier.wait();
        let card = db.save_calendar(&input)?.card;
        barrier.wait();
        let started = db.activate(&card.key, card.timing.revision, ZONE)?;
        let mut change = edit(&input, &card.key, started.timing.revision);
        change.card.color = color;
        barrier.wait();
        Ok((
            card.key,
            started.timing.started_ms.unwrap(),
            db.save_calendar(&change).is_ok(),
        ))
    };
    let (a, b) = std::thread::scope(|scope| {
        let a = scope.spawn(|| worker(a, meetyai::knowledge::Color::Rose));
        let b = scope.spawn(|| worker(b, meetyai::knowledge::Color::Blue));
        (a.join().unwrap().unwrap(), b.join().unwrap().unwrap())
    });
    assert_eq!(a.0, b.0);
    assert_eq!(a.1, b.1);
    assert_ne!(a.2, b.2);
    let db = KnowledgeBase::open(&path, "test")?;
    assert_eq!(db.unfinished(0, 10)?.len(), 1);
    Ok(())
}

#[test]
fn dense_month_reads_five_hundred_summaries_out_of_ten_thousand() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("dense.sqlite3");
    let db = KnowledgeBase::open(&path, "test")?;
    let raw = Connection::open(&path)?;
    let month = instant("2030-01-01T00:00:00+05:00");
    let week = month + 35 * DAY;
    raw.execute(
        "WITH RECURSIVE numbers(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM numbers WHERE n<9999),
            slots(n,ms) AS (SELECT n,CASE WHEN n<500 THEN ?1+(n/20)*86400000
                WHEN n<507 THEN ?2+(n-500)*86400000 ELSE ?2+86400000*n END FROM numbers)
         INSERT INTO meetings(workspace,key,name,goal,phase,placement,plan_start_ms,plan_end_ms,zone,call_url)
            SELECT 'test',lower(hex(randomblob(16))),'Встреча '||n,'','planned','timed',ms,ms+3600000,?3,
            'https://example.test/invitation' FROM slots",(month,week,ZONE))?;
    let indexes=raw.prepare("EXPLAIN QUERY PLAN SELECT key,name FROM meetings WHERE workspace=?1 AND plan_start_ms<?3 AND plan_end_ms>?2
            UNION ALL SELECT key,name FROM meetings WHERE workspace=?1 AND placement='timed' AND plan_start_ms IS NULL
            AND started_ms<?3 AND (finished_ms>?2 OR (finished_ms IS NULL AND started_ms>=?2))")?
        .query_map(("test",month,month+31*DAY),|r|r.get::<_,String>(3))?
        .collect::<rusqlite::Result<Vec<_>>>()?.join(" ");
    assert!(
        indexes.contains("meeting_plans") && indexes.contains("meeting_facts"),
        "{indexes}"
    );
    assert_eq!(db.calendar_range(month, month + HOUR)?.len(), 20);
    for (label, start, end, expected) in [
        ("week", week, week + 7 * DAY, 7),
        ("month", month, month + 31 * DAY, 500),
    ] {
        let items = db.calendar_range(start, end)?;
        assert_eq!(items.len(), expected);
        let json = serde_json::to_string(&items)?;
        assert!(!json.contains("invitation") && !json.contains("entries"));
        let mut times = Vec::new();
        for _ in 0..21 {
            let began = Instant::now();
            let rows = db.calendar_range(start, end)?;
            times.push(began.elapsed());
            assert_eq!(rows.len(), expected);
        }
        times.sort();
        eprintln!(
            "calendar_range {label}: {expected} rows, {} bytes, median {:?} (21 samples)",
            json.len(),
            times[10]
        );
    }
    Ok(())
}
