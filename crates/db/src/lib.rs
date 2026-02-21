use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{
    QueryBuilder, Row, Sqlite, SqlitePool, Transaction,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use std::str::FromStr;
use std::{collections::HashMap, path::PathBuf};
use uuid::Uuid;

/// Parsed search query with optional modifiers.
/// Supports GitHub-style syntax: `url:github tag:rust title:tutorial notes:important content:keyword`
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SearchQuery {
    /// General text to search across all fields (FTS)
    pub text: Option<String>,
    /// URL must contain this substring (case-insensitive)
    pub url: Option<String>,
    /// Title must contain this substring (case-insensitive)
    pub title: Option<String>,
    /// Notes must contain this substring (case-insensitive)
    pub notes: Option<String>,
    /// Must have ALL of these tags
    pub tags: Vec<String>,
    /// Full-text content search (searches archived HTML content via ripgrep)
    pub content: Option<String>,
}

impl SearchQuery {
    /// Parse a search string with GitHub-style modifiers.
    /// Supported modifiers: url:, tag:, title:, notes:, content:
    /// Unmodified text becomes general full-text search.
    ///
    /// Examples:
    /// - `rust` → FTS for "rust"
    /// - `url:github` → URL contains "github"
    /// - `tag:rust tag:web` → has both tags
    /// - `tutorial url:github tag:rust` → FTS "tutorial" AND URL contains "github" AND has tag "rust"
    /// - `content:kubernetes` → Full-text search in archived page content
    pub fn parse(input: &str) -> Self {
        let mut query = SearchQuery::default();
        let mut general_terms = Vec::new();

        for token in input.split_whitespace() {
            if let Some(value) = token.strip_prefix("url:") {
                if !value.is_empty() {
                    query.url = Some(value.to_string());
                }
            } else if let Some(value) = token.strip_prefix("tag:") {
                if !value.is_empty() {
                    query.tags.push(value.to_string());
                }
            } else if let Some(value) = token.strip_prefix("title:") {
                if !value.is_empty() {
                    query.title = Some(value.to_string());
                }
            } else if let Some(value) = token.strip_prefix("notes:") {
                if !value.is_empty() {
                    query.notes = Some(value.to_string());
                }
            } else if let Some(value) = token.strip_prefix("content:") {
                if !value.is_empty() {
                    query.content = Some(value.to_string());
                }
            } else {
                general_terms.push(token);
            }
        }

        if !general_terms.is_empty() {
            query.text = Some(general_terms.join(" "));
        }

        query
    }

    /// Check if this query has any search criteria
    pub fn is_empty(&self) -> bool {
        self.text.is_none()
            && self.url.is_none()
            && self.title.is_none()
            && self.notes.is_none()
            && self.tags.is_empty()
            && self.content.is_none()
    }

    /// Check if this query requires content search (ripgrep)
    pub fn has_content_search(&self) -> bool {
        self.content.is_some()
    }
}

/// Payload used when creating/updating (no id or accessed/modified timestamps yet)
#[derive(Debug, Clone)]
pub struct NewArchive {
    pub title: String,
    pub url: String,
    pub path: PathBuf,
    pub tags: Vec<String>,
    pub timestamp: DateTime<Utc>,
}

/// Project for organizing archives into collections
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Row representation for Project
#[derive(Debug, Clone, sqlx::FromRow)]
struct ProjectRow {
    id: i64,
    name: String,
    description: Option<String>,
    created_at: String,
}

impl TryFrom<ProjectRow> for Project {
    type Error = chrono::ParseError;

    fn try_from(r: ProjectRow) -> Result<Self, Self::Error> {
        Ok(Project {
            id: r.id,
            name: r.name,
            description: r.description,
            created_at: DateTime::parse_from_rfc3339(&r.created_at)?.with_timezone(&Utc),
        })
    }
}

/// Full object as you use it in your app
#[derive(Debug, Clone)]
pub struct Archive {
    pub id: Uuid,
    pub title: String,
    pub url: String,
    pub notes: Option<String>,
    pub tags: Vec<String>,
    pub path: PathBuf,
    pub last_accessed: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub last_modified: DateTime<Utc>,
    pub view_count: i64,
}

// ---------- DB row representation (no tags) ----------

#[derive(Debug, Clone, sqlx::FromRow)]
struct ArchiveRow {
    id: String, // UUID stored as TEXT in SQLite
    title: String,
    url: String,
    notes: Option<String>,
    path: String,
    last_accessed: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    last_modified: DateTime<Utc>,
    view_count: i64,
}

/// Error type for ArchiveRow to Archive conversion
#[derive(Debug)]
pub struct ArchiveRowConversionError(uuid::Error);

impl std::fmt::Display for ArchiveRowConversionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Failed to parse UUID: {}", self.0)
    }
}

impl std::error::Error for ArchiveRowConversionError {}

impl TryFrom<ArchiveRow> for Archive {
    type Error = ArchiveRowConversionError;

    fn try_from(r: ArchiveRow) -> Result<Self, Self::Error> {
        Ok(Archive {
            id: Uuid::parse_str(&r.id).map_err(ArchiveRowConversionError)?,
            title: r.title,
            url: r.url,
            path: PathBuf::from(r.path),
            tags: Vec::new(), // filled later
            notes: r.notes,
            last_accessed: r.last_accessed,
            created_at: r.created_at,
            last_modified: r.last_modified,
            view_count: r.view_count,
        })
    }
}

/// Patch-style updates. Fields set to `Some(...)` will be updated.
/// For tags: `tags` being `Some(vec)` means "replace all tags with these".
#[derive(Debug, Default, Clone)]
pub struct ArchiveUpdate {
    pub title: Option<String>,
    pub url: Option<String>,
    pub notes: Option<Option<String>>,
    pub path: Option<PathBuf>,
    pub last_modified: Option<DateTime<Utc>>,
    pub last_accessed: Option<Option<DateTime<Utc>>>,
    pub tags: Option<Vec<String>>,
}

// ---------- Database wrapper ----------

#[derive(Debug, Clone)]
pub struct WebArcDB {
    pub pool: SqlitePool,
}

impl WebArcDB {
    pub async fn new(database_url: &str, max_connections: u32) -> Result<Self, sqlx::Error> {
        let opts = database_url
            .parse::<SqliteConnectOptions>()?
            .create_if_missing(true);

        let pool = SqlitePoolOptions::new()
            .max_connections(max_connections)
            .connect_with(opts)
            .await?;

        // enable FK constraints
        sqlx::query("PRAGMA foreign_keys = ON;")
            .execute(&pool)
            .await?;

        Ok(Self { pool })
    }

    pub async fn connect(database_url: &str) -> Result<Self, sqlx::Error> {
        Self::new(database_url, 5).await
    }

    /// Run database migrations
    pub async fn migrate(&self) -> Result<(), sqlx::migrate::MigrateError> {
        sqlx::migrate!("./migrations").run(&self.pool).await
    }

    // -------------------------
    // create new archive entry
    // -------------------------
    pub async fn create_archive(&self, mut archive: Archive) -> Result<Archive, sqlx::Error> {
        let mut tx = self.pool.begin().await?;

        // insert archive
        sqlx::query(
            r#"
            INSERT INTO archives (id, title, url, notes, path, created_at, last_modified, last_accessed)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(archive.id.to_string())
        .bind(&archive.title)
        .bind(&archive.url)
        .bind(&archive.notes)
        .bind(archive.path.to_string_lossy().to_string())
        .bind(archive.created_at.to_rfc3339())
        .bind(archive.last_modified.to_rfc3339())
        .bind(archive.last_accessed.as_ref().map(|dt| dt.to_rfc3339()))
        .execute(&mut *tx)
        .await?;

        // tags (upsert + join)
        self.replace_tags_tx(&mut tx, archive.id, &archive.tags)
            .await?;

        tx.commit().await?;
        Ok(archive)
    }

    // -------------------------
    // delete archive entry
    // -------------------------
    pub async fn delete_archive(&self, id: Uuid) -> Result<(), sqlx::Error> {
        // ON DELETE CASCADE handles archive_tags rows if FK is enabled.
        let res = sqlx::query("DELETE FROM archives WHERE id = ?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;

        if res.rows_affected() == 0 {
            // optional: treat as not-found error if you want
        }
        Ok(())
    }

    // -------------------------
    // update fields on existing
    // -------------------------
    pub async fn update_archive(&self, id: Uuid, patch: ArchiveUpdate) -> Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;

        // build dynamic UPDATE based on provided fields
        let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("UPDATE archives SET ");
        let mut needs_comma = false;

        macro_rules! push_field {
            ($field:expr, $col:literal) => {
                if let Some(v) = $field {
                    if needs_comma {
                        qb.push(", ");
                    }
                    qb.push(concat!($col, " = ")).push_bind(v);
                    needs_comma = true;
                }
            };
        }

        push_field!(patch.title, "title");
        push_field!(patch.url, "url");
        push_field!(patch.notes, "notes");

        if let Some(v) = patch.path {
            if needs_comma {
                qb.push(", ");
            }
            qb.push("path = ")
                .push_bind(v.to_string_lossy().to_string());
            needs_comma = true;
        }

        if let Some(v) = patch.last_modified {
            if needs_comma {
                qb.push(", ");
            }
            qb.push("last_modified = ").push_bind(v.to_rfc3339());
            needs_comma = true;
        }

        if let Some(v) = patch.last_accessed {
            if needs_comma {
                qb.push(", ");
            }
            qb.push("last_accessed = ")
                .push_bind(v.map(|dt| dt.to_rfc3339()));
            needs_comma = true;
        }

        if needs_comma {
            qb.push(" WHERE id = ").push_bind(id.to_string());
            let res = qb.build().execute(&mut *tx).await?;
            if res.rows_affected() == 0 {
                // optional: handle not-found
            }
        }

        // tags: replace if provided
        if let Some(tags) = patch.tags {
            self.replace_tags_tx(&mut tx, id, &tags).await?;
        }

        tx.commit().await?;
        Ok(())
    }

    // -------------------------
    // search by title
    // -------------------------
    pub async fn search_by_title(
        &self,
        needle: &str,
        limit: u32,
    ) -> Result<Vec<Archive>, sqlx::Error> {
        let like = format!("%{}%", needle);

        let rows: Vec<ArchiveRow> = sqlx::query_as(
            r#"
            SELECT id, title, url, notes, path, created_at, last_modified, last_accessed, view_count
            FROM archives
            WHERE title LIKE ?
            ORDER BY last_modified DESC
            LIMIT ?
            "#,
        )
        .bind(like)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;

        self.rows_with_tags(rows).await
    }

    // -------------------------
    // search by tag(s)
    //
    // This matches ALL provided tags (set intersection).
    // For "match any", see the note after the code.
    // -------------------------
    pub async fn search_by_tags(
        &self,
        tags: &[String],
        limit: u32,
    ) -> Result<Vec<Archive>, sqlx::Error> {
        if tags.is_empty() {
            return Ok(vec![]);
        }

        // SELECT archives that have ALL tags
        // GROUP BY archive_id HAVING COUNT(DISTINCT tag_name)=tags.len()
        let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(
            r#"
            SELECT a.id, a.title, a.url, a.notes, a.path, a.created_at, a.last_modified, a.last_accessed, a.view_count
            FROM archives a
            JOIN archive_tags at ON at.archive_id = a.id
            JOIN tags t ON t.id = at.tag_id
            WHERE t.name IN (
            "#,
        );

        {
            let mut in_sep = qb.separated(", ");
            for t in tags {
                in_sep.push_bind(t);
            }
        }

        qb.push(
            r#")
            GROUP BY a.id
            HAVING COUNT(DISTINCT t.name) = "#,
        )
        .push_bind(tags.len() as i64)
        .push(" ORDER BY a.last_modified DESC LIMIT ")
        .push_bind(limit as i64);

        let rows: Vec<ArchiveRow> = qb.build_query_as().fetch_all(&self.pool).await?;
        self.rows_with_tags(rows).await
    }

    // -------------------------
    // get last N modified entries
    // -------------------------
    pub async fn last_modified(&self, n: u32) -> Result<Vec<Archive>, sqlx::Error> {
        let rows: Vec<ArchiveRow> = sqlx::query_as(
            r#"
            SELECT id, title, url, notes, path, created_at, last_modified, last_accessed, view_count
            FROM archives
            ORDER BY last_modified DESC
            LIMIT ?
            "#,
        )
        .bind(n as i64)
        .fetch_all(&self.pool)
        .await?;

        self.rows_with_tags(rows).await
    }

    // -------------------------
    // get N most recently saved (created_at DESC)
    // -------------------------
    pub async fn get_recent_archives(&self, n: u32) -> Result<Vec<Archive>, sqlx::Error> {
        self.get_recent_archives_paged(n, 0).await
    }

    // -------------------------
    // get recent archives with pagination
    // -------------------------
    pub async fn get_recent_archives_paged(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<Archive>, sqlx::Error> {
        let rows: Vec<ArchiveRow> = sqlx::query_as(
            r#"
            SELECT id, title, url, notes, path, created_at, last_modified, last_accessed, view_count
            FROM archives
            ORDER BY created_at DESC
            LIMIT ? OFFSET ?
            "#,
        )
        .bind(limit as i64)
        .bind(offset as i64)
        .fetch_all(&self.pool)
        .await?;

        self.rows_with_tags(rows).await
    }

    // -------------------------
    // get N least recently accessed (forgotten pages)
    // NULL last_accessed comes first (never accessed)
    // -------------------------
    pub async fn get_forgotten_archives(&self, n: u32) -> Result<Vec<Archive>, sqlx::Error> {
        self.get_forgotten_archives_paged(n, 0).await
    }

    // -------------------------
    // get forgotten archives with pagination
    // -------------------------
    pub async fn get_forgotten_archives_paged(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<Archive>, sqlx::Error> {
        let rows: Vec<ArchiveRow> = sqlx::query_as(
            r#"
            SELECT id, title, url, notes, path, created_at, last_modified, last_accessed, view_count
            FROM archives
            ORDER BY last_accessed IS NOT NULL, last_accessed ASC
            LIMIT ? OFFSET ?
            "#,
        )
        .bind(limit as i64)
        .bind(offset as i64)
        .fetch_all(&self.pool)
        .await?;

        self.rows_with_tags(rows).await
    }

    // -------------------------
    // get a random archive
    // -------------------------
    pub async fn get_random_archive(&self) -> Result<Option<Archive>, sqlx::Error> {
        let row: Option<ArchiveRow> = sqlx::query_as(
            r#"
            SELECT id, title, url, notes, path, created_at, last_modified, last_accessed, view_count
            FROM archives
            ORDER BY RANDOM()
            LIMIT 1
            "#,
        )
        .fetch_optional(&self.pool)
        .await?;

        match row {
            Some(r) => {
                let mut archive =
                    Archive::try_from(r).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
                let tags_map = self.fetch_tags_for_archives(&[archive.id]).await?;
                archive.tags = tags_map.get(&archive.id).cloned().unwrap_or_default();
                Ok(Some(archive))
            }
            None => Ok(None),
        }
    }

    // -------------------------
    // get N most recently accessed
    // -------------------------
    pub async fn most_recently_accessed(&self, n: u32) -> Result<Vec<Archive>, sqlx::Error> {
        let rows: Vec<ArchiveRow> = sqlx::query_as(
            r#"
            SELECT id, title, url, notes, path, created_at, last_modified, last_accessed, view_count
            FROM archives
            WHERE last_accessed IS NOT NULL
            ORDER BY last_accessed DESC
            LIMIT ?
            "#,
        )
        .bind(n as i64)
        .fetch_all(&self.pool)
        .await?;

        self.rows_with_tags(rows).await
    }

    // -------------------------
    // get all entries never accessed
    // -------------------------
    pub async fn never_accessed(&self) -> Result<Vec<Archive>, sqlx::Error> {
        let rows: Vec<ArchiveRow> = sqlx::query_as(
            r#"
            SELECT id, title, url, notes, path, created_at, last_modified, last_accessed, view_count
            FROM archives
            WHERE last_accessed IS NULL
            ORDER BY last_modified DESC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        self.rows_with_tags(rows).await
    }

    // -------------------------
    // get archive by file path
    // -------------------------
    pub async fn get_by_path(
        &self,
        path: &std::path::Path,
    ) -> Result<Option<Archive>, sqlx::Error> {
        let path_str = path.to_string_lossy().to_string();
        let row: Option<ArchiveRow> = sqlx::query_as(
            r#"
            SELECT id, title, url, notes, path, created_at, last_modified, last_accessed, view_count
            FROM archives
            WHERE path = ?
            LIMIT 1
            "#,
        )
        .bind(&path_str)
        .fetch_optional(&self.pool)
        .await?;

        match row {
            Some(r) => {
                let mut archive =
                    Archive::try_from(r).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
                let tags_map = self.fetch_tags_for_archives(&[archive.id]).await?;
                archive.tags = tags_map.get(&archive.id).cloned().unwrap_or_default();
                Ok(Some(archive))
            }
            None => Ok(None),
        }
    }

    // -------------------------
    // get archive by URL
    // -------------------------
    pub async fn get_by_url(&self, url: &str) -> Result<Option<Archive>, sqlx::Error> {
        let row: Option<ArchiveRow> = sqlx::query_as(
            r#"
            SELECT id, title, url, notes, path, created_at, last_modified, last_accessed, view_count
            FROM archives
            WHERE url = ?
            LIMIT 1
            "#,
        )
        .bind(url)
        .fetch_optional(&self.pool)
        .await?;

        match row {
            Some(r) => {
                let mut archive =
                    Archive::try_from(r).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
                let tags_map = self.fetch_tags_for_archives(&[archive.id]).await?;
                archive.tags = tags_map.get(&archive.id).cloned().unwrap_or_default();
                Ok(Some(archive))
            }
            None => Ok(None),
        }
    }

    // -------------------------
    // get archive by ID
    // -------------------------
    pub async fn get_by_id(&self, id: Uuid) -> Result<Option<Archive>, sqlx::Error> {
        let row: Option<ArchiveRow> = sqlx::query_as(
            r#"
            SELECT id, title, url, notes, path, created_at, last_modified, last_accessed, view_count
            FROM archives
            WHERE id = ?
            LIMIT 1
            "#,
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;

        match row {
            Some(r) => {
                let mut archive =
                    Archive::try_from(r).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
                let tags_map = self.fetch_tags_for_archives(&[archive.id]).await?;
                archive.tags = tags_map.get(&archive.id).cloned().unwrap_or_default();
                Ok(Some(archive))
            }
            None => Ok(None),
        }
    }

    // -------------------------
    // project CRUD operations
    // -------------------------

    /// Create a new project
    pub async fn create_project(
        &self,
        name: &str,
        description: Option<&str>,
    ) -> Result<Project, sqlx::Error> {
        let created_at = Utc::now();
        let id = sqlx::query_scalar(
            r#"
            INSERT INTO projects (name, description, created_at)
            VALUES (?, ?, ?)
            RETURNING id
            "#,
        )
        .bind(name)
        .bind(description)
        .bind(created_at.to_rfc3339())
        .fetch_one(&self.pool)
        .await?;

        Ok(Project {
            id,
            name: name.to_string(),
            description: description.map(String::from),
            created_at,
        })
    }

    /// Delete a project by ID
    pub async fn delete_project(&self, id: i64) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM projects WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// List all projects
    pub async fn list_projects(&self) -> Result<Vec<Project>, sqlx::Error> {
        let rows: Vec<ProjectRow> = sqlx::query_as(
            r#"
            SELECT id, name, description, created_at
            FROM projects
            ORDER BY name
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|r| Project::try_from(r).map_err(|e| sqlx::Error::Decode(Box::new(e))))
            .collect()
    }

    /// Get project by ID
    pub async fn get_project(&self, id: i64) -> Result<Option<Project>, sqlx::Error> {
        let row: Option<ProjectRow> = sqlx::query_as(
            r#"
            SELECT id, name, description, created_at
            FROM projects
            WHERE id = ?
            "#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;

        match row {
            Some(r) => Ok(Some(
                Project::try_from(r).map_err(|e| sqlx::Error::Decode(Box::new(e)))?,
            )),
            None => Ok(None),
        }
    }

    /// Add an archive to a project
    pub async fn add_archive_to_project(
        &self,
        archive_id: Uuid,
        project_id: i64,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT OR IGNORE INTO archive_projects (archive_id, project_id) VALUES (?, ?)",
        )
        .bind(archive_id.to_string())
        .bind(project_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Remove an archive from a project
    pub async fn remove_archive_from_project(
        &self,
        archive_id: Uuid,
        project_id: i64,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM archive_projects WHERE archive_id = ? AND project_id = ?")
            .bind(archive_id.to_string())
            .bind(project_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Search archives by project ID
    pub async fn search_by_project(
        &self,
        project_id: i64,
        limit: u32,
    ) -> Result<Vec<Archive>, sqlx::Error> {
        let rows: Vec<ArchiveRow> = sqlx::query_as(
            r#"
            SELECT a.id, a.title, a.url, a.notes, a.path, a.created_at, a.last_modified, a.last_accessed, a.view_count
            FROM archives a
            JOIN archive_projects ap ON ap.archive_id = a.id
            WHERE ap.project_id = ?
            ORDER BY a.created_at DESC
            LIMIT ?
            "#,
        )
        .bind(project_id)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;

        self.rows_with_tags(rows).await
    }

    /// Get projects for an archive
    pub async fn get_archive_projects(
        &self,
        archive_id: Uuid,
    ) -> Result<Vec<Project>, sqlx::Error> {
        let rows: Vec<ProjectRow> = sqlx::query_as(
            r#"
            SELECT p.id, p.name, p.description, p.created_at
            FROM projects p
            JOIN archive_projects ap ON ap.project_id = p.id
            WHERE ap.archive_id = ?
            ORDER BY p.name
            "#,
        )
        .bind(archive_id.to_string())
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|r| Project::try_from(r).map_err(|e| sqlx::Error::Decode(Box::new(e))))
            .collect()
    }

    // -------------------------
    // list all unique tags
    // -------------------------
    pub async fn list_all_tags(&self) -> Result<Vec<String>, sqlx::Error> {
        let tags: Vec<(String,)> = sqlx::query_as(
            r#"
            SELECT DISTINCT t.name
            FROM tags t
            JOIN archive_tags at ON at.tag_id = t.id
            ORDER BY t.name
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        Ok(tags.into_iter().map(|(name,)| name).collect())
    }

    // -------------------------
    // full-text search
    // -------------------------
    pub async fn full_text_search(
        &self,
        query: &str,
        limit: u32,
    ) -> Result<Vec<Archive>, sqlx::Error> {
        // FTS5 match syntax - wrap in quotes for phrase search if contains spaces
        let fts_query = if query.contains(' ') {
            format!("\"{}\"", query.replace('"', "\"\""))
        } else {
            format!("{}*", query) // Prefix match for single words
        };

        let rows: Vec<ArchiveRow> = sqlx::query_as(
            r#"
            SELECT a.id, a.title, a.url, a.notes, a.path, a.created_at, a.last_modified, a.last_accessed, a.view_count
            FROM archives a
            JOIN archives_fts fts ON a.rowid = fts.rowid
            WHERE archives_fts MATCH ?
            ORDER BY rank
            LIMIT ?
            "#,
        )
        .bind(&fts_query)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;

        self.rows_with_tags(rows).await
    }

    // -------------------------
    // advanced search with modifiers
    // -------------------------
    pub async fn advanced_search(
        &self,
        query: &SearchQuery,
        limit: u32,
    ) -> Result<Vec<Archive>, sqlx::Error> {
        if query.is_empty() {
            return self.get_recent_archives(limit).await;
        }

        // We need to build the query dynamically based on which filters are present
        let use_fts = query.text.is_some();
        let use_tags = !query.tags.is_empty();

        // Build base SELECT
        let mut sql = String::from(
            "SELECT a.id, a.title, a.url, a.notes, a.path, a.created_at, a.last_modified, a.last_accessed, a.view_count FROM archives a ",
        );

        // Add JOINs
        if use_fts {
            sql.push_str("JOIN archives_fts fts ON a.rowid = fts.rowid ");
        }
        if use_tags {
            sql.push_str(
                "JOIN archive_tags at ON at.archive_id = a.id JOIN tags t ON t.id = at.tag_id ",
            );
        }

        // Build WHERE conditions
        let mut where_parts: Vec<String> = Vec::new();

        if use_fts {
            where_parts.push("archives_fts MATCH ?".to_string());
        }

        if use_tags {
            let placeholders: Vec<&str> = query.tags.iter().map(|_| "?").collect();
            where_parts.push(format!("t.name IN ({})", placeholders.join(", ")));
        }

        if query.url.is_some() {
            where_parts.push("a.url LIKE ?".to_string());
        }

        if query.title.is_some() {
            where_parts.push("a.title LIKE ?".to_string());
        }

        if query.notes.is_some() {
            where_parts.push("a.notes LIKE ?".to_string());
        }

        if !where_parts.is_empty() {
            sql.push_str("WHERE ");
            sql.push_str(&where_parts.join(" AND "));
        }

        // Add GROUP BY for tag filtering
        if use_tags {
            sql.push_str(&format!(
                " GROUP BY a.id HAVING COUNT(DISTINCT t.name) = {}",
                query.tags.len()
            ));
        }

        // Add ORDER BY and LIMIT
        if use_fts {
            sql.push_str(" ORDER BY rank LIMIT ?");
        } else {
            sql.push_str(" ORDER BY a.created_at DESC LIMIT ?");
        }

        // Now bind parameters in order
        let mut db_query = sqlx::query_as::<_, ArchiveRow>(&sql);

        // 1. FTS query (if present)
        if let Some(text) = &query.text {
            let fts_query = if text.contains(' ') {
                format!("\"{}\"", text.replace('"', "\"\""))
            } else {
                format!("{}*", text)
            };
            db_query = db_query.bind(fts_query);
        }

        // 2. Tag values (if present)
        for tag in &query.tags {
            db_query = db_query.bind(tag.clone());
        }

        // 3. URL LIKE (if present)
        if let Some(url) = &query.url {
            db_query = db_query.bind(format!("%{}%", url));
        }

        // 4. Title LIKE (if present)
        if let Some(title) = &query.title {
            db_query = db_query.bind(format!("%{}%", title));
        }

        // 5. Notes LIKE (if present)
        if let Some(notes) = &query.notes {
            db_query = db_query.bind(format!("%{}%", notes));
        }

        // 6. Limit
        db_query = db_query.bind(limit as i64);

        let rows = db_query.fetch_all(&self.pool).await?;
        self.rows_with_tags(rows).await
    }

    // -------------------------
    // get archives with sorting
    // -------------------------
    pub async fn get_archives_sorted(
        &self,
        sort_by: &str,
        ascending: bool,
        limit: u32,
    ) -> Result<Vec<Archive>, sqlx::Error> {
        // Whitelist allowed sort columns
        let sort_column = match sort_by {
            "title" => "title",
            "created_at" => "created_at",
            "last_modified" => "last_modified",
            "last_accessed" => "last_accessed",
            "url" => "url",
            _ => "created_at", // default
        };

        let order = if ascending { "ASC" } else { "DESC" };

        // Use format! because we can't bind column names
        let sql = format!(
            r#"
            SELECT id, title, url, notes, path, created_at, last_modified, last_accessed, view_count
            FROM archives
            ORDER BY {} {}
            LIMIT ?
            "#,
            sort_column, order
        );

        let rows: Vec<ArchiveRow> = sqlx::query_as(&sql)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?;

        self.rows_with_tags(rows).await
    }

    // -------------------------
    // increment view count and update last_accessed
    // -------------------------
    pub async fn increment_view_count(&self, id: Uuid) -> Result<(), sqlx::Error> {
        let now = Utc::now();
        sqlx::query(
            r#"
            UPDATE archives
            SET view_count = view_count + 1, last_accessed = ?
            WHERE id = ?
            "#,
        )
        .bind(now.to_rfc3339())
        .bind(id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    // -------------------------
    // get N most viewed archives
    // -------------------------
    pub async fn get_most_viewed(&self, n: u32) -> Result<Vec<Archive>, sqlx::Error> {
        self.get_most_viewed_paged(n, 0).await
    }

    // -------------------------
    // get most viewed archives with pagination
    // -------------------------
    pub async fn get_most_viewed_paged(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<Archive>, sqlx::Error> {
        let rows: Vec<ArchiveRow> = sqlx::query_as(
            r#"
            SELECT id, title, url, notes, path, created_at, last_modified, last_accessed, view_count
            FROM archives
            WHERE view_count > 0
            ORDER BY view_count DESC
            LIMIT ? OFFSET ?
            "#,
        )
        .bind(limit as i64)
        .bind(offset as i64)
        .fetch_all(&self.pool)
        .await?;

        self.rows_with_tags(rows).await
    }

    // -------------------------
    // count methods for pagination
    // -------------------------

    /// Count total number of archives
    pub async fn count_all_archives(&self) -> Result<i64, sqlx::Error> {
        let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM archives")
            .fetch_one(&self.pool)
            .await?;
        Ok(count.0)
    }

    /// Count archives with view_count > 0 (for most viewed pagination)
    pub async fn count_most_viewed(&self) -> Result<i64, sqlx::Error> {
        let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM archives WHERE view_count > 0")
            .fetch_one(&self.pool)
            .await?;
        Ok(count.0)
    }

    // -------------------------
    // get all archives with pagination
    // -------------------------
    pub async fn get_all_archives_paged(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<Archive>, sqlx::Error> {
        let rows: Vec<ArchiveRow> = sqlx::query_as(
            r#"
            SELECT id, title, url, notes, path, created_at, last_modified, last_accessed, view_count
            FROM archives
            ORDER BY created_at DESC
            LIMIT ? OFFSET ?
            "#,
        )
        .bind(limit as i64)
        .bind(offset as i64)
        .fetch_all(&self.pool)
        .await?;

        self.rows_with_tags(rows).await
    }

    // ===== helpers =====

    async fn replace_tags_tx(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        archive_id: Uuid,
        tags: &[String],
    ) -> Result<(), sqlx::Error> {
        // remove existing links
        sqlx::query("DELETE FROM archive_tags WHERE archive_id = ?")
            .bind(archive_id.to_string())
            .execute(&mut **tx)
            .await?;

        if tags.is_empty() {
            return Ok(());
        }

        // upsert tags into tags table
        for tag in tags {
            sqlx::query("INSERT INTO tags (name) VALUES (?) ON CONFLICT(name) DO NOTHING")
                .bind(tag)
                .execute(&mut **tx)
                .await?;
        }

        // link tags
        for tag in tags {
            let tag_id: i64 = sqlx::query_scalar("SELECT id FROM tags WHERE name = ?")
                .bind(tag)
                .fetch_one(&mut **tx)
                .await?;

            sqlx::query("INSERT OR IGNORE INTO archive_tags (archive_id, tag_id) VALUES (?, ?)")
                .bind(archive_id.to_string())
                .bind(tag_id)
                .execute(&mut **tx)
                .await?;
        }

        Ok(())
    }

    async fn rows_with_tags(&self, rows: Vec<ArchiveRow>) -> Result<Vec<Archive>, sqlx::Error> {
        let mut archives = Vec::with_capacity(rows.len());
        let mut ids = Vec::with_capacity(rows.len());

        for r in rows {
            let a = Archive::try_from(r).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
            ids.push(a.id);
            archives.push(a);
        }

        let tags_map = self.fetch_tags_for_archives(&ids).await?;
        for a in &mut archives {
            a.tags = tags_map.get(&a.id).cloned().unwrap_or_default();
        }

        Ok(archives)
    }

    async fn fetch_tags_for_archives(
        &self,
        ids: &[Uuid],
    ) -> Result<HashMap<Uuid, Vec<String>>, sqlx::Error> {
        let mut map: HashMap<Uuid, Vec<String>> = HashMap::new();
        if ids.is_empty() {
            return Ok(map);
        }

        let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(
            r#"
            SELECT at.archive_id AS archive_id, t.name AS tag_name
            FROM archive_tags at
            JOIN tags t ON t.id = at.tag_id
            WHERE at.archive_id IN (
            "#,
        );

        {
            let mut in_sep = qb.separated(", ");
            for id in ids {
                in_sep.push_bind(id.to_string());
            }
        }
        qb.push(") ORDER BY t.name");

        let rows = qb.build().fetch_all(&self.pool).await?;
        for row in rows {
            let archive_id: String = row.try_get("archive_id")?;
            let tag_name: String = row.try_get("tag_name")?;
            let uuid = Uuid::parse_str(&archive_id).expect("invalid uuid in join table");
            map.entry(uuid).or_default().push(tag_name);
        }

        Ok(map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ==========================================
    // SearchQuery parser tests
    // ==========================================

    #[test]
    fn test_parse_simple_text() {
        let q = SearchQuery::parse("hello world");
        assert_eq!(q.text, Some("hello world".to_string()));
        assert!(q.url.is_none());
        assert!(q.tags.is_empty());
    }

    #[test]
    fn test_parse_url_modifier() {
        let q = SearchQuery::parse("url:github");
        assert!(q.text.is_none());
        assert_eq!(q.url, Some("github".to_string()));
    }

    #[test]
    fn test_parse_tag_modifier() {
        let q = SearchQuery::parse("tag:rust tag:web");
        assert!(q.text.is_none());
        assert_eq!(q.tags, vec!["rust", "web"]);
    }

    #[test]
    fn test_parse_mixed() {
        let q = SearchQuery::parse("tutorial url:github tag:rust");
        assert_eq!(q.text, Some("tutorial".to_string()));
        assert_eq!(q.url, Some("github".to_string()));
        assert_eq!(q.tags, vec!["rust"]);
    }

    #[test]
    fn test_parse_title_modifier() {
        let q = SearchQuery::parse("title:introduction");
        assert_eq!(q.title, Some("introduction".to_string()));
    }

    #[test]
    fn test_parse_notes_modifier() {
        let q = SearchQuery::parse("notes:important");
        assert_eq!(q.notes, Some("important".to_string()));
    }

    #[test]
    fn test_is_empty() {
        let q = SearchQuery::default();
        assert!(q.is_empty());

        let q = SearchQuery::parse("hello");
        assert!(!q.is_empty());
    }

    #[test]
    fn test_parse_empty_modifier_ignored() {
        let q = SearchQuery::parse("tag: url:");
        assert!(q.is_empty());
    }

    #[test]
    fn test_parse_all_modifiers() {
        let q = SearchQuery::parse("general url:example.com title:hello notes:test tag:a tag:b");
        assert_eq!(q.text, Some("general".to_string()));
        assert_eq!(q.url, Some("example.com".to_string()));
        assert_eq!(q.title, Some("hello".to_string()));
        assert_eq!(q.notes, Some("test".to_string()));
        assert_eq!(q.tags, vec!["a", "b"]);
    }

    async fn test_db() -> WebArcDB {
        let db = WebArcDB::new("sqlite::memory:", 1).await.unwrap();
        sqlx::migrate!("./migrations").run(&db.pool).await.unwrap();
        db
    }

    fn sample_archive() -> Archive {
        Archive {
            id: Uuid::new_v4(),
            title: "Test Page".to_string(),
            url: "https://example.com/test".to_string(),
            notes: Some("Test notes".to_string()),
            tags: vec!["rust".to_string(), "test".to_string()],
            path: PathBuf::from("/archive/example.com/test.html"),
            last_accessed: None,
            created_at: Utc::now(),
            last_modified: Utc::now(),
            view_count: 0,
        }
    }

    #[tokio::test]
    async fn test_create_and_retrieve_archive() {
        let db = test_db().await;
        let archive = sample_archive();
        let id = archive.id;

        db.create_archive(archive.clone()).await.unwrap();

        let results = db.search_by_title("Test", 10).await.unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, id);
        assert_eq!(results[0].title, "Test Page");
    }

    #[tokio::test]
    async fn test_tags_persisted() {
        let db = test_db().await;
        let archive = sample_archive();

        db.create_archive(archive).await.unwrap();

        let results = db.search_by_tags(&["rust".to_string()], 10).await.unwrap();
        assert_eq!(results.len(), 1);
        assert!(results[0].tags.contains(&"rust".to_string()));
        assert!(results[0].tags.contains(&"test".to_string()));
    }

    #[tokio::test]
    async fn test_search_by_multiple_tags() {
        let db = test_db().await;

        let mut a1 = sample_archive();
        a1.tags = vec!["rust".to_string(), "web".to_string()];
        db.create_archive(a1).await.unwrap();

        let mut a2 = sample_archive();
        a2.id = Uuid::new_v4();
        a2.url = "https://example.com/other".to_string();
        a2.tags = vec!["rust".to_string()];
        db.create_archive(a2).await.unwrap();

        // Search for both tags - should only match a1
        let results = db
            .search_by_tags(&["rust".to_string(), "web".to_string()], 10)
            .await
            .unwrap();
        assert_eq!(results.len(), 1);
        assert!(results[0].tags.contains(&"web".to_string()));
    }

    #[tokio::test]
    async fn test_update_archive() {
        let db = test_db().await;
        let archive = sample_archive();
        let id = archive.id;

        db.create_archive(archive).await.unwrap();

        db.update_archive(
            id,
            ArchiveUpdate {
                title: Some("Updated Title".to_string()),
                tags: Some(vec!["new-tag".to_string()]),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let results = db.search_by_title("Updated", 10).await.unwrap();
        assert_eq!(results[0].title, "Updated Title");
        assert_eq!(results[0].tags, vec!["new-tag".to_string()]);
    }

    #[tokio::test]
    async fn test_delete_archive() {
        let db = test_db().await;
        let archive = sample_archive();
        let id = archive.id;

        db.create_archive(archive).await.unwrap();
        db.delete_archive(id).await.unwrap();

        let results = db.search_by_title("Test", 10).await.unwrap();
        assert!(results.is_empty());
    }

    #[tokio::test]
    async fn test_get_by_url() {
        let db = test_db().await;
        let archive = sample_archive();
        let url = archive.url.clone();

        db.create_archive(archive).await.unwrap();

        let result = db.get_by_url(&url).await.unwrap();
        assert!(result.is_some());
        assert_eq!(result.unwrap().url, url);
    }

    #[tokio::test]
    async fn test_get_by_url_not_found() {
        let db = test_db().await;
        let result = db.get_by_url("https://nonexistent.com").await.unwrap();
        assert!(result.is_none());
    }

    #[tokio::test]
    async fn test_last_modified_ordering() {
        let db = test_db().await;

        for i in 0..5 {
            let mut a = sample_archive();
            a.id = Uuid::new_v4();
            a.title = format!("Page {}", i);
            a.url = format!("https://example.com/page{}", i);
            a.last_modified = Utc::now() + chrono::Duration::seconds(i as i64);
            db.create_archive(a).await.unwrap();
        }

        let results = db.last_modified(3).await.unwrap();
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].title, "Page 4"); // Most recent first
    }

    #[tokio::test]
    async fn test_never_accessed() {
        let db = test_db().await;

        // Create archive with no last_accessed
        let a1 = sample_archive();
        db.create_archive(a1).await.unwrap();

        // Create archive with last_accessed set
        let mut a2 = sample_archive();
        a2.id = Uuid::new_v4();
        a2.url = "https://example.com/accessed".to_string();
        a2.last_accessed = Some(Utc::now());
        db.create_archive(a2).await.unwrap();

        let results = db.never_accessed().await.unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].url, "https://example.com/test");
    }

    #[tokio::test]
    async fn test_get_recent_archives() {
        let db = test_db().await;

        for i in 0..5 {
            let mut a = sample_archive();
            a.id = Uuid::new_v4();
            a.title = format!("Page {}", i);
            a.url = format!("https://example.com/page{}", i);
            a.created_at = Utc::now() + chrono::Duration::seconds(i as i64);
            db.create_archive(a).await.unwrap();
        }

        let results = db.get_recent_archives(3).await.unwrap();
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].title, "Page 4"); // Most recent first
        assert_eq!(results[1].title, "Page 3");
        assert_eq!(results[2].title, "Page 2");
    }

    #[tokio::test]
    async fn test_get_forgotten_archives() {
        let db = test_db().await;

        // Create archives with varying last_accessed times
        for i in 0..3 {
            let mut a = sample_archive();
            a.id = Uuid::new_v4();
            a.title = format!("Accessed {}", i);
            a.url = format!("https://example.com/accessed{}", i);
            a.last_accessed = Some(Utc::now() + chrono::Duration::seconds(i as i64));
            db.create_archive(a).await.unwrap();
        }

        // Create archives with no last_accessed (never accessed)
        for i in 0..2 {
            let mut a = sample_archive();
            a.id = Uuid::new_v4();
            a.title = format!("Never {}", i);
            a.url = format!("https://example.com/never{}", i);
            a.last_accessed = None;
            db.create_archive(a).await.unwrap();
        }

        let results = db.get_forgotten_archives(4).await.unwrap();
        assert_eq!(results.len(), 4);
        // Never accessed should come first
        assert!(results[0].title.starts_with("Never"));
        assert!(results[1].title.starts_with("Never"));
        // Then oldest accessed
        assert_eq!(results[2].title, "Accessed 0");
        assert_eq!(results[3].title, "Accessed 1");
    }

    #[tokio::test]
    async fn test_get_random_archive() {
        let db = test_db().await;

        // Empty database should return None
        let result = db.get_random_archive().await.unwrap();
        assert!(result.is_none());

        // Add some archives
        for i in 0..3 {
            let mut a = sample_archive();
            a.id = Uuid::new_v4();
            a.url = format!("https://example.com/page{}", i);
            db.create_archive(a).await.unwrap();
        }

        // Should return Some
        let result = db.get_random_archive().await.unwrap();
        assert!(result.is_some());
    }

    // ==========================================
    // Project CRUD tests
    // ==========================================

    #[tokio::test]
    async fn test_create_project() {
        let db = test_db().await;
        let project = db
            .create_project("Test Project", Some("A test project"))
            .await
            .unwrap();

        assert_eq!(project.name, "Test Project");
        assert_eq!(project.description, Some("A test project".to_string()));
        assert!(project.id > 0);
    }

    #[tokio::test]
    async fn test_create_project_without_description() {
        let db = test_db().await;
        let project = db.create_project("No Description", None).await.unwrap();

        assert_eq!(project.name, "No Description");
        assert_eq!(project.description, None);
    }

    #[tokio::test]
    async fn test_create_project_duplicate_name() {
        let db = test_db().await;
        db.create_project("Unique", None).await.unwrap();

        // Should fail with duplicate name
        let result = db.create_project("Unique", None).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_list_projects() {
        let db = test_db().await;
        db.create_project("Alpha", None).await.unwrap();
        db.create_project("Beta", None).await.unwrap();
        db.create_project("Gamma", None).await.unwrap();

        let projects = db.list_projects().await.unwrap();
        assert_eq!(projects.len(), 3);
        // Should be sorted by name
        assert_eq!(projects[0].name, "Alpha");
        assert_eq!(projects[1].name, "Beta");
        assert_eq!(projects[2].name, "Gamma");
    }

    #[tokio::test]
    async fn test_list_projects_empty() {
        let db = test_db().await;
        let projects = db.list_projects().await.unwrap();
        assert!(projects.is_empty());
    }

    #[tokio::test]
    async fn test_get_project() {
        let db = test_db().await;
        let created = db
            .create_project("Find Me", Some("Description"))
            .await
            .unwrap();

        let found = db.get_project(created.id).await.unwrap();
        assert!(found.is_some());
        let found = found.unwrap();
        assert_eq!(found.id, created.id);
        assert_eq!(found.name, "Find Me");
    }

    #[tokio::test]
    async fn test_get_project_not_found() {
        let db = test_db().await;
        let result = db.get_project(99999).await.unwrap();
        assert!(result.is_none());
    }

    #[tokio::test]
    async fn test_delete_project() {
        let db = test_db().await;
        let project = db.create_project("To Delete", None).await.unwrap();

        db.delete_project(project.id).await.unwrap();

        let result = db.get_project(project.id).await.unwrap();
        assert!(result.is_none());
    }

    // ==========================================
    // Archive-Project relationship tests
    // ==========================================

    #[tokio::test]
    async fn test_add_archive_to_project() {
        let db = test_db().await;
        let archive = sample_archive();
        let archive_id = archive.id;
        db.create_archive(archive).await.unwrap();

        let project = db.create_project("Test Project", None).await.unwrap();
        db.add_archive_to_project(archive_id, project.id)
            .await
            .unwrap();

        let archives = db.search_by_project(project.id, 10).await.unwrap();
        assert_eq!(archives.len(), 1);
        assert_eq!(archives[0].id, archive_id);
    }

    #[tokio::test]
    async fn test_add_archive_to_project_duplicate() {
        let db = test_db().await;
        let archive = sample_archive();
        let archive_id = archive.id;
        db.create_archive(archive).await.unwrap();

        let project = db.create_project("Test Project", None).await.unwrap();

        // Add twice should not error (INSERT OR IGNORE)
        db.add_archive_to_project(archive_id, project.id)
            .await
            .unwrap();
        db.add_archive_to_project(archive_id, project.id)
            .await
            .unwrap();

        let archives = db.search_by_project(project.id, 10).await.unwrap();
        assert_eq!(archives.len(), 1);
    }

    #[tokio::test]
    async fn test_remove_archive_from_project() {
        let db = test_db().await;
        let archive = sample_archive();
        let archive_id = archive.id;
        db.create_archive(archive).await.unwrap();

        let project = db.create_project("Test Project", None).await.unwrap();
        db.add_archive_to_project(archive_id, project.id)
            .await
            .unwrap();
        db.remove_archive_from_project(archive_id, project.id)
            .await
            .unwrap();

        let archives = db.search_by_project(project.id, 10).await.unwrap();
        assert!(archives.is_empty());
    }

    #[tokio::test]
    async fn test_search_by_project() {
        let db = test_db().await;

        let project1 = db.create_project("Project 1", None).await.unwrap();
        let project2 = db.create_project("Project 2", None).await.unwrap();

        // Create archives and assign to projects
        let mut a1 = sample_archive();
        a1.title = "Archive 1".to_string();
        db.create_archive(a1.clone()).await.unwrap();
        db.add_archive_to_project(a1.id, project1.id).await.unwrap();

        let mut a2 = sample_archive();
        a2.id = Uuid::new_v4();
        a2.url = "https://example.com/2".to_string();
        a2.title = "Archive 2".to_string();
        db.create_archive(a2.clone()).await.unwrap();
        db.add_archive_to_project(a2.id, project1.id).await.unwrap();

        let mut a3 = sample_archive();
        a3.id = Uuid::new_v4();
        a3.url = "https://example.com/3".to_string();
        a3.title = "Archive 3".to_string();
        db.create_archive(a3.clone()).await.unwrap();
        db.add_archive_to_project(a3.id, project2.id).await.unwrap();

        let p1_archives = db.search_by_project(project1.id, 10).await.unwrap();
        assert_eq!(p1_archives.len(), 2);

        let p2_archives = db.search_by_project(project2.id, 10).await.unwrap();
        assert_eq!(p2_archives.len(), 1);
        assert_eq!(p2_archives[0].title, "Archive 3");
    }

    #[tokio::test]
    async fn test_archive_multiple_projects() {
        let db = test_db().await;
        let archive = sample_archive();
        let archive_id = archive.id;
        db.create_archive(archive).await.unwrap();

        let project1 = db.create_project("Project 1", None).await.unwrap();
        let project2 = db.create_project("Project 2", None).await.unwrap();

        db.add_archive_to_project(archive_id, project1.id)
            .await
            .unwrap();
        db.add_archive_to_project(archive_id, project2.id)
            .await
            .unwrap();

        let projects = db.get_archive_projects(archive_id).await.unwrap();
        assert_eq!(projects.len(), 2);
    }

    #[tokio::test]
    async fn test_get_archive_projects() {
        let db = test_db().await;
        let archive = sample_archive();
        let archive_id = archive.id;
        db.create_archive(archive).await.unwrap();

        let project1 = db.create_project("Alpha Project", None).await.unwrap();
        let project2 = db.create_project("Beta Project", None).await.unwrap();

        db.add_archive_to_project(archive_id, project1.id)
            .await
            .unwrap();
        db.add_archive_to_project(archive_id, project2.id)
            .await
            .unwrap();

        let projects = db.get_archive_projects(archive_id).await.unwrap();
        assert_eq!(projects.len(), 2);
        // Should be sorted by name
        assert_eq!(projects[0].name, "Alpha Project");
        assert_eq!(projects[1].name, "Beta Project");
    }

    #[tokio::test]
    async fn test_get_archive_projects_empty() {
        let db = test_db().await;
        let archive = sample_archive();
        let archive_id = archive.id;
        db.create_archive(archive).await.unwrap();

        let projects = db.get_archive_projects(archive_id).await.unwrap();
        assert!(projects.is_empty());
    }

    // ==========================================
    // Tag listing tests
    // ==========================================

    #[tokio::test]
    async fn test_list_all_tags() {
        let db = test_db().await;

        let mut a1 = sample_archive();
        a1.tags = vec!["rust".to_string(), "web".to_string()];
        db.create_archive(a1).await.unwrap();

        let mut a2 = sample_archive();
        a2.id = Uuid::new_v4();
        a2.url = "https://example.com/2".to_string();
        a2.tags = vec!["rust".to_string(), "cli".to_string()];
        db.create_archive(a2).await.unwrap();

        let tags = db.list_all_tags().await.unwrap();
        assert_eq!(tags.len(), 3);
        // Should be sorted
        assert_eq!(tags, vec!["cli", "rust", "web"]);
    }

    #[tokio::test]
    async fn test_list_all_tags_empty() {
        let db = test_db().await;
        let tags = db.list_all_tags().await.unwrap();
        assert!(tags.is_empty());
    }

    #[tokio::test]
    async fn test_list_all_tags_no_tags_on_archives() {
        let db = test_db().await;

        let mut a = sample_archive();
        a.tags = vec![];
        db.create_archive(a).await.unwrap();

        let tags = db.list_all_tags().await.unwrap();
        assert!(tags.is_empty());
    }

    // ==========================================
    // Path lookup tests
    // ==========================================

    #[tokio::test]
    async fn test_get_by_path() {
        let db = test_db().await;
        let archive = sample_archive();
        let path = archive.path.clone();

        db.create_archive(archive).await.unwrap();

        let result = db.get_by_path(&path).await.unwrap();
        assert!(result.is_some());
        assert_eq!(result.unwrap().path, path);
    }

    #[tokio::test]
    async fn test_get_by_path_not_found() {
        let db = test_db().await;
        let result = db
            .get_by_path(&PathBuf::from("/nonexistent/path"))
            .await
            .unwrap();
        assert!(result.is_none());
    }

    // ==========================================
    // Sorting tests
    // ==========================================

    #[tokio::test]
    async fn test_get_archives_sorted_by_title_asc() {
        let db = test_db().await;

        for title in ["Zebra", "Alpha", "Mango"] {
            let mut a = sample_archive();
            a.id = Uuid::new_v4();
            a.url = format!("https://example.com/{}", title);
            a.title = title.to_string();
            db.create_archive(a).await.unwrap();
        }

        let results = db.get_archives_sorted("title", true, 10).await.unwrap();
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].title, "Alpha");
        assert_eq!(results[1].title, "Mango");
        assert_eq!(results[2].title, "Zebra");
    }

    #[tokio::test]
    async fn test_get_archives_sorted_by_title_desc() {
        let db = test_db().await;

        for title in ["Zebra", "Alpha", "Mango"] {
            let mut a = sample_archive();
            a.id = Uuid::new_v4();
            a.url = format!("https://example.com/{}", title);
            a.title = title.to_string();
            db.create_archive(a).await.unwrap();
        }

        let results = db.get_archives_sorted("title", false, 10).await.unwrap();
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].title, "Zebra");
        assert_eq!(results[1].title, "Mango");
        assert_eq!(results[2].title, "Alpha");
    }

    #[tokio::test]
    async fn test_get_archives_sorted_by_created_at() {
        let db = test_db().await;

        for i in 0..3 {
            let mut a = sample_archive();
            a.id = Uuid::new_v4();
            a.url = format!("https://example.com/{}", i);
            a.title = format!("Page {}", i);
            a.created_at = Utc::now() + chrono::Duration::seconds(i as i64);
            db.create_archive(a).await.unwrap();
        }

        let results = db
            .get_archives_sorted("created_at", true, 10)
            .await
            .unwrap();
        assert_eq!(results[0].title, "Page 0"); // Oldest first

        let results = db
            .get_archives_sorted("created_at", false, 10)
            .await
            .unwrap();
        assert_eq!(results[0].title, "Page 2"); // Newest first
    }

    #[tokio::test]
    async fn test_get_archives_sorted_invalid_column() {
        let db = test_db().await;

        let a = sample_archive();
        db.create_archive(a).await.unwrap();

        // Invalid column should fall back to created_at
        let results = db
            .get_archives_sorted("invalid_column", false, 10)
            .await
            .unwrap();
        assert_eq!(results.len(), 1);
    }

    #[tokio::test]
    async fn test_get_archives_sorted_limit() {
        let db = test_db().await;

        for i in 0..10 {
            let mut a = sample_archive();
            a.id = Uuid::new_v4();
            a.url = format!("https://example.com/{}", i);
            db.create_archive(a).await.unwrap();
        }

        let results = db
            .get_archives_sorted("created_at", false, 5)
            .await
            .unwrap();
        assert_eq!(results.len(), 5);
    }

    // ==========================================
    // View count tests
    // ==========================================

    #[tokio::test]
    async fn test_increment_view_count() {
        let db = test_db().await;
        let archive = sample_archive();
        let id = archive.id;

        db.create_archive(archive).await.unwrap();

        // Initial view count should be 0
        let results = db.search_by_title("Test", 10).await.unwrap();
        assert_eq!(results[0].view_count, 0);
        assert!(results[0].last_accessed.is_none());

        // Increment view count
        db.increment_view_count(id).await.unwrap();

        // Verify view count is now 1 and last_accessed is set
        let results = db.search_by_title("Test", 10).await.unwrap();
        assert_eq!(results[0].view_count, 1);
        assert!(results[0].last_accessed.is_some());

        // Increment again
        db.increment_view_count(id).await.unwrap();
        let results = db.search_by_title("Test", 10).await.unwrap();
        assert_eq!(results[0].view_count, 2);
    }

    #[tokio::test]
    async fn test_get_most_viewed() {
        let db = test_db().await;

        // Create archives with different view counts
        for i in 0..5 {
            let mut a = sample_archive();
            a.id = Uuid::new_v4();
            a.title = format!("Page {}", i);
            a.url = format!("https://example.com/page{}", i);
            db.create_archive(a.clone()).await.unwrap();

            // Increment view count i times
            for _ in 0..i {
                db.increment_view_count(a.id).await.unwrap();
            }
        }

        let most_viewed = db.get_most_viewed(3).await.unwrap();
        assert_eq!(most_viewed.len(), 3);
        // Most viewed should be sorted by view_count descending
        assert_eq!(most_viewed[0].title, "Page 4"); // 4 views
        assert_eq!(most_viewed[1].title, "Page 3"); // 3 views
        assert_eq!(most_viewed[2].title, "Page 2"); // 2 views
    }

    #[tokio::test]
    async fn test_get_most_viewed_empty() {
        let db = test_db().await;

        // No archives with views
        let mut a = sample_archive();
        db.create_archive(a).await.unwrap();

        let most_viewed = db.get_most_viewed(10).await.unwrap();
        assert!(most_viewed.is_empty()); // No archives with view_count > 0
    }

    // ==========================================
    // Advanced search tests
    // ==========================================

    #[tokio::test]
    async fn test_advanced_search_empty_returns_recent() {
        let db = test_db().await;

        let a = sample_archive();
        db.create_archive(a).await.unwrap();

        let query = SearchQuery::default();
        let results = db.advanced_search(&query, 10).await.unwrap();
        assert_eq!(results.len(), 1);
    }

    #[tokio::test]
    async fn test_advanced_search_url_filter() {
        let db = test_db().await;

        let mut a1 = sample_archive();
        a1.url = "https://github.com/rust".to_string();
        db.create_archive(a1).await.unwrap();

        let mut a2 = sample_archive();
        a2.id = Uuid::new_v4();
        a2.url = "https://example.com/page".to_string();
        db.create_archive(a2).await.unwrap();

        let query = SearchQuery::parse("url:github");
        let results = db.advanced_search(&query, 10).await.unwrap();

        assert_eq!(results.len(), 1);
        assert!(results[0].url.contains("github"));
    }

    #[tokio::test]
    async fn test_advanced_search_title_filter() {
        let db = test_db().await;

        let mut a1 = sample_archive();
        a1.title = "Rust Tutorial".to_string();
        db.create_archive(a1).await.unwrap();

        let mut a2 = sample_archive();
        a2.id = Uuid::new_v4();
        a2.url = "https://example.com/other".to_string();
        a2.title = "Python Guide".to_string();
        db.create_archive(a2).await.unwrap();

        let query = SearchQuery::parse("title:Rust");
        let results = db.advanced_search(&query, 10).await.unwrap();

        assert_eq!(results.len(), 1);
        assert!(results[0].title.contains("Rust"));
    }

    #[tokio::test]
    async fn test_advanced_search_notes_filter() {
        let db = test_db().await;

        let mut a1 = sample_archive();
        a1.notes = Some("important document".to_string());
        db.create_archive(a1).await.unwrap();

        let mut a2 = sample_archive();
        a2.id = Uuid::new_v4();
        a2.url = "https://example.com/other".to_string();
        a2.notes = Some("casual reading".to_string());
        db.create_archive(a2).await.unwrap();

        let query = SearchQuery::parse("notes:important");
        let results = db.advanced_search(&query, 10).await.unwrap();

        assert_eq!(results.len(), 1);
        assert!(results[0].notes.as_ref().unwrap().contains("important"));
    }

    #[tokio::test]
    async fn test_advanced_search_tag_filter() {
        let db = test_db().await;

        let mut a1 = sample_archive();
        a1.tags = vec!["rust".to_string(), "web".to_string()];
        db.create_archive(a1).await.unwrap();

        let mut a2 = sample_archive();
        a2.id = Uuid::new_v4();
        a2.url = "https://example.com/other".to_string();
        a2.tags = vec!["python".to_string()];
        db.create_archive(a2).await.unwrap();

        let query = SearchQuery::parse("tag:rust");
        let results = db.advanced_search(&query, 10).await.unwrap();

        assert_eq!(results.len(), 1);
        assert!(results[0].tags.contains(&"rust".to_string()));
    }

    #[tokio::test]
    async fn test_advanced_search_multiple_tags() {
        let db = test_db().await;

        let mut a1 = sample_archive();
        a1.tags = vec!["rust".to_string(), "web".to_string()];
        db.create_archive(a1).await.unwrap();

        let mut a2 = sample_archive();
        a2.id = Uuid::new_v4();
        a2.url = "https://example.com/other".to_string();
        a2.tags = vec!["rust".to_string()];
        db.create_archive(a2).await.unwrap();

        // Search for both tags - only a1 has both
        let query = SearchQuery::parse("tag:rust tag:web");
        let results = db.advanced_search(&query, 10).await.unwrap();

        assert_eq!(results.len(), 1);
        assert!(results[0].tags.contains(&"web".to_string()));
    }

    #[tokio::test]
    async fn test_advanced_search_combined_filters() {
        let db = test_db().await;

        let mut a1 = sample_archive();
        a1.title = "Rust Tutorial".to_string();
        a1.url = "https://github.com/rust-lang".to_string();
        a1.tags = vec!["rust".to_string()];
        db.create_archive(a1).await.unwrap();

        let mut a2 = sample_archive();
        a2.id = Uuid::new_v4();
        a2.title = "Rust Guide".to_string();
        a2.url = "https://example.com/rust".to_string();
        a2.tags = vec!["rust".to_string()];
        db.create_archive(a2).await.unwrap();

        // Search with multiple filters
        let query = SearchQuery::parse("url:github tag:rust");
        let results = db.advanced_search(&query, 10).await.unwrap();

        assert_eq!(results.len(), 1);
        assert!(results[0].url.contains("github"));
    }
}
