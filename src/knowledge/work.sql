CREATE TABLE chat_steps (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    assistant_id INTEGER NOT NULL REFERENCES chat_messages ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('tool','summary','event')),
    server TEXT NOT NULL,
    tool TEXT NOT NULL,
    params TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('running','completed','error','interrupted')),
    duration_ms INTEGER,
    detail TEXT NOT NULL
);
CREATE INDEX steps_by_answer ON chat_steps(assistant_id,id);
CREATE TABLE chat_step_evidence (
    step_id INTEGER NOT NULL REFERENCES chat_steps ON DELETE CASCADE,
    evidence_id INTEGER NOT NULL REFERENCES chat_evidence ON DELETE CASCADE,
    PRIMARY KEY(step_id,evidence_id)
);
CREATE TRIGGER end_active_steps AFTER UPDATE OF status ON chat_messages
WHEN old.status='streaming' AND new.status<>'streaming' BEGIN
    UPDATE chat_steps SET status=CASE new.status WHEN 'error' THEN 'error' ELSE 'interrupted' END,
        detail=CASE new.status WHEN 'error' THEN 'Не удалось завершить вызов' ELSE 'Вызов прерван' END
        WHERE assistant_id=new.id AND status='running';
END;
