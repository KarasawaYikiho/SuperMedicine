-- Optional, workspace-owned data. The existing archive schema and retrieval index stay unchanged.
CREATE TABLE IF NOT EXISTS study_configs (
 workspace TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
 id TEXT NOT NULL,
 version INTEGER NOT NULL CHECK(version > 0),
 title TEXT NOT NULL,
 template TEXT NOT NULL,
 PRIMARY KEY(workspace,id)
) STRICT;
CREATE TABLE IF NOT EXISTS study_revisions (
 workspace TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
 session TEXT NOT NULL,
 revision INTEGER NOT NULL CHECK(revision > 0),
 action TEXT NOT NULL CHECK(action IN ('start','draft','review','return','archive')),
 updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
 snapshot TEXT NOT NULL CHECK(json_valid(snapshot)),
 PRIMARY KEY(workspace,session,revision)
) STRICT;
CREATE INDEX IF NOT EXISTS study_recent ON study_revisions(workspace,updated_at DESC,session,revision DESC);
