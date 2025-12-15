use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{
    Sqlite, SqlitePool, Transaction,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use std::path::PathBuf;
use std::str::FromStr;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, Serialize, Deserialize)]
#[sqlx(type_name = "TEXT")]
#[sqlx(rename_all = "snake_case")]
pub enum ArchiveState {
    NeedsReview,
    Reviewed,
}

/// Payload used when creating/updating (no id or timestamps yet)
#[derive(Debug, Clone)]
pub struct NewArchive {
    pub title: String,
    pub url: String,
    pub state: ArchiveState,
    pub path: PathBuf,
    pub tags: Vec<String>,
    pub timestamp: DateTime<Utc>,
}

/// Full object as you use it in your app
#[derive(Debug, Clone)]
pub struct Archive {
    pub id: Uuid,
    pub title: String,
    pub url: String,
    pub state: ArchiveState,
    pub path: PathBuf,
    pub tags: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub last_modified: DateTime<Utc>,
}

// ---------- DB row representation (no tags here) ----------

// TODO: add notes section in browser extension

#[derive(Debug, Clone, sqlx::FromRow)]
struct ArchiveRow {
    pub id: Uuid,
    pub title: String,
    pub url: String,
    pub state: ArchiveState,
    pub path: String,
    pub created_at: DateTime<Utc>,
    pub last_modified: DateTime<Utc>,
}

impl ArchiveRow {
    fn into_archive(self, tags: Vec<String>) -> Archive {
        Archive {
            id: self.id,
            title: self.title,
            url: self.url,
            state: self.state,
            path: PathBuf::from(self.path),
            tags,
            created_at: self.created_at,
            last_modified: self.last_modified,
        }
    }
}

// ---------- Database wrapper ----------

#[derive(Debug, Clone)]
pub struct WebArchiveDB {
    pub pool: SqlitePool,
}

impl WebArchiveDB {
    pub async fn connect(database_url: &str) -> Result<Self, sqlx::Error> {
        let opts = SqliteConnectOptions::from_str(database_url)?.create_if_missing(true);
        let pool = SqlitePoolOptions::new().connect_with(opts).await?;
        sqlx::migrate!("./migrations").run(&pool).await?;
        Ok(Self { pool })
    }

    // ---------- Internal helpers for tags ----------

    async fn get_tags_for_archive(&self, archive_id: Uuid) -> Result<Vec<String>, sqlx::Error> {
        let tags = sqlx::query_scalar::<_, String>(
            r#"
            SELECT t.name
            FROM tags t
            INNER JOIN archive_tags at
                ON at.tag_id = t.id
            WHERE at.archive_id = ?
            ORDER BY t.name
            "#,
        )
        .bind(archive_id)
        .fetch_all(&self.pool)
        .await?;

        Ok(tags)
    }

    /// Replace all tags for an archive.
    /// Works with any Sqlite executor (transaction, &Pool, &mut Connection).
    async fn replace_tags_for_archive(
        tx: &mut Transaction<'_, Sqlite>,
        archive_id: Uuid,
        tags: &[String],
    ) -> Result<(), sqlx::Error> {
        // Remove old links
        sqlx::query(
            r#"
            DELETE FROM archive_tags
            WHERE archive_id = ?
            "#,
        )
        .bind(archive_id)
        .execute(&mut **tx)
        .await?;

        // Insert/ensure tags exist, then create join rows
        for tag in tags {
            // Ensure tag exists
            sqlx::query(
                r#"
                INSERT INTO tags (name)
                VALUES (?)
                ON CONFLICT(name) DO NOTHING
                "#,
            )
            .bind(tag)
            .execute(&mut **tx)
            .await?;

            // Get tag id
            let tag_id: i64 = sqlx::query_scalar(
                r#"
                SELECT id
                FROM tags
                WHERE name = ?
                "#,
            )
            .bind(tag)
            .fetch_one(&mut **tx)
            .await?;

            // Link
            sqlx::query(
                r#"
                INSERT INTO archive_tags (archive_id, tag_id)
                VALUES (?, ?)
                ON CONFLICT(archive_id, tag_id) DO NOTHING
                "#,
            )
            .bind(archive_id)
            .bind(tag_id)
            .execute(&mut **tx)
            .await?;
        }

        Ok(())
    }

    // ---------- CRUD for Archive ----------

    pub async fn create_archive(&self, new: NewArchive) -> Result<Archive, sqlx::Error> {
        let mut tx = self.pool.begin().await?;

        let id = Uuid::now_v7();
        let path_str = new.path.to_string_lossy().to_string();

        sqlx::query(
            r#"
            INSERT INTO archives (
                id, title, url, state, path, created_at, last_modified
            )
            VALUES (
                ?, ?, ?, ?, ?, ?, ?
            )
            "#,
        )
        .bind(id)
        .bind(&new.title)
        .bind(&new.url)
        .bind(new.state)
        .bind(&path_str)
        .bind(&new.timestamp)
        .bind(&new.timestamp)
        .execute(&mut *tx)
        .await?;

        Self::replace_tags_for_archive(&mut tx, id, &new.tags).await?;

        tx.commit().await?;

        Ok(Archive {
            id,
            title: new.title,
            url: new.url,
            state: new.state,
            path: PathBuf::from(path_str),
            tags: new.tags,
            created_at: new.timestamp,
            last_modified: new.timestamp,
        })
    }

    pub async fn get_archive(&self, id: Uuid) -> Result<Option<Archive>, sqlx::Error> {
        let row = sqlx::query_as::<_, ArchiveRow>(
            r#"
            SELECT
                id, title, url, state, path, created_at, last_modified
            FROM archives
            WHERE id = ?
            "#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;

        if let Some(row) = row {
            let tags = self.get_tags_for_archive(id).await?;
            Ok(Some(row.into_archive(tags)))
        } else {
            Ok(None)
        }
    }

    pub async fn list_archives(&self) -> Result<Vec<Archive>, sqlx::Error> {
        let rows = sqlx::query_as::<_, ArchiveRow>(
            r#"
            SELECT
                id, title, url, state, path, created_at, last_modified
            FROM archives
            ORDER BY created_at DESC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let mut archives = Vec::with_capacity(rows.len());

        for row in rows {
            let tags = self.get_tags_for_archive(row.id).await?;
            archives.push(row.into_archive(tags));
        }

        Ok(archives)
    }

    pub async fn update_archive(
        &self,
        id: Uuid,
        updated: NewArchive,
    ) -> Result<Option<Archive>, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let path_str = updated.path.to_string_lossy().to_string();

        let result = sqlx::query(
            r#"
            UPDATE archives
            SET
                title = ?,
                url = ?,
                state = ?,
                path = ?,
                last_modified = ?
            WHERE id = ?
            "#,
        )
        .bind(&updated.title)
        .bind(&updated.url)
        .bind(updated.state)
        .bind(&path_str)
        .bind(&updated.timestamp)
        .bind(id)
        .execute(&mut *tx)
        .await?;

        if result.rows_affected() == 0 {
            tx.rollback().await?;
            return Ok(None);
        }

        Self::replace_tags_for_archive(&mut tx, id, &updated.tags).await?;
        tx.commit().await?;

        Ok(Some(Archive {
            id,
            title: updated.title,
            url: updated.url,
            state: updated.state,
            path: PathBuf::from(path_str),
            tags: updated.tags,
            created_at: updated.timestamp, // if you want to keep original created_at, load it again instead
            last_modified: updated.timestamp,
        }))
    }

    pub async fn delete_archive(&self, id: Uuid) -> Result<bool, sqlx::Error> {
        // If you enabled FOREIGN KEYs with ON DELETE CASCADE on archive_tags,
        // tag links will disappear automatically.
        let result = sqlx::query(
            r#"
            DELETE FROM archives
            WHERE id = ?
            "#,
        )
        .bind(id)
        .execute(&self.pool)
        .await?;

        Ok(result.rows_affected() > 0)
    }
}
