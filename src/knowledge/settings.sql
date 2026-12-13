CREATE TABLE workspace_settings (
    workspace TEXT PRIMARY KEY,
    revision INTEGER NOT NULL CHECK(revision>0),
    config TEXT NOT NULL CHECK(json_valid(config))
);
CREATE TABLE enabled_tools (
    workspace TEXT NOT NULL REFERENCES workspace_settings(workspace) ON DELETE CASCADE,
    server_key TEXT NOT NULL,
    version TEXT NOT NULL,
    tool TEXT NOT NULL,
    active INTEGER NOT NULL CHECK(active IN (0,1)),
    PRIMARY KEY(workspace,server_key,version,tool)
);
CREATE TABLE message_tools (
    message_id INTEGER NOT NULL REFERENCES chat_messages ON DELETE CASCADE,
    server_key TEXT NOT NULL,
    version TEXT NOT NULL,
    tool TEXT NOT NULL,
    PRIMARY KEY(message_id,server_key,version,tool)
);
ALTER TABLE meetings ADD COLUMN legacy_mixed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE chat_messages ADD COLUMN local_context INTEGER NOT NULL DEFAULT 0;
ALTER TABLE chat_messages ADD COLUMN attempt TEXT CHECK(attempt IS NULL OR json_valid(attempt));

UPDATE meetings SET legacy_mixed=1 WHERE linked_id IS NOT NULL;
UPDATE chat_messages SET local_context=1 WHERE role='assistant' AND (
    meeting_id IN (SELECT id FROM meetings WHERE trim(goal)<>'')
    OR id IN (SELECT assistant_id FROM chat_evidence WHERE kind='prepared')
);
UPDATE chat_messages AS u SET local_context=1
WHERE u.role='user' AND u.mode<>'independent' AND u.speech_time_ms IS NULL
AND (SELECT a.local_context FROM chat_messages a
     WHERE a.meeting_id=u.meeting_id AND a.id<u.id AND a.role='assistant'
     ORDER BY a.id DESC LIMIT 1)=1;

WITH RECURSIVE hidden(id) AS (
    SELECT assistant_id FROM chat_evidence WHERE kind='mcp'
    UNION
    SELECT m.id FROM chat_messages m JOIN meetings c ON c.id=m.meeting_id
    WHERE m.local_context AND c.legacy_mixed
    UNION
    SELECT e.assistant_id FROM chat_evidence e JOIN chat_messages m ON m.id=-e.fragment_id
    WHERE e.kind='message' AND m.local_context
    UNION
    SELECT d.message_id FROM hidden h JOIN chat_evidence e ON e.assistant_id=h.id
    JOIN chat_dependencies d ON d.evidence_id=e.id
    UNION
    SELECT m.id FROM hidden h JOIN chat_messages m ON m.origin=-h.id
    UNION
    SELECT m.id FROM hidden h JOIN chat_evidence e ON e.assistant_id=h.id
    JOIN chat_messages m ON m.origin=e.id
    UNION
    SELECT n.id FROM hidden h JOIN chat_messages p ON p.id=h.id
    JOIN chat_messages n ON n.id=(
        SELECT min(id) FROM chat_messages WHERE meeting_id=p.meeting_id AND id>p.id
    )
    WHERE (p.role='user' AND n.role='assistant') OR (p.role='assistant' AND n.role='user'
        AND n.speech_time_ms IS NULL AND (n.mode='continuation' OR
            (n.mode='legacy' AND EXISTS(SELECT 1 FROM chat_evidence e WHERE e.assistant_id=p.id AND e.kind='mcp'))))
)
UPDATE chat_messages SET withdrawn=1 WHERE id IN (SELECT id FROM hidden);

DROP VIEW permitted_fragments;
DROP VIEW available_transfers;
DROP VIEW readable_messages;
DROP VIEW readable_evidence;
DROP VIEW original_messages;
DROP VIEW transfers;

CREATE VIEW original_messages AS
SELECT r.id AS scope_id,m.id,m.meeting_id,m.body,m.speech_time_ms,o.key AS meeting_key,o.name AS meeting_name
FROM meetings r JOIN meetings o ON o.workspace=r.workspace AND o.id IN (r.id,r.linked_id)
JOIN chat_messages m ON m.meeting_id=o.id
WHERE m.status='completed' AND m.body<>'' AND m.withdrawn=0 AND m.local_context=0
AND NOT EXISTS (SELECT 1 FROM message_tools t WHERE t.message_id=m.id)
AND NOT EXISTS (
    SELECT 1 FROM chat_dependencies d
    LEFT JOIN fragment_evidence e ON e.id=d.evidence_id
    LEFT JOIN fragments f ON f.id=e.fragment_id
    WHERE d.message_id=m.id AND (
        e.id IS NULL OR e.kind IN ('mcp','prepared') OR f.origin IS NOT NULL
        OR (e.owner_id IS NOT NULL AND e.owner_id<>o.id)
        OR (coalesce(f.source_id,f.anchor_source) IS NOT NULL AND NOT EXISTS (
            SELECT 1 FROM visible_sources
            WHERE scope_id=r.id AND source_id=coalesce(f.source_id,f.anchor_source)
        ))
    )
);

CREATE VIEW transfers AS
SELECT e.id AS origin,a.id AS message_id,a.meeting_id,coalesce(e.owner_id,a.meeting_id) AS owner_id,e.quote AS body
FROM chat_evidence e JOIN chat_messages a ON a.id=e.assistant_id
WHERE e.owner_id<>a.meeting_id OR e.kind IN ('mcp','prepared')
UNION ALL
SELECT -a.id,a.id,a.meeting_id,e.owner_id,a.body
FROM chat_messages a JOIN chat_dependencies d ON d.message_id=a.id
JOIN chat_evidence e ON e.id=d.evidence_id
WHERE e.owner_id<>a.meeting_id
UNION ALL
SELECT -m.id,m.id,m.meeting_id,m.meeting_id,m.body FROM chat_messages m
WHERE m.local_context OR EXISTS (SELECT 1 FROM message_tools t WHERE t.message_id=m.id);

CREATE TRIGGER preserve_restrictions BEFORE DELETE ON chat_messages
WHEN old.role='assistant' AND old.withdrawn BEGIN
    DELETE FROM fragments WHERE origin=-old.id OR origin IN
        (SELECT id FROM chat_evidence WHERE assistant_id=old.id);
    UPDATE chat_messages SET origin=NULL,excerpt=NULL WHERE origin=-old.id OR origin IN
        (SELECT id FROM chat_evidence WHERE assistant_id=old.id);
    UPDATE chat_messages SET withdrawn=1 WHERE id IN (
        SELECT d.message_id FROM chat_dependencies d JOIN chat_evidence e ON e.id=d.evidence_id
        WHERE e.assistant_id=old.id
    );
END;

PRAGMA user_version = 5;
