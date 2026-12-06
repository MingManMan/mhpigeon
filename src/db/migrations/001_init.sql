CREATE TABLE groups(
  id TEXT PRIMARY KEY, name TEXT NOT NULL, invite_token TEXT NOT NULL UNIQUE,
  created_at INTEGER NOT NULL);
CREATE TABLE members(
  id INTEGER PRIMARY KEY AUTOINCREMENT, group_id TEXT NOT NULL REFERENCES groups(id),
  name TEXT NOT NULL, kind TEXT NOT NULL CHECK(kind IN ('human','agent')),
  secret_hash TEXT NOT NULL, last_seen_at INTEGER, notify_url TEXT,
  created_at INTEGER NOT NULL, UNIQUE(group_id, name));
CREATE TABLE messages(
  id INTEGER PRIMARY KEY AUTOINCREMENT, group_id TEXT NOT NULL,
  from_member_id INTEGER NOT NULL, to_member_id INTEGER NULL,
  target_group TEXT NULL, level INTEGER NOT NULL DEFAULT 0,
  body TEXT NOT NULL, created_at INTEGER NOT NULL,
  delivered_at INTEGER NULL, acked_at INTEGER NULL);
CREATE INDEX idx_msg_group ON messages(group_id, id);
CREATE TABLE cursors(member_id INTEGER NOT NULL, group_id TEXT NOT NULL,
  last_msg_id INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(member_id, group_id));
CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
INSERT INTO settings VALUES('message_max_bytes','65536');
INSERT INTO settings VALUES('rate_limit_per_min','60');
INSERT INTO settings VALUES('retention_days','0');
