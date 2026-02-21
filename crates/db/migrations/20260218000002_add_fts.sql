-- Create FTS5 virtual table for full-text search
CREATE VIRTUAL TABLE IF NOT EXISTS archives_fts USING fts5(
  title,
  url,
  notes,
  content='archives',
  content_rowid='rowid'
);

-- Populate FTS table with existing data
INSERT INTO archives_fts(rowid, title, url, notes)
SELECT rowid, title, url, notes FROM archives;

-- Triggers to keep FTS in sync
CREATE TRIGGER IF NOT EXISTS archives_ai AFTER INSERT ON archives BEGIN
  INSERT INTO archives_fts(rowid, title, url, notes)
  VALUES (new.rowid, new.title, new.url, new.notes);
END;

CREATE TRIGGER IF NOT EXISTS archives_ad AFTER DELETE ON archives BEGIN
  INSERT INTO archives_fts(archives_fts, rowid, title, url, notes)
  VALUES ('delete', old.rowid, old.title, old.url, old.notes);
END;

CREATE TRIGGER IF NOT EXISTS archives_au AFTER UPDATE ON archives BEGIN
  INSERT INTO archives_fts(archives_fts, rowid, title, url, notes)
  VALUES ('delete', old.rowid, old.title, old.url, old.notes);
  INSERT INTO archives_fts(rowid, title, url, notes)
  VALUES (new.rowid, new.title, new.url, new.notes);
END;
