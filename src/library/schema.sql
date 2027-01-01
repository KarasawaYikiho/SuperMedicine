CREATE TABLE workspaces (
    id TEXT PRIMARY KEY NOT NULL,
    instance_id TEXT NOT NULL UNIQUE,
    display_name TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE TABLE papers (
    workspace TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    id TEXT NOT NULL CHECK(length(id) = 64),
    title TEXT NOT NULL,
    format TEXT NOT NULL,
    imported_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    pages INTEGER NOT NULL CHECK(pages >= 0),
    status TEXT NOT NULL CHECK(status IN
        ('imported', 'ocr_required', 'not_indexed', 'imported_with_index_error')),
    authors TEXT NOT NULL,
    doi TEXT,
    pmid TEXT,
    notes TEXT NOT NULL,
    tags TEXT NOT NULL,
    PRIMARY KEY(workspace,id),
    UNIQUE(workspace,doi),
    UNIQUE(workspace,pmid)
) STRICT;

-- Keep the immutable file off the hot metadata and ranking pages.
CREATE TABLE originals (
    workspace TEXT NOT NULL,
    paper TEXT NOT NULL,
    content BLOB NOT NULL,
    PRIMARY KEY(workspace,paper),
    FOREIGN KEY(workspace,paper) REFERENCES papers(workspace,id) ON DELETE CASCADE
) STRICT;

CREATE TABLE pages (
    workspace TEXT NOT NULL,
    paper TEXT NOT NULL,
    number INTEGER NOT NULL CHECK(number >= 1),
    body TEXT NOT NULL,
    digest TEXT NOT NULL,
    PRIMARY KEY(workspace,paper,number),
    FOREIGN KEY(workspace,paper) REFERENCES papers(workspace,id) ON DELETE CASCADE
) STRICT;

-- Offsets are UTF-8 bytes into one page. A chunk can never span two pages.
CREATE TABLE chunks (
    id INTEGER PRIMARY KEY,
    workspace TEXT NOT NULL,
    paper TEXT NOT NULL,
    page INTEGER NOT NULL,
    start INTEGER NOT NULL CHECK(start >= 0),
    end_offset INTEGER NOT NULL CHECK(end_offset > start),
    words INTEGER NOT NULL CHECK(words > 0),
    UNIQUE(workspace,paper,page,start),
    UNIQUE(workspace,id),
    FOREIGN KEY(workspace,paper,page) REFERENCES pages(workspace,paper,number)
        ON DELETE CASCADE
) STRICT;

-- The workspace is part of the lookup key and the document-frequency scope.
CREATE TABLE postings (
    workspace TEXT NOT NULL,
    term TEXT NOT NULL,
    chunk INTEGER NOT NULL,
    frequency INTEGER NOT NULL CHECK(frequency > 0),
    PRIMARY KEY(workspace,term,chunk),
    FOREIGN KEY(workspace,chunk) REFERENCES chunks(workspace,id) ON DELETE CASCADE
) WITHOUT ROWID, STRICT;
CREATE INDEX postings_by_chunk ON postings(workspace,chunk);
CREATE INDEX chunk_lengths ON chunks(workspace,words);

-- A null owner is an explicitly shared note. Deletion must never turn a
-- private note into a shared one, including when a slug is reused.
CREATE TABLE notes (
    id TEXT PRIMARY KEY NOT NULL,
    owner TEXT REFERENCES workspaces(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    summary TEXT NOT NULL,
    tags TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 1,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
) STRICT;
CREATE INDEX notes_by_owner ON notes(owner,updated_at);

CREATE TABLE activity (
    id INTEGER PRIMARY KEY,
    workspace TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    run_id TEXT NOT NULL UNIQUE,
    summary TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
) STRICT;
CREATE INDEX activity_by_workspace ON activity(workspace,id);

CREATE TABLE preferences (
    key TEXT PRIMARY KEY NOT NULL,
    value INTEGER NOT NULL
) STRICT;
CREATE TABLE journal (
    id INTEGER PRIMARY KEY,
    content TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
) STRICT;

CREATE TABLE workspace_tools (
    workspace TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    tool TEXT NOT NULL,
    PRIMARY KEY(workspace,tool)
) STRICT;

-- The reviewed bundle is an immutable snapshot. A project-wide suggestion
-- has no workspace. Removing a workspace must never promote its suggestions.
CREATE TABLE recommendations (
    key TEXT PRIMARY KEY NOT NULL CHECK(length(key) = 32),
    workspace TEXT REFERENCES workspaces(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK(kind IN ('markdown','python_tool','r_tool')),
    instruction TEXT NOT NULL CHECK(length(instruction) BETWEEN 1 AND 4000),
    bundle TEXT NOT NULL CHECK(length(bundle) BETWEEN 1 AND 65536),
    digest TEXT NOT NULL CHECK(length(digest) = 64),
    revision INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    confirmed_at TEXT,
    CHECK((revision = 1 AND confirmed_at IS NULL)
       OR (revision = 2 AND confirmed_at IS NOT NULL))
) STRICT;
CREATE UNIQUE INDEX recommendations_by_request
    ON recommendations(ifnull(workspace,''),kind,instruction);
CREATE INDEX recommendations_by_workspace ON recommendations(workspace,created_at);
