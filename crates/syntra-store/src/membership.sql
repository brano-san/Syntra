CREATE TABLE placed_sessions(
 id INTEGER PRIMARY KEY CHECK(id>0), project INTEGER REFERENCES projects, workspace INTEGER NOT NULL,
 target BLOB NOT NULL, provider TEXT NOT NULL, external_id TEXT, title TEXT NOT NULL, meta BLOB NOT NULL,
 revision INTEGER NOT NULL DEFAULT 0, active_ms INTEGER NOT NULL, deleted_ms INTEGER, interrupted INTEGER NOT NULL DEFAULT 0, turn_open INTEGER NOT NULL DEFAULT 0,
 position INTEGER NOT NULL
);
INSERT INTO placed_sessions
 SELECT id,project,workspace,target,provider,external_id,title,meta,revision,active_ms,deleted_ms,interrupted,turn_open,
 row_number() OVER (ORDER BY CASE WHEN json_valid(CAST(meta AS TEXT)) THEN json_extract(CAST(meta AS TEXT),'$.created_ms') END DESC,id)
 FROM sessions;
DROP TABLE sessions;
ALTER TABLE placed_sessions RENAME TO sessions;
CREATE UNIQUE INDEX live_session ON sessions(target,provider,external_id) WHERE deleted_ms IS NULL;
CREATE INDEX chat_position ON sessions(project,position) WHERE deleted_ms IS NULL;
CREATE TRIGGER remove_title AFTER DELETE ON sessions BEGIN DELETE FROM history WHERE rowid=-old.id; END;
UPDATE schema_version SET version=13;
