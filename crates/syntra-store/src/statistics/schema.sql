CREATE TABLE IF NOT EXISTS statistics(
 session INTEGER NOT NULL REFERENCES sessions ON DELETE CASCADE,
 block INTEGER NOT NULL,
 stamp INTEGER NOT NULL,
 data BLOB NOT NULL,
 PRIMARY KEY(session,block)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS statistics_date ON statistics(stamp DESC,session,block);
CREATE TABLE IF NOT EXISTS statistics_cursor(id INTEGER PRIMARY KEY CHECK(id=1), session INTEGER, through INTEGER);
INSERT OR IGNORE INTO statistics_cursor SELECT 1,0,0 WHERE EXISTS(SELECT 1 FROM finished_turns);
UPDATE schema_version SET version=11;
