-- Create projects table
CREATE TABLE IF NOT EXISTS projects (
  id   INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE,
  description TEXT,
  created_at TEXT NOT NULL  -- RFC3339
);

-- Join table for archive-project relationship
CREATE TABLE IF NOT EXISTS archive_projects (
  archive_id TEXT NOT NULL,
  project_id INTEGER NOT NULL,
  PRIMARY KEY (archive_id, project_id),
  FOREIGN KEY (archive_id) REFERENCES archives(id) ON DELETE CASCADE,
  FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_projects_name ON projects(name);
CREATE INDEX IF NOT EXISTS idx_archive_projects_project_id ON archive_projects(project_id);
