CREATE TEMP TABLE verified_tools (
    server_key TEXT NOT NULL,
    version TEXT NOT NULL,
    tool TEXT NOT NULL,
    PRIMARY KEY(server_key,version,tool)
);
CREATE TEMP VIEW usable_tools AS
SELECT t.* FROM enabled_tools t JOIN verified_tools v USING(server_key,version,tool)
WHERE t.active;

CREATE TEMP VIEW readable_evidence AS
SELECT * FROM fragment_evidence
UNION ALL
SELECT e.*,m.meeting_key,m.meeting_name FROM chat_evidence e
JOIN chat_messages a ON a.id=e.assistant_id
JOIN original_messages m ON m.scope_id=a.meeting_id AND m.meeting_id=e.owner_id
    AND m.id=-e.fragment_id AND m.body=e.anchor_quote
WHERE e.kind='message' AND e.fragment_id<0
UNION ALL
SELECT e.*,m.key,m.name FROM chat_evidence e
JOIN chat_messages a ON a.id=e.assistant_id
JOIN meetings m ON m.id=a.meeting_id AND m.id=e.owner_id
WHERE e.kind='mcp' AND e.fragment_id=0
AND EXISTS (SELECT 1 FROM message_tools t WHERE t.message_id=a.id);

CREATE TEMP VIEW readable_messages AS
SELECT m.*,m.withdrawn=0 AND NOT EXISTS (
    SELECT 1 FROM chat_dependencies d WHERE d.message_id=m.id
    AND NOT EXISTS (SELECT 1 FROM readable_evidence e WHERE e.id=d.evidence_id)
) AND NOT EXISTS (
    SELECT 1 FROM message_tools t WHERE t.message_id=m.id AND NOT EXISTS (
        SELECT 1 FROM usable_tools g JOIN meetings r ON r.workspace=g.workspace
        WHERE r.id=m.meeting_id AND g.server_key=t.server_key AND g.version=t.version AND g.tool=t.tool
    )
) AS readable
FROM chat_messages m;

CREATE TEMP VIEW local_source_transfers AS
SELECT e.id AS origin,a.id AS message_id,a.meeting_id,a.meeting_id AS owner_id,e.quote AS body
FROM chat_evidence e JOIN chat_messages a ON a.id=e.assistant_id
WHERE e.kind NOT IN ('mcp','prepared') AND (e.owner_id IS NULL OR
    (e.owner_id=a.meeting_id AND (e.anchor_revision IS NOT NULL OR e.kind='message')));

CREATE TEMP VIEW transfers AS
SELECT * FROM main.transfers
UNION ALL
SELECT * FROM local_source_transfers
UNION ALL
SELECT -m.id,m.id,m.meeting_id,m.meeting_id,m.body FROM chat_messages m
WHERE EXISTS (
    SELECT 1 FROM chat_dependencies d JOIN local_source_transfers t ON t.origin=d.evidence_id
    WHERE d.message_id=m.id
)
AND NOT EXISTS (
    SELECT 1 FROM main.transfers t WHERE t.message_id=m.id AND t.origin<0
);

CREATE TEMP VIEW available_transfers AS
SELECT t.* FROM transfers t
JOIN readable_messages m ON m.id=t.message_id AND m.readable AND m.status='completed'
JOIN meetings r ON r.id=t.meeting_id AND (r.id=t.owner_id OR r.linked_id=t.owner_id)
WHERE t.origin<0 OR EXISTS (
    SELECT 1 FROM chat_evidence e WHERE e.id=t.origin AND (e.cited>0 OR EXISTS (
        SELECT 1 FROM chat_step_evidence se JOIN chat_steps s ON s.id=se.step_id
        WHERE se.evidence_id=e.id AND s.assistant_id=e.assistant_id
    ))
);

CREATE TEMP VIEW card_fragments AS
SELECT v.scope_id,v.id,v.key,v.quote,v.kind,v.source_id,v.source_key,
    coalesce(v.revision,s.revision) AS revision,v.recorded_at,v.link,v.time_ms,
    v.anchor_source,v.meeting_key,f.version,f.origin
FROM visible_fragments v JOIN fragments f ON f.id=v.id
LEFT JOIN sources s ON s.id=f.anchor_source
WHERE f.origin IS NULL OR EXISTS (
    SELECT 1 FROM available_transfers t WHERE t.origin=f.origin AND t.meeting_id=v.scope_id
);

CREATE TEMP VIEW permitted_fragments AS
SELECT f.* FROM card_fragments f JOIN meetings m ON m.id=f.scope_id
WHERE (f.kind<>'prepared' OR (m.linked_id IS NULL AND NOT m.legacy_mixed))
AND (f.origin IS NULL OR NOT EXISTS (
    SELECT 1 FROM transfers t JOIN message_tools g ON g.message_id=t.message_id WHERE t.origin=f.origin
));
