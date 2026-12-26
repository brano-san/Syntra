CREATE TABLE schema_version(version INTEGER NOT NULL, highest INTEGER NOT NULL DEFAULT 0);
INSERT INTO schema_version(version) VALUES(1);
CREATE TABLE projects(id INTEGER PRIMARY KEY, name TEXT NOT NULL, collapsed INTEGER, archived INTEGER, ordinal INTEGER, icon_revision INTEGER NOT NULL DEFAULT 0);
CREATE TABLE icons(project INTEGER PRIMARY KEY REFERENCES projects ON DELETE CASCADE, revision INTEGER, original BLOB NOT NULL CHECK(length(original)<=4194304));
CREATE TABLE workspaces(id INTEGER PRIMARY KEY, project INTEGER NOT NULL REFERENCES projects ON DELETE CASCADE, root BLOB NOT NULL, UNIQUE(id,project));
CREATE TABLE targets(identity BLOB PRIMARY KEY, target BLOB NOT NULL, facts BLOB NOT NULL);
CREATE TABLE sessions(
 id INTEGER PRIMARY KEY CHECK(id>0), project INTEGER NOT NULL, workspace INTEGER NOT NULL,
 target BLOB NOT NULL, provider TEXT NOT NULL, external_id TEXT, title TEXT NOT NULL, meta BLOB NOT NULL,
 revision INTEGER NOT NULL DEFAULT 0, active_ms INTEGER NOT NULL, deleted_ms INTEGER, interrupted INTEGER NOT NULL DEFAULT 0, turn_open INTEGER NOT NULL DEFAULT 0,
 FOREIGN KEY(workspace,project) REFERENCES workspaces(id,project)
);
CREATE UNIQUE INDEX live_session ON sessions(target,provider,external_id) WHERE deleted_ms IS NULL;
CREATE TABLE drafts(session INTEGER PRIMARY KEY REFERENCES sessions ON DELETE CASCADE, revision INTEGER, data BLOB NOT NULL);
CREATE TABLE views(session INTEGER PRIMARY KEY REFERENCES sessions ON DELETE CASCADE, revision INTEGER, data BLOB NOT NULL);
CREATE TABLE workers(session INTEGER PRIMARY KEY REFERENCES sessions ON DELETE CASCADE, running INTEGER, data BLOB NOT NULL);
CREATE TABLE layouts(window INTEGER PRIMARY KEY, data BLOB NOT NULL);
CREATE TABLE settings(id INTEGER PRIMARY KEY CHECK(id=1), data BLOB NOT NULL);
CREATE TABLE streams(session INTEGER REFERENCES sessions ON DELETE CASCADE, stream BLOB, next INTEGER NOT NULL, PRIMARY KEY(session,stream)) WITHOUT ROWID;
CREATE TABLE blocks(
 id INTEGER PRIMARY KEY, session INTEGER NOT NULL REFERENCES sessions ON DELETE CASCADE, stream BLOB NOT NULL,
 block INTEGER NOT NULL, revision INTEGER NOT NULL, kind INTEGER NOT NULL, bytes INTEGER NOT NULL, lines INTEGER NOT NULL,
 words INTEGER NOT NULL, in_word INTEGER NOT NULL, at_ms INTEGER NOT NULL, body BLOB NOT NULL, pending INTEGER NOT NULL,
 UNIQUE(session,stream,block)
);
CREATE INDEX metadata ON blocks(session,stream,block,kind,bytes,lines);
CREATE INDEX unfinished ON blocks(pending) WHERE pending=1;
CREATE TABLE parts(
 id INTEGER PRIMARY KEY, owner INTEGER NOT NULL REFERENCES blocks ON DELETE CASCADE, leaf INTEGER NOT NULL,
 generation INTEGER NOT NULL, pos INTEGER NOT NULL, data TEXT, carry TEXT, UNIQUE(owner,leaf,generation,pos)
);
CREATE VIRTUAL TABLE history USING fts5(text,content='',contentless_delete=1,detail=none,tokenize='unicode61');
CREATE TRIGGER remove_part AFTER DELETE ON parts BEGIN DELETE FROM history WHERE rowid=old.id; END;
CREATE TRIGGER remove_title AFTER DELETE ON sessions BEGIN DELETE FROM history WHERE rowid=-old.id; END;
