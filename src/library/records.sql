-- v1 -> v2. Recorded results are kept outside retrieval, model context and notes.
CREATE TABLE study_records (
    id TEXT PRIMARY KEY NOT NULL CHECK(length(id) = 32),
    workspace TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    template TEXT NOT NULL,
    title TEXT NOT NULL CHECK(length(title) BETWEEN 1 AND 160),
    fields TEXT NOT NULL CHECK(length(fields) <= 96000),
    revision INTEGER NOT NULL DEFAULT 1 CHECK(revision > 0),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
) STRICT;
CREATE INDEX records_by_workspace ON study_records(workspace,updated_at DESC,id);
