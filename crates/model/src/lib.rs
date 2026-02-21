use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Deserialize, Serialize, TS)]
#[ts(export)]
pub struct PageInfo {
    pub title: String,
    pub url: String,
    pub tags: Vec<String>,
    pub notes: Option<String>,
    /// Optional project ID to assign the archive to
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<i64>,
    /// If true, update existing archive instead of creating new
    #[serde(default)]
    pub reimport: bool,
}

/// Project for organizing archives into collections
#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[ts(export)]
pub struct Project {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, TS)]
#[ts(export)]
pub struct ArchiveRequest {
    pub metadata: PageInfo,
    pub html: String,
}

#[derive(Debug)]
pub struct ArchiveJob {
    pub timestamp: DateTime<Utc>,
    pub req: ArchiveRequest,
}

impl ArchiveJob {
    pub fn new(req: ArchiveRequest) -> Self {
        let timestamp = Utc::now();
        Self { timestamp, req }
    }
}

#[derive(Debug, Clone)]
pub struct WebArcSettings {
    pub archive_dir: PathBuf,
    pub css_file: PathBuf,
    pub db_url: String,
    pub link_redirect_base: String,
    /// Directory for storing text content index files (for full-text search)
    pub content_index_dir: PathBuf,
}

impl WebArcSettings {
    pub fn new(data_dir: PathBuf) -> Self {
        let archive_dir = data_dir.join("archive");
        let css_file = data_dir.join("meta-banner.css");
        let content_index_dir = data_dir.join("content-index");

        let db_path = data_dir.join("data.db");
        let db_url = format!("sqlite://{}", db_path.display());

        let link_redirect_base = String::from("http://localhost:3000/link-redirect?link=");

        Self {
            archive_dir,
            css_file,
            db_url,
            link_redirect_base,
            content_index_dir,
        }
    }
}
