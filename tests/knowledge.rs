use std::path::{Path, PathBuf};

use meetyai::knowledge::{
    EntryKind, Hit, KnowledgeBase, MeetingEntry, ProjectContext, Search, SourceFragment,
    SourceImport,
};
use tempfile::tempdir;
use url::Url;

const ISSUE: &str = "DEMO-42";
const MR: &str = "demo/service!17";
const CALL: &str = "meeting-demo";
const PROBE: &str = "demo-probe";
const ISSUE_QUOTE: &str = "Перенос миграции. Выкладку отложили до проверки миграции.";
const MR_QUOTE: &str = "demo/service!17 исправляет дубли миграции. Статус MR — merged.";
const CALL_QUOTE: &str = "На тестовом стенде миграция создавала дубли.";
const PROBE_QUOTE: &str = "Метка памятки сверки — сапфир.";
const DATE: &str = "2026-12-12T05:00:00Z";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/knowledge")
        .join(name)
}

fn document(key: &str, name: &str) -> SourceImport {
    let path = fixture(name);
    let quote = std::fs::read_to_string(&path).unwrap();
    SourceImport {
        key: key.into(),
        revision: 1,
        recorded_at: DATE.into(),
        fragments: vec![SourceFragment {
            key: "body".into(),
            text: quote.trim_end().into(),
            link: Some(Url::from_file_path(path).unwrap().into()),
            time_ms: None,
        }],
        related: vec![],
    }
}

fn context(sources: &[&str]) -> ProjectContext {
    ProjectContext {
        name: "Проверка миграции".into(),
        goal: String::new(),
        text: "Повестка созвона — контроль сроков".into(),
        sources: sources.iter().map(|key| key.to_string()).collect(),
    }
}

fn demo_db(path: &Path) -> KnowledgeBase {
    let mut db = KnowledgeBase::open(path, "demo").unwrap();
    for key in [ISSUE, MR, CALL, PROBE] {
        db.set_access(key, true).unwrap();
    }
    let mut mr = document(MR, "mr-17.txt");
    mr.related.push(ISSUE.into());
    db.import(&document(ISSUE, "demo-42.txt")).unwrap();
    db.import(&mr).unwrap();
    db.import(&document(PROBE, "demo-probe.txt")).unwrap();
    db.import_json(std::fs::File::open(fixture("meeting-demo.json")).unwrap())
        .unwrap();
    db.save_context("migration", &context(&[ISSUE])).unwrap();
    db.start_meeting("a", Some("migration")).unwrap();
    db.start_meeting("auto", None).unwrap();
    db
}

fn single_hit(hits: Vec<Hit>) -> Hit {
    assert_eq!(hits.len(), 1);
    hits.into_iter().next().unwrap()
}

fn entry(kind: EntryKind, key: &str, text: &str) -> MeetingEntry {
    MeetingEntry {
        kind,
        key: key.into(),
        text: text.into(),
        anchor_source: None,
        time_ms: None,
    }
}

#[test]
fn exact_keys_full_text_and_relations_return_evidence_in_scope() {
    let dir = tempdir().unwrap();
    let db = demo_db(&dir.path().join("knowledge.sqlite"));
    let issue = single_hit(db.search("a", Search::Exact(ISSUE)).unwrap());
    assert_eq!(issue.source_key.as_deref(), Some(ISSUE));
    assert_eq!(issue.quote, ISSUE_QUOTE);
    assert_eq!(
        Url::parse(&issue.link.unwrap())
            .unwrap()
            .to_file_path()
            .unwrap(),
        fixture("demo-42.txt")
    );
    assert_eq!(issue.revision, Some(1));
    assert_eq!(issue.recorded_at.as_deref(), Some(DATE));
    let by_text = single_hit(db.search("a", Search::Text("перенос миграции")).unwrap());
    assert_eq!(by_text.id, issue.id);
    let mr = single_hit(db.search("auto", Search::Exact(MR)).unwrap());
    assert_eq!(mr.quote, MR_QUOTE);
    assert_eq!(single_hit(db.related("auto", mr.id).unwrap()).id, issue.id);
    assert!(db.related("a", mr.id).unwrap().is_empty());
    assert!(db.by_id("a", mr.id).unwrap().is_none());
    assert!(db.search("a", Search::Text("сапфир")).unwrap().is_empty());
    assert_eq!(
        single_hit(db.search("auto", Search::Text("сапфир")).unwrap()).quote,
        PROBE_QUOTE
    );
    assert!(
        db.search("auto", Search::Text("продакшен"))
            .unwrap()
            .is_empty()
    );
    assert!(
        db.search("auto", Search::Exact("DEMO-4"))
            .unwrap()
            .is_empty()
    );

    let turn = single_hit(db.search("auto", Search::Text("тестовом стенде")).unwrap());
    assert_eq!(turn.source_key.as_deref(), Some(CALL));
    assert_eq!(turn.quote, CALL_QUOTE);
    assert_eq!(turn.time_ms, Some(265_000));
    assert_eq!(
        single_hit(db.related("auto", turn.id).unwrap()).id,
        issue.id
    );
    let seconds = turn.time_ms.unwrap() / 1000;
    println!(
        "«{}» — {}, {:02}:{:02}",
        turn.quote,
        turn.source_key.unwrap(),
        seconds / 60,
        seconds % 60
    );
}

#[test]
fn importing_a_revision_replaces_stale_evidence_and_preserves_stable_fragment_ids() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("knowledge.sqlite");
    let mut db = demo_db(&path);
    let issue = document(ISSUE, "demo-42.txt");
    let original = single_hit(db.search("a", Search::Exact(ISSUE)).unwrap());
    db.import(&issue).unwrap();
    assert_eq!(
        single_hit(db.search("a", Search::Exact(ISSUE)).unwrap()).id,
        original.id
    );
    assert_eq!(
        single_hit(db.search("a", Search::Text("отложили")).unwrap()).id,
        original.id
    );

    let mut update = document(ISSUE, "demo-42-r2.txt");
    update.revision = 2;
    db.import(&update).unwrap();
    assert!(db.import(&issue).is_err());
    let current = single_hit(db.search("a", Search::Text("пятницу")).unwrap());
    assert_eq!(current.id, original.id);
    assert_eq!(current.revision, Some(2));
    assert_eq!(
        Url::parse(&current.link.unwrap())
            .unwrap()
            .to_file_path()
            .unwrap(),
        fixture("demo-42-r2.txt")
    );
    for meeting in ["a", "auto"] {
        assert!(
            db.search(meeting, Search::Text("перенос миграции"))
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            db.by_id(meeting, original.id).unwrap().unwrap().quote,
            update.fragments[0].text
        );
    }
    db.delete_source(ISSUE).unwrap();
    let mr = single_hit(db.search("auto", Search::Exact(MR)).unwrap());
    assert!(db.related("auto", mr.id).unwrap().is_empty());
    assert!(db.by_id("auto", original.id).unwrap().is_none());
    assert!(db.search("a", Search::Text("пятницу")).unwrap().is_empty());
    drop(db);
    assert!(
        std::fs::read(path)
            .unwrap()
            .starts_with(b"SQLite format 3\0")
    );
}

#[test]
fn replaced_snapshots_remove_missing_fragments_and_edges_and_bad_imports_are_atomic() {
    let dir = tempdir().unwrap();
    let mut db = demo_db(&dir.path().join("knowledge.sqlite"));
    let old = single_hit(db.search("auto", Search::Exact(MR)).unwrap());
    let mut snapshot = document(MR, "mr-17.txt");
    snapshot.revision = 2;
    snapshot.fragments[0].key = "updated-body".into();
    db.import(&snapshot).unwrap();
    let current = single_hit(db.search("auto", Search::Text("merged")).unwrap());
    assert!(db.by_id("auto", old.id).unwrap().is_none());
    assert!(db.related("auto", current.id).unwrap().is_empty());

    snapshot.revision = 3;
    snapshot.fragments[0].text = "Неполный импорт".into();
    snapshot.fragments.push(SourceFragment {
        key: "missing-locator".into(),
        text: "Нет ссылки или таймкода".into(),
        link: None,
        time_ms: None,
    });
    assert!(db.import(&snapshot).is_err());
    assert!(
        db.search("auto", Search::Text("неполный"))
            .unwrap()
            .is_empty()
    );
    let previous = single_hit(db.search("auto", Search::Exact(MR)).unwrap());
    assert_eq!(previous.id, current.id);
    assert_eq!(previous.quote, MR_QUOTE);
    assert_eq!(previous.revision, Some(2));
}

#[test]
fn current_access_applies_to_exact_fts_id_both_relation_ends_and_saved_cards() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("knowledge.sqlite");
    let mut db = demo_db(&path);
    let mut note = entry(EntryKind::Note, "private", "Записал пометку аквамарин");
    note.anchor_source = Some(ISSUE.into());
    db.save_meeting("a", &[note], &[MR]).unwrap();
    let issue = single_hit(db.search("a", Search::Exact(ISSUE)).unwrap());
    let mr = single_hit(db.search("a", Search::Exact(MR)).unwrap());
    let note = single_hit(db.search("a", Search::Text("аквамарин")).unwrap());
    assert_eq!(note.anchor_source.as_deref(), Some(ISSUE));
    assert_eq!(single_hit(db.related("a", mr.id).unwrap()).id, issue.id);

    let mut admin = KnowledgeBase::open(&path, "demo").unwrap();
    admin.set_access(ISSUE, false).unwrap();
    assert!(db.import(&document(ISSUE, "demo-42.txt")).is_err());
    for meeting in ["a", "auto"] {
        assert!(db.search(meeting, Search::Exact(ISSUE)).unwrap().is_empty());
        assert!(
            db.search(meeting, Search::Text("отложили"))
                .unwrap()
                .is_empty()
        );
        assert!(db.by_id(meeting, issue.id).unwrap().is_none());
        assert!(db.related(meeting, mr.id).unwrap().is_empty());
    }
    assert!(db.by_id("a", note.id).unwrap().is_none());
    assert!(
        db.search("a", Search::Text("аквамарин"))
            .unwrap()
            .is_empty()
    );
    let card = db.open_meeting("a").unwrap();
    assert!(!card.sources.iter().any(|s| s == ISSUE));
    assert!(!card.entries.iter().any(|e| e.id == note.id));
    assert!(db.open_context("migration").unwrap().sources.is_empty());
    let detached = entry(EntryKind::Note, "private", "Исправленная заметка");
    assert!(db.save_meeting("a", &[detached], &[]).is_err());
    assert!(db.by_id("a", note.id).unwrap().is_none());

    admin.set_access(ISSUE, true).unwrap();
    assert_eq!(db.by_id("a", note.id).unwrap().unwrap().quote, note.quote);
    assert_eq!(db.open_context("migration").unwrap(), context(&[ISSUE]));
    admin.set_access(MR, false).unwrap();
    for meeting in ["a", "auto"] {
        assert!(db.related(meeting, mr.id).unwrap().is_empty());
        assert_eq!(
            db.by_id(meeting, issue.id).unwrap().unwrap().quote,
            ISSUE_QUOTE
        );
    }
}

#[test]
fn reopening_and_amending_two_cards_preserves_their_own_notes_and_shared_context() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("knowledge.sqlite");
    let mut db = demo_db(&path);
    let mut window = entry(EntryKind::Note, "window", "Окно проверки — в 15:40");
    window.time_ms = Some(66_000);
    db.save_meeting(
        "a",
        &[
            window,
            entry(EntryKind::Note, "badge", "Цвет бейджа — янтарный"),
            entry(EntryKind::Text, "room", "Комната сверки — Орион"),
        ],
        &[],
    )
    .unwrap();
    db.start_meeting("b", Some("migration")).unwrap();
    db.save_meeting(
        "b",
        &[entry(
            EntryKind::Note,
            "window",
            "Окно перенесли на понедельник",
        )],
        &[],
    )
    .unwrap();
    drop(db);

    let mut db = KnowledgeBase::open(&path, "demo").unwrap();
    let card_a = db.open_meeting("a").unwrap();
    let card_b = db.open_meeting("b").unwrap();
    assert_eq!(card_a.name, "Проверка миграции");
    assert!(card_a.goal.is_empty());
    assert_eq!(card_a.context_key, card_b.context_key);
    assert_eq!(card_a.context_key.as_deref(), Some("migration"));
    assert_eq!(card_a.sources, vec![ISSUE]);
    assert_eq!(card_b.sources, vec![ISSUE]);
    let first = single_hit(db.search("a", Search::Text("окно проверки")).unwrap());
    assert_eq!(first.kind, "note");
    assert_eq!(first.meeting_key.as_deref(), Some("a"));
    assert_eq!(first.time_ms, Some(66_000));
    assert_eq!(first.quote, "Окно проверки — в 15:40");
    let room = single_hit(db.search("a", Search::Text("Орион")).unwrap());
    assert_eq!(room.kind, "text");
    assert!(card_a.entries.iter().any(|e| e.id == room.id));
    assert!(!card_b.entries.iter().any(|e| e.id == first.id));
    assert_eq!(
        single_hit(db.search("b", Search::Text("понедельник")).unwrap())
            .meeting_key
            .as_deref(),
        Some("b")
    );
    assert!(
        db.search("a", Search::Text("понедельник"))
            .unwrap()
            .is_empty()
    );

    db.save_meeting(
        "a",
        &[
            entry(EntryKind::Note, "window", "Окно проверки — в 16:10"),
            entry(EntryKind::Note, "owner", "Ответственный за проверку — Ира"),
        ],
        &[PROBE],
    )
    .unwrap();
    drop(db);

    let db = KnowledgeBase::open(&path, "demo").unwrap();
    assert_eq!(db.open_context("migration").unwrap(), context(&[ISSUE]));
    let updated = single_hit(db.search("a", Search::Text("окно проверки")).unwrap());
    assert_eq!(updated.id, first.id);
    assert_eq!(updated.quote, "Окно проверки — в 16:10");
    assert_eq!(db.search("a", Search::Text("Ира")).unwrap().len(), 1);
    assert_eq!(db.search("a", Search::Text("янтарный")).unwrap().len(), 1);
    assert_eq!(db.search("a", Search::Text("сапфир")).unwrap().len(), 1);
    assert!(db.search("b", Search::Text("сапфир")).unwrap().is_empty());
    for meeting in ["b", "auto"] {
        for marker in ["Орион", "янтарный", "Ира", "окно проверки"] {
            assert!(db.search(meeting, Search::Text(marker)).unwrap().is_empty());
        }
        for id in [first.id, room.id] {
            assert!(db.by_id(meeting, id).unwrap().is_none());
        }
    }
    let restricted = db.open_meeting("b").unwrap();
    assert_eq!(restricted.sources, vec![ISSUE]);
    assert!(
        restricted
            .entries
            .iter()
            .any(|e| e.quote.contains("понедельник"))
    );
    assert!(
        db.open_meeting("a")
            .unwrap()
            .sources
            .iter()
            .any(|s| s == PROBE)
    );
}

#[test]
fn prepared_text_and_sources_are_snapshotted_including_an_empty_selection() {
    let dir = tempdir().unwrap();
    let mut db = demo_db(&dir.path().join("knowledge.sqlite"));
    let mut revised = context(&[MR]);
    revised.text = "Повестка следующей встречи — релиз".into();
    db.save_context("migration", &revised).unwrap();
    db.start_meeting("b", Some("migration")).unwrap();
    let original = single_hit(db.search("a", Search::Text("контроль сроков")).unwrap());
    assert_eq!(original.kind, "prepared");
    assert_eq!(db.search("b", Search::Text("релиз")).unwrap().len(), 1);
    assert!(
        db.search("b", Search::Text("контроль сроков"))
            .unwrap()
            .is_empty()
    );
    assert!(db.by_id("b", original.id).unwrap().is_none());
    assert_eq!(db.open_meeting("a").unwrap().sources, vec![ISSUE]);
    assert_eq!(db.open_meeting("b").unwrap().sources, vec![MR]);
    let mr = single_hit(db.search("b", Search::Exact(MR)).unwrap());
    assert!(db.related("b", mr.id).unwrap().is_empty());

    let mut empty = context(&[]);
    empty.text.clear();
    db.save_context("empty", &empty).unwrap();
    db.start_meeting("empty-card", Some("empty")).unwrap();
    assert!(
        db.search("empty-card", Search::Exact(ISSUE))
            .unwrap()
            .is_empty()
    );
    assert!(db.open_meeting("empty-card").unwrap().entries.is_empty());
}

#[test]
fn seeding_a_context_is_atomic_repeatable_and_respects_existing_access() {
    let dir = tempdir().unwrap();
    let mut db = KnowledgeBase::open(dir.path().join("knowledge.sqlite"), "demo").unwrap();
    db.start_meeting("auto", None).unwrap();
    let name = "Проверка миграции";
    let sources = [document(ISSUE, "demo-42.txt"), document(MR, "mr-17.txt")];

    let mut invalid = document(MR, "mr-17.txt");
    invalid.fragments[0].link = None;
    assert!(
        db.seed_context(
            "migration",
            name,
            &[document(ISSUE, "demo-42.txt"), invalid]
        )
        .is_err()
    );
    assert!(db.open_context("migration").is_err());
    assert!(db.search("auto", Search::Exact(ISSUE)).unwrap().is_empty());
    assert!(db.import(&sources[0]).is_err());

    let duplicates = [
        document(ISSUE, "demo-42.txt"),
        document(ISSUE, "demo-42.txt"),
    ];
    assert!(db.seed_context("migration", name, &duplicates).is_err());
    assert!(db.open_context("migration").is_err());

    db.seed_context("migration", name, &sources).unwrap();
    let seeded = db.open_context("migration").unwrap();
    assert_eq!(seeded.name, name);
    assert_eq!(seeded.sources, vec![ISSUE, MR]);
    db.start_meeting("a", Some("migration")).unwrap();
    let issue = single_hit(db.search("a", Search::Exact(ISSUE)).unwrap());
    let mr = single_hit(db.search("a", Search::Exact(MR)).unwrap());
    db.seed_context("migration", name, &sources).unwrap();
    assert_eq!(
        single_hit(db.search("a", Search::Exact(ISSUE)).unwrap()).id,
        issue.id
    );
    assert_eq!(
        single_hit(db.search("a", Search::Exact(MR)).unwrap()).id,
        mr.id
    );
    assert!(
        db.seed_context("migration", "Чужой контекст", &sources)
            .is_err()
    );
    assert_eq!(db.open_context("migration").unwrap(), seeded);

    db.set_access(MR, false).unwrap();
    let mut newer = document(ISSUE, "demo-42-r2.txt");
    newer.revision = 2;
    assert!(
        db.seed_context("migration", name, &[newer, document(MR, "mr-17.txt")])
            .is_err()
    );
    assert_eq!(db.open_context("migration").unwrap().sources, vec![ISSUE]);
    assert_eq!(db.by_id("a", issue.id).unwrap().unwrap().revision, Some(1));
    assert!(db.by_id("auto", mr.id).unwrap().is_none());
    assert!(db.import(&sources[1]).is_err());
}

#[test]
fn workspace_boundary_holds_for_colliding_keys_and_relations() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("knowledge.sqlite");
    let demo = demo_db(&path);
    let demo_issue = single_hit(demo.search("auto", Search::Exact(ISSUE)).unwrap());
    let demo_mr = single_hit(demo.search("auto", Search::Exact(MR)).unwrap());

    let mut other = KnowledgeBase::open(&path, "other").unwrap();
    other.start_meeting("auto", None).unwrap();
    let mut issue = document(ISSUE, "demo-probe.txt");
    issue.related.push(MR.into());
    assert!(other.import(&issue).is_err());
    other.set_access(ISSUE, true).unwrap();
    other.import(&issue).unwrap();
    let other_issue = single_hit(other.search("auto", Search::Exact(ISSUE)).unwrap());
    assert_ne!(other_issue.id, demo_issue.id);
    assert_eq!(other_issue.quote, PROBE_QUOTE);
    assert!(other.related("auto", other_issue.id).unwrap().is_empty());
    assert!(other.by_id("auto", demo_issue.id).unwrap().is_none());
    assert!(other.related("auto", demo_mr.id).unwrap().is_empty());
    assert!(
        other
            .search("auto", Search::Text("отложили"))
            .unwrap()
            .is_empty()
    );
    assert!(demo.by_id("auto", other_issue.id).unwrap().is_none());
    assert_eq!(
        single_hit(demo.related("auto", demo_mr.id).unwrap()).id,
        demo_issue.id
    );
}
