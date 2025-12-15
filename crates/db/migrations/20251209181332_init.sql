PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS archives (
    id            BLOB PRIMARY KEY,          -- Uuid
    title         TEXT NOT NULL,
    url           TEXT NOT NULL,
    state         TEXT NOT NULL,             -- "needs_review" | "reviewed"
    path          TEXT NOT NULL,             -- stringified PathBuf
    created_at    TEXT NOT NULL,             -- chrono::DateTime<Utc> as TEXT
    last_modified TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS tags (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE
);

CREATE TABLE IF NOT EXISTS archive_tags (
    archive_id BLOB NOT NULL,
    tag_id     INTEGER NOT NULL,
    PRIMARY KEY (archive_id, tag_id),
    FOREIGN KEY (archive_id) REFERENCES archives(id) ON DELETE CASCADE,
    FOREIGN KEY (tag_id)     REFERENCES tags(id)     ON DELETE CASCADE
);
