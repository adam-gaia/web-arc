PRAGMA foreign_keys = ON;

-- archives
CREATE TABLE IF NOT EXISTS archives (
  id            TEXT PRIMARY KEY, -- UUID as string
  title         TEXT NOT NULL,
  url           TEXT NOT NULL,
  notes         TEXT,
  path          TEXT NOT NULL,
  created_at    TEXT NOT NULL,     -- RFC3339
  last_modified TEXT NOT NULL,     -- RFC3339
  last_accessed TEXT              -- RFC3339 nullable
);

-- tags
CREATE TABLE IF NOT EXISTS tags (
  id   INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE
);

-- join table
CREATE TABLE IF NOT EXISTS archive_tags (
  archive_id TEXT NOT NULL,
  tag_id     INTEGER NOT NULL,
  PRIMARY KEY (archive_id, tag_id),
  FOREIGN KEY (archive_id) REFERENCES archives(id) ON DELETE CASCADE,
  FOREIGN KEY (tag_id)     REFERENCES tags(id)     ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_archives_title ON archives(title);
CREATE INDEX IF NOT EXISTS idx_archives_last_modified ON archives(last_modified);
CREATE INDEX IF NOT EXISTS idx_archives_last_accessed ON archives(last_accessed);
CREATE INDEX IF NOT EXISTS idx_tags_name ON tags(name);
CREATE INDEX IF NOT EXISTS idx_archive_tags_tag_id ON archive_tags(tag_id);

