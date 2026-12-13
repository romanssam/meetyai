ALTER TABLE meetings ADD COLUMN context_name TEXT;
UPDATE meetings SET context_name = name WHERE context_key IS NOT NULL;

CREATE TABLE chat_messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    meeting_id INTEGER NOT NULL REFERENCES meetings ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('user','assistant')),
    body TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL CHECK (status IN ('completed','streaming','error','interrupted')),
    error TEXT,
    speech_time_ms INTEGER,
    speech_end_ms INTEGER,
    speech_source TEXT,
    CHECK (speech_time_ms IS NULL OR speech_time_ms >= 0),
    CHECK (speech_end_ms IS NULL OR speech_end_ms >= speech_time_ms)
);
CREATE INDEX chat_chronology ON chat_messages(meeting_id,id);
CREATE UNIQUE INDEX active_chat_turn ON chat_messages(meeting_id) WHERE status='streaming';

CREATE TABLE chat_evidence (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    assistant_id INTEGER NOT NULL REFERENCES chat_messages ON DELETE CASCADE,
    fragment_id INTEGER NOT NULL,
    anchor_quote TEXT NOT NULL,
    anchor_revision INTEGER,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    quote TEXT NOT NULL,
    link TEXT,
    time_ms INTEGER,
    cited INTEGER NOT NULL DEFAULT 0,
    UNIQUE(assistant_id,fragment_id,kind,quote)
);
CREATE TABLE chat_dependencies (
    message_id INTEGER NOT NULL REFERENCES chat_messages ON DELETE CASCADE,
    evidence_id INTEGER NOT NULL REFERENCES chat_evidence ON DELETE CASCADE,
    PRIMARY KEY (message_id,evidence_id)
);
CREATE VIEW readable_evidence AS
SELECT e.* FROM chat_evidence e JOIN chat_messages a ON e.assistant_id=a.id
JOIN visible_fragments v ON v.scope_id=a.meeting_id AND v.id=e.fragment_id
WHERE v.revision IS e.anchor_revision AND v.quote=e.anchor_quote;

CREATE VIEW readable_messages AS
SELECT m.*, NOT EXISTS (
    SELECT 1 FROM chat_dependencies d WHERE d.message_id=m.id
    AND NOT EXISTS (SELECT 1 FROM readable_evidence e WHERE e.id=d.evidence_id)
) AS readable
FROM chat_messages m;

CREATE TABLE codex_traces (
    id INTEGER PRIMARY KEY,
    assistant_id INTEGER NOT NULL REFERENCES chat_messages ON DELETE CASCADE,
    thread_id TEXT NOT NULL,
    turn_id TEXT NOT NULL,
    call_id TEXT,
    tool TEXT,
    hit_ids TEXT
);
PRAGMA user_version = 2;
