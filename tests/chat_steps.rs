use meetyai::knowledge::{KnowledgeBase, WorkStep};

#[test]
fn calls_are_local_to_the_attempt_and_recovery_marks_unfinished_calls() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("calls.db");
    let mut db = KnowledgeBase::open(&path, "work").unwrap();
    let key = db.create_meeting("Встреча", None).unwrap();
    let other = db.create_meeting("Другая", None).unwrap();
    let answer = db.begin_turn(&key, "Доступные действия", None).unwrap();
    let mut step = WorkStep::search(2, 3);
    assert!(db.write_step(&other, answer, &mut step).is_err());
    db.write_step(&key, answer, &mut step).unwrap();
    assert!(step.id > 0);
    drop(db);
    let db = KnowledgeBase::open(&path, "work").unwrap();
    db.recover_interrupted().unwrap();
    let message = db.messages(&key).unwrap().pop().unwrap();
    assert_eq!(message.steps[0].status, "interrupted");
    assert_eq!(message.steps[0].tool, "search_knowledge");
    assert!(db.messages(&other).unwrap().is_empty());
    db.retry_turn(&key, answer).unwrap();
    assert!(db.messages(&key).unwrap().pop().unwrap().steps.is_empty());
    assert!(db.write_step(&key, answer, &mut step).is_err());
}
