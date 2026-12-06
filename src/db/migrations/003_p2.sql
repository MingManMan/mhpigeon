CREATE TABLE webhook_outbox(id INTEGER PRIMARY KEY AUTOINCREMENT, member_id INTEGER NOT NULL,
  gid TEXT NOT NULL, msg_id INTEGER NOT NULL, url TEXT NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0, next_try_at INTEGER NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('pending','sent','dead')) NOT NULL DEFAULT 'pending',
  last_error TEXT, created_at INTEGER NOT NULL, UNIQUE(member_id, msg_id));
CREATE INDEX idx_outbox_pending ON webhook_outbox(next_try_at) WHERE status = 'pending';
CREATE TABLE progress(id INTEGER PRIMARY KEY AUTOINCREMENT, gid TEXT NOT NULL,
  member_id INTEGER NOT NULL, text TEXT NOT NULL, pct INTEGER, created_at INTEGER NOT NULL);
CREATE INDEX idx_progress_group ON progress(gid, id);
