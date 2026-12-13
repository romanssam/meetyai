DROP VIEW readable_evidence;
CREATE VIEW readable_evidence AS
SELECT e.* FROM chat_evidence e
JOIN chat_messages a ON a.id=e.assistant_id
JOIN fragments f ON f.id=e.fragment_id AND f.quote=e.anchor_quote
LEFT JOIN sources s ON s.id=f.source_id
WHERE s.revision IS e.anchor_revision
AND (f.meeting_id IS NULL OR f.meeting_id=a.meeting_id)
AND (coalesce(f.source_id,f.anchor_source) IS NULL OR EXISTS (
    SELECT 1 FROM visible_sources permitted
    WHERE permitted.scope_id=a.meeting_id AND permitted.source_id=coalesce(f.source_id,f.anchor_source)
));
PRAGMA user_version = 3;
