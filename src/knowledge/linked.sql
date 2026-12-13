CREATE TABLE meeting_groups (
    id INTEGER PRIMARY KEY,
    workspace TEXT NOT NULL,
    key TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
    name TEXT NOT NULL CHECK(trim(name) <> ''),
    collapsed INTEGER NOT NULL DEFAULT 0 CHECK(collapsed IN (0,1)),
    UNIQUE (workspace,key)
);
ALTER TABLE meetings ADD COLUMN group_id INTEGER REFERENCES meeting_groups ON DELETE SET NULL;
ALTER TABLE meetings ADD COLUMN linked_id INTEGER REFERENCES meetings ON DELETE SET NULL CHECK(linked_id <> id);
CREATE INDEX meeting_members ON meetings(group_id);
CREATE INDEX meeting_links ON meetings(linked_id);
CREATE VIEW meeting_directory AS
SELECT m.*,g.key AS group_key,o.key AS linked_key,o.name AS linked_name
FROM meetings m
LEFT JOIN meeting_groups g ON g.id=m.group_id AND g.workspace=m.workspace
LEFT JOIN meetings o ON o.id=m.linked_id AND o.workspace=m.workspace;

ALTER TABLE fragments ADD COLUMN origin INTEGER;
ALTER TABLE fragments ADD COLUMN version INTEGER NOT NULL DEFAULT 1;
CREATE TRIGGER entry_version AFTER UPDATE OF quote,time_ms,anchor_source ON fragments
WHEN new.meeting_id IS NOT NULL AND
    (old.quote IS NOT new.quote OR old.time_ms IS NOT new.time_ms OR old.anchor_source IS NOT new.anchor_source)
BEGIN
    UPDATE fragments SET version=version+1 WHERE id=new.id;
END;
ALTER TABLE chat_messages ADD COLUMN mode TEXT NOT NULL DEFAULT 'legacy'
    CHECK(mode IN ('legacy','independent','continuation'));
ALTER TABLE chat_messages ADD COLUMN withdrawn INTEGER NOT NULL DEFAULT 0;
ALTER TABLE chat_messages ADD COLUMN origin INTEGER;
ALTER TABLE chat_messages ADD COLUMN excerpt TEXT;
ALTER TABLE chat_evidence ADD COLUMN owner_id INTEGER;
ALTER TABLE chat_evidence ADD COLUMN anchor_version INTEGER NOT NULL DEFAULT 1;
UPDATE chat_evidence SET
    owner_id=(SELECT meeting_id FROM fragments WHERE id=fragment_id),
    anchor_revision=coalesce(anchor_revision,(
        SELECT s.revision FROM fragments f JOIN sources s ON s.id=f.anchor_source WHERE f.id=fragment_id
    ));
CREATE INDEX evidence_owner ON chat_evidence(owner_id);
CREATE INDEX evidence_dependents ON chat_dependencies(evidence_id);

DROP VIEW readable_messages;
DROP VIEW readable_evidence;
CREATE VIEW fragment_evidence AS
SELECT e.*,o.key AS meeting_key,o.name AS meeting_name
FROM chat_evidence e
JOIN chat_messages a ON a.id=e.assistant_id
JOIN meetings r ON r.id=a.meeting_id
JOIN fragments f ON f.id=e.fragment_id AND f.quote=e.anchor_quote AND f.version=e.anchor_version
LEFT JOIN meetings o ON o.id=f.meeting_id AND o.workspace=r.workspace
LEFT JOIN sources s ON s.id=coalesce(f.source_id,f.anchor_source)
WHERE e.owner_id IS f.meeting_id AND s.revision IS e.anchor_revision
AND (f.meeting_id IS NULL OR o.id=r.id OR
     (o.id=r.linked_id AND f.kind IN ('note','text') AND f.origin IS NULL))
AND (s.id IS NULL OR EXISTS (
    SELECT 1 FROM visible_sources WHERE scope_id=r.id AND source_id=s.id
))
AND (f.anchor_source IS NULL OR EXISTS (
    SELECT 1 FROM visible_sources WHERE scope_id=o.id AND source_id=s.id
));

CREATE VIEW original_messages AS
SELECT r.id AS scope_id,m.id,m.meeting_id,m.body,m.speech_time_ms,o.key AS meeting_key,o.name AS meeting_name
FROM meetings r JOIN meetings o ON o.workspace=r.workspace AND o.id IN (r.id,r.linked_id)
JOIN chat_messages m ON m.meeting_id=o.id
WHERE m.status='completed' AND m.body<>'' AND m.withdrawn=0
AND NOT EXISTS (
    SELECT 1 FROM chat_dependencies d
    LEFT JOIN fragment_evidence e ON e.id=d.evidence_id
    LEFT JOIN fragments f ON f.id=e.fragment_id
    WHERE d.message_id=m.id AND (
        e.id IS NULL OR e.kind='mcp' OR f.origin IS NOT NULL
        OR (e.owner_id IS NOT NULL AND e.owner_id<>o.id)
        OR (coalesce(f.source_id,f.anchor_source) IS NOT NULL AND NOT EXISTS (
            SELECT 1 FROM visible_sources
            WHERE scope_id=r.id AND source_id=coalesce(f.source_id,f.anchor_source)
        ))
    )
);

CREATE VIEW readable_evidence AS
SELECT * FROM fragment_evidence
UNION ALL
SELECT e.*,m.meeting_key,m.meeting_name FROM chat_evidence e
JOIN chat_messages a ON a.id=e.assistant_id
JOIN original_messages m ON m.scope_id=a.meeting_id AND m.meeting_id=e.owner_id
    AND m.id=-e.fragment_id AND m.body=e.anchor_quote
WHERE e.kind='message' AND e.fragment_id<0;

CREATE VIEW readable_messages AS
SELECT m.*, m.withdrawn=0 AND NOT EXISTS (
    SELECT 1 FROM chat_dependencies d WHERE d.message_id=m.id
    AND NOT EXISTS (SELECT 1 FROM readable_evidence e WHERE e.id=d.evidence_id)
) AS readable
FROM chat_messages m;

CREATE VIEW transfers AS
SELECT e.id AS origin,a.id AS message_id,a.meeting_id,e.owner_id,e.quote AS body
FROM chat_evidence e JOIN chat_messages a ON a.id=e.assistant_id
WHERE e.owner_id IS NOT NULL AND e.owner_id<>a.meeting_id
UNION ALL
SELECT -a.id,a.id,a.meeting_id,e.owner_id,a.body
FROM chat_messages a
JOIN chat_dependencies d ON d.message_id=a.id
JOIN chat_evidence e ON e.id=d.evidence_id
WHERE e.owner_id IS NOT NULL AND e.owner_id<>a.meeting_id;

CREATE VIEW available_transfers AS
SELECT t.* FROM transfers t
JOIN readable_messages m ON m.id=t.message_id AND m.readable AND m.status='completed'
JOIN meetings r ON r.id=t.meeting_id AND r.linked_id=t.owner_id
WHERE t.origin<0 OR EXISTS (
    SELECT 1 FROM chat_evidence e WHERE e.id=t.origin AND (e.cited>0 OR EXISTS (
        SELECT 1 FROM chat_step_evidence se JOIN chat_steps s ON s.id=se.step_id
        WHERE se.evidence_id=e.id AND s.assistant_id=e.assistant_id
    ))
);

CREATE VIEW permitted_fragments AS
SELECT v.scope_id,v.id,v.key,v.quote,v.kind,v.source_id,v.source_key,
    coalesce(v.revision,s.revision) AS revision,v.recorded_at,v.link,v.time_ms,
    v.anchor_source,v.meeting_key,f.version,f.origin
FROM visible_fragments v JOIN fragments f ON f.id=v.id
LEFT JOIN sources s ON s.id=f.anchor_source
WHERE f.origin IS NULL OR EXISTS (
    SELECT 1 FROM available_transfers t WHERE t.origin=f.origin AND t.meeting_id=v.scope_id
);

CREATE VIEW linked_notes AS
SELECT r.id AS scope_id,f.id,f.key,f.quote,f.kind,NULL AS source_id,NULL AS source_key,
    s.revision,NULL AS recorded_at,f.link,f.time_ms,s.key AS anchor_source,
    o.key AS meeting_key,f.version,f.origin
FROM meetings r JOIN meetings o ON o.id=r.linked_id AND o.workspace=r.workspace
JOIN fragments f ON f.meeting_id=o.id AND f.kind IN ('note','text') AND f.origin IS NULL
LEFT JOIN sources s ON s.id=f.anchor_source
WHERE f.anchor_source IS NULL OR (
    EXISTS (SELECT 1 FROM visible_sources WHERE scope_id=r.id AND source_id=s.id)
    AND EXISTS (SELECT 1 FROM visible_sources WHERE scope_id=o.id AND source_id=s.id)
);

CREATE VIEW message_hits AS
SELECT scope_id,-id AS id,CAST(id AS TEXT) AS key,body AS quote,'message' AS kind,
    NULL AS source_id,NULL AS source_key,NULL AS revision,NULL AS recorded_at,NULL AS link,
    speech_time_ms AS time_ms,NULL AS anchor_source,meeting_key,1 AS version,NULL AS origin
FROM original_messages;

CREATE VIRTUAL TABLE message_fts USING fts5(body,content='chat_messages',content_rowid='id',tokenize='unicode61');
INSERT INTO message_fts(rowid,body) SELECT id,body FROM chat_messages WHERE status='completed';
CREATE TRIGGER message_insert AFTER INSERT ON chat_messages WHEN new.status='completed' BEGIN
    INSERT INTO message_fts(rowid,body) VALUES(new.id,new.body);
END;
CREATE TRIGGER message_complete AFTER UPDATE OF status ON chat_messages
WHEN old.status<>'completed' AND new.status='completed' BEGIN
    INSERT INTO message_fts(rowid,body) VALUES(new.id,new.body);
END;
CREATE TRIGGER message_delete AFTER DELETE ON chat_messages WHEN old.status='completed' AND old.withdrawn=0 BEGIN
    INSERT INTO message_fts(message_fts,rowid,body) VALUES('delete',old.id,old.body);
END;
CREATE TRIGGER message_restrict AFTER UPDATE OF withdrawn ON chat_messages
WHEN old.status='completed' AND old.withdrawn=0 AND new.withdrawn=1 BEGIN
    INSERT INTO message_fts(message_fts,rowid,body) VALUES('delete',old.id,old.body);
END;

CREATE TRIGGER clean_linked_data BEFORE DELETE ON meetings BEGIN
    DELETE FROM fragments WHERE origin IN (SELECT origin FROM transfers WHERE owner_id=old.id);
    UPDATE chat_messages SET origin=NULL,excerpt=NULL
        WHERE origin IN (SELECT origin FROM transfers WHERE owner_id=old.id);
    UPDATE chat_messages SET withdrawn=1 WHERE id IN (
        SELECT d.message_id FROM chat_dependencies d JOIN chat_evidence e ON e.id=d.evidence_id
        WHERE e.owner_id=old.id
    );
    DELETE FROM chat_messages WHERE withdrawn AND role='assistant' AND id IN (
        SELECT d.message_id FROM chat_dependencies d JOIN chat_evidence e ON e.id=d.evidence_id
        WHERE e.owner_id=old.id
    );
    DELETE FROM chat_evidence WHERE owner_id=old.id;
END;

PRAGMA user_version = 4;
