use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use ts_rs::TS;

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct PageInfo {
    pub title: String,
    pub url: String,
    pub tags: Vec<String>,
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize, TS)]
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
pub struct WebArchiveSettings {
    pub archive_dir: PathBuf,
    pub css_file: PathBuf,
    pub db_url: String,
}

impl WebArchiveSettings {
    pub fn new(data_dir: PathBuf) -> Self {
        let archive_dir = data_dir.join("archive");
        let css_file = data_dir.join("meta-banner.css");

        let db_path = data_dir.join("data.db");
        let db_url = format!("sqlite://{}", db_path.display());

        Self {
            archive_dir,
            css_file,
            db_url,
        }
    }
}
