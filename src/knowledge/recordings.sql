CREATE TABLE recording_archives (
    directory TEXT PRIMARY KEY NOT NULL,
    identity BLOB NOT NULL,
    workspace TEXT NOT NULL,
    meeting_id INTEGER REFERENCES meetings(id)
);

CREATE TABLE recording_files (
    directory TEXT NOT NULL REFERENCES recording_archives(directory) ON DELETE CASCADE,
    filename TEXT NOT NULL CHECK (filename IN ('system.wav','system.txt','microphone.wav','microphone.txt')),
    identity BLOB NOT NULL,
    PRIMARY KEY (directory, filename)
);

CREATE TRIGGER queue_recording_cleanup BEFORE DELETE ON meetings
BEGIN
    UPDATE recording_archives SET meeting_id = NULL
    WHERE meeting_id = OLD.id AND workspace = OLD.workspace;
END;
