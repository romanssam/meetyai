ALTER TABLE meetings ADD COLUMN phase TEXT NOT NULL DEFAULT 'chat'
    CHECK(phase IN ('chat','planned','active','finished'));
ALTER TABLE meetings ADD COLUMN placement TEXT NOT NULL DEFAULT 'undated'
    CHECK(placement IN ('none','timed','undated'));
ALTER TABLE meetings ADD COLUMN plan_start_ms INTEGER;
ALTER TABLE meetings ADD COLUMN plan_end_ms INTEGER;
ALTER TABLE meetings ADD COLUMN started_ms INTEGER;
ALTER TABLE meetings ADD COLUMN finished_ms INTEGER;
ALTER TABLE meetings ADD COLUMN opened_ms INTEGER;
ALTER TABLE meetings ADD COLUMN zone TEXT CHECK(zone IS NULL OR length(trim(zone))>0);
ALTER TABLE meetings ADD COLUMN color TEXT NOT NULL DEFAULT 'blue'
    CHECK(color IN ('blue','lilac','mint','peach','rose'));
ALTER TABLE meetings ADD COLUMN call_url TEXT;
ALTER TABLE meetings ADD COLUMN preparation TEXT CHECK(preparation IS NULL OR (
    json_valid(preparation) AND json_extract(preparation,'$.version') IS 1
    AND json_type(preparation,'$.goal') IS 'text'
    AND json_type(preparation,'$.description') IS 'text'
    AND json_type(preparation,'$.agenda') IS 'text'
    AND json_type(preparation,'$.questions') IS 'text'
    AND json_type(preparation,'$.links') IS 'array'
));
ALTER TABLE meetings ADD COLUMN create_request_id TEXT;
ALTER TABLE meetings ADD COLUMN create_fingerprint BLOB;
ALTER TABLE meetings ADD COLUMN revision INTEGER NOT NULL DEFAULT 1 CHECK(
    typeof(revision)='integer' AND revision>0
    AND (create_request_id IS NULL)=(create_fingerprint IS NULL)
    AND (create_request_id IS NULL OR (length(create_request_id)=36 AND length(create_fingerprint)=32))
    AND (phase<>'planned' OR (placement='timed' AND opened_ms IS NULL))
    AND (phase='chat' OR placement<>'none')
    AND (plan_start_ms IS NULL)=(plan_end_ms IS NULL)
    AND (plan_start_ms IS NULL OR (
        placement='timed' AND typeof(plan_start_ms)='integer' AND typeof(plan_end_ms)='integer'
        AND plan_start_ms<plan_end_ms
    ))
    AND (placement<>'timed' OR (zone IS NOT NULL AND (plan_start_ms IS NOT NULL OR started_ms IS NOT NULL)))
    AND (started_ms IS NOT NULL)=(phase IN ('active','finished'))
    AND (finished_ms IS NOT NULL)=(phase='finished')
    AND (started_ms IS NULL OR typeof(started_ms)='integer')
    AND (finished_ms IS NULL OR (typeof(finished_ms)='integer' AND started_ms<finished_ms))
);

CREATE UNIQUE INDEX meeting_requests ON meetings(workspace,create_request_id)
    WHERE create_request_id IS NOT NULL;
CREATE INDEX meeting_plans ON meetings(workspace,plan_start_ms,plan_end_ms)
    WHERE plan_start_ms IS NOT NULL;
CREATE INDEX meeting_facts ON meetings(workspace,started_ms,finished_ms)
    WHERE placement='timed' AND plan_start_ms IS NULL;
CREATE INDEX meeting_active ON meetings(workspace,started_ms,id) WHERE phase='active';
CREATE INDEX meeting_upcoming ON meetings(workspace,plan_start_ms,id) WHERE phase='planned';
CREATE INDEX meeting_undated ON meetings(workspace,id) WHERE placement='undated';
CREATE INDEX meeting_chats ON meetings(workspace,opened_ms,id) WHERE phase<>'planned';

CREATE TABLE retired_create_ids (
    workspace TEXT NOT NULL,
    create_request_id TEXT NOT NULL,
    PRIMARY KEY(workspace,create_request_id)
) WITHOUT ROWID;

CREATE TRIGGER retire_meeting BEFORE DELETE ON meetings WHEN old.create_request_id IS NOT NULL BEGIN
    INSERT INTO retired_create_ids VALUES(old.workspace,old.create_request_id);
END;

CREATE TRIGGER meeting_revision AFTER UPDATE OF
    name,group_id,linked_id,context_key,context_name,phase,placement,plan_start_ms,plan_end_ms,
    started_ms,finished_ms,zone,color,call_url,preparation ON meetings
BEGIN
    UPDATE meetings SET revision=revision+1 WHERE id=new.id;
END;
CREATE TRIGGER meeting_entry_added AFTER INSERT ON fragments WHEN new.meeting_id IS NOT NULL BEGIN
    UPDATE meetings SET revision=revision+1 WHERE id=new.meeting_id;
END;
CREATE TRIGGER meeting_entry_changed AFTER UPDATE OF quote,time_ms,anchor_source ON fragments
WHEN new.meeting_id IS NOT NULL BEGIN
    UPDATE meetings SET revision=revision+1 WHERE id=new.meeting_id;
END;
CREATE TRIGGER meeting_entry_removed AFTER DELETE ON fragments WHEN old.meeting_id IS NOT NULL BEGIN
    UPDATE meetings SET revision=revision+1 WHERE id=old.meeting_id;
END;
CREATE TRIGGER meeting_source_added AFTER INSERT ON meeting_sources BEGIN
    UPDATE meetings SET revision=revision+1 WHERE id=new.meeting_id;
END;
CREATE TRIGGER meeting_source_removed AFTER DELETE ON meeting_sources BEGIN
    UPDATE meetings SET revision=revision+1 WHERE id=old.meeting_id;
END;
PRAGMA user_version = 6;
