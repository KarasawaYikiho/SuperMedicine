CREATE TABLE providers (
    name TEXT PRIMARY KEY,
    model TEXT NOT NULL,
    format TEXT NOT NULL,
    url TEXT NOT NULL,
    key TEXT NOT NULL,
    revision TEXT NOT NULL
) STRICT;
CREATE TABLE selection (
    id INTEGER PRIMARY KEY CHECK(id=1),
    name TEXT NOT NULL
) STRICT;
CREATE TABLE research_runs (
    id TEXT PRIMARY KEY,
    workspace TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    multi INTEGER NOT NULL CHECK(multi IN (0,1)),
    state TEXT NOT NULL DEFAULT 'running' CHECK(state IN ('running','failed','completed','cancelled')),
    status TEXT NOT NULL DEFAULT 'dispatch',
    snapshot TEXT NOT NULL CHECK(length(snapshot) <= 8192),
    attempts INTEGER NOT NULL DEFAULT 1 CHECK(attempts > 0),
    seq INTEGER NOT NULL DEFAULT 0 CHECK(seq >= 0),
    updated INTEGER NOT NULL DEFAULT(unixepoch()),
    duration_ms INTEGER NOT NULL DEFAULT 0 CHECK(duration_ms >= 0)
) STRICT;
CREATE INDEX run_workspace ON research_runs(workspace,updated DESC);
CREATE INDEX run_lookup ON research_runs(fingerprint);
CREATE UNIQUE INDEX active_request ON research_runs(fingerprint) WHERE state='running';
CREATE TABLE research_events (
    run_id TEXT NOT NULL REFERENCES research_runs(id) ON DELETE CASCADE,
    attempt INTEGER NOT NULL CHECK(attempt > 0),
    seq INTEGER NOT NULL CHECK(seq >= 0),
    state TEXT NOT NULL,
    status TEXT NOT NULL,
    recorded INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL CHECK(duration_ms>=0),
    PRIMARY KEY(run_id,attempt,seq)
) STRICT;
