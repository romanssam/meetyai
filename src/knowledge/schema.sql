CREATE TABLE sources (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    workspace TEXT NOT NULL,
    key TEXT NOT NULL,
    allowed INTEGER NOT NULL CHECK (allowed IN (0, 1)),
    revision INTEGER CHECK (revision > 0),
    recorded_at TEXT,
    UNIQUE (workspace, key)
);

CREATE TABLE relations (
    source_id INTEGER NOT NULL REFERENCES sources ON DELETE CASCADE,
    target_key TEXT NOT NULL,
    PRIMARY KEY (source_id, target_key)
);

CREATE TABLE contexts (
    id INTEGER PRIMARY KEY,
    workspace TEXT NOT NULL,
    key TEXT NOT NULL,
    name TEXT NOT NULL,
    goal TEXT NOT NULL,
    body TEXT NOT NULL,
    UNIQUE (workspace, key)
);

CREATE TABLE context_sources (
    context_id INTEGER NOT NULL REFERENCES contexts ON DELETE CASCADE,
    source_id INTEGER NOT NULL REFERENCES sources ON DELETE CASCADE,
    PRIMARY KEY (context_id, source_id)
);

CREATE TABLE meetings (
    id INTEGER PRIMARY KEY,
    workspace TEXT NOT NULL,
    key TEXT NOT NULL,
    context_key TEXT,
    name TEXT NOT NULL,
    goal TEXT NOT NULL,
    UNIQUE (workspace, key)
);

CREATE TABLE meeting_sources (
    meeting_id INTEGER NOT NULL REFERENCES meetings ON DELETE CASCADE,
    source_id INTEGER NOT NULL REFERENCES sources ON DELETE CASCADE,
    PRIMARY KEY (meeting_id, source_id)
);

CREATE TABLE fragments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source_id INTEGER REFERENCES sources ON DELETE CASCADE,
    meeting_id INTEGER REFERENCES meetings ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('source', 'note', 'text', 'prepared')),
    key TEXT NOT NULL,
    quote TEXT NOT NULL,
    link TEXT,
    time_ms INTEGER CHECK (time_ms >= 0),
    anchor_source INTEGER REFERENCES sources ON DELETE CASCADE,
    CHECK ((source_id IS NOT NULL) = (kind = 'source')),
    CHECK ((meeting_id IS NOT NULL) = (kind <> 'source')),
    CHECK (source_id IS NULL OR (anchor_source IS NULL AND (link IS NOT NULL OR time_ms IS NOT NULL))),
    UNIQUE (source_id, key),
    UNIQUE (meeting_id, kind, key)
);

CREATE VIRTUAL TABLE fragment_fts USING fts5(quote, content='fragments', content_rowid='id', tokenize='unicode61');
CREATE TRIGGER fragments_insert AFTER INSERT ON fragments BEGIN
    INSERT INTO fragment_fts(rowid, quote) VALUES (new.id, new.quote);
END;
CREATE TRIGGER fragments_delete AFTER DELETE ON fragments BEGIN
    INSERT INTO fragment_fts(fragment_fts, rowid, quote) VALUES ('delete', old.id, old.quote);
END;
CREATE TRIGGER fragments_update AFTER UPDATE OF quote ON fragments WHEN old.quote <> new.quote BEGIN
    INSERT INTO fragment_fts(fragment_fts, rowid, quote) VALUES ('delete', old.id, old.quote);
    INSERT INTO fragment_fts(rowid, quote) VALUES (new.id, new.quote);
END;

CREATE VIEW visible_sources AS
SELECT m.id AS scope_id, s.id AS source_id
FROM meetings m
JOIN sources s ON s.workspace = m.workspace
WHERE s.allowed = 1 AND s.revision IS NOT NULL AND (
    m.context_key IS NULL OR EXISTS (
        SELECT 1 FROM meeting_sources ms WHERE ms.meeting_id = m.id AND ms.source_id = s.id
    )
);

CREATE VIEW visible_fragments AS
SELECT vs.scope_id, f.id, f.key, f.quote, f.kind, f.source_id, s.key AS source_key,
       s.revision, s.recorded_at, f.link, f.time_ms, NULL AS anchor_source, NULL AS meeting_key
FROM visible_sources vs
JOIN sources s ON s.id = vs.source_id
JOIN fragments f ON f.source_id = vs.source_id
UNION ALL
SELECT m.id, f.id, f.key, f.quote, f.kind, NULL, NULL,
       NULL, NULL, f.link, f.time_ms, anchor.key, m.key
FROM meetings m
JOIN fragments f ON f.meeting_id = m.id
LEFT JOIN sources anchor ON anchor.id = f.anchor_source
WHERE f.anchor_source IS NULL OR EXISTS (
    SELECT 1 FROM visible_sources vs WHERE vs.scope_id = m.id AND vs.source_id = f.anchor_source
);
