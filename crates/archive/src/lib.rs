use anyhow::Result;
use chrono::{DateTime, Utc};
use simpleurl::{
    Url,
    generic::{GenericUrl, UrlDomain},
};
use std::{
    fs::{self, File},
    io::Write,
    path::{Component, Path, PathBuf},
    str::FromStr,
};
use tracing::debug;
use web_archive_db::{ArchiveState, NewArchive, WebArchiveDB};
use web_archive_model::{ArchiveJob, ArchiveRequest, WebArchiveSettings};
mod process;
use process::{banner_css_content, process};

fn init_archive_dir(archive_dir: &Path, css_file: &Path) -> Result<()> {
    if !archive_dir.is_dir() {
        fs::create_dir_all(archive_dir)?;
    }

    if !css_file.is_file() {
        let css = banner_css_content();
        let mut f = File::create(&css_file)?;
        write!(f, "{css}")?;
    }

    Ok(())
}

#[derive(Debug)]
struct CleanedUrl<'a> {
    domain: &'a UrlDomain,
    port: Option<u32>,
    path: Vec<String>,
}

impl<'a> CleanedUrl<'a> {
    fn domain(&self) -> &UrlDomain {
        &self.domain
    }

    fn port(&self) -> Option<u32> {
        self.port
    }

    fn path(&self) -> &[String] {
        &self.path
    }
}

fn clean_url(url: &GenericUrl) -> CleanedUrl {
    let authority = url.authority().expect("url must have domain");
    let host = authority.host();
    let domain = host.domain();
    let port = host.port();

    let path = match url.path() {
        Some(path) => {
            let mut parts = path.path().to_vec();
            if path.trailing_slash() {
                parts.push(String::from("index.html"));
            }
            parts
        }
        None => {
            vec![String::from("index.html")]
        }
    };

    CleanedUrl { domain, port, path }
}

fn path_from_url(dir: &Path, url: CleanedUrl) -> PathBuf {
    let host = match url.domain() {
        UrlDomain::IP(ip) => ip.to_string(),
        UrlDomain::Name(name) => name.to_string(),
    };

    let mut path = dir.join(host);
    if let Some(port) = url.port() {
        path.push(port.to_string());
    }

    for part in url.path() {
        path.push(part);
    }

    path
}

#[derive(Debug)]
pub struct DirEntry {
    pub display: String,
    pub href: String,
    pub is_dir: bool,
}

#[derive(Debug)]
pub enum Entry {
    /// File contents
    File(String),
    /// List of (links to) children
    Dir {
        path: PathBuf,
        children: Vec<DirEntry>,
        show_parent: bool,
    },
}

#[derive(Debug, Clone)]
pub struct WebArchive {
    settings: WebArchiveSettings,
    db: WebArchiveDB,
}

impl WebArchive {
    pub async fn new(settings: WebArchiveSettings) -> Result<Self> {
        let archive_dir = &settings.archive_dir;
        let css_file = &settings.css_file;

        init_archive_dir(&archive_dir, css_file)?;

        let db_url = &settings.db_url;
        let db = WebArchiveDB::connect(db_url).await?;
        Ok(Self { settings, db })
    }

    pub fn static_dir(&self) -> PathBuf {
        self.settings.archive_dir.clone()
    }

    pub async fn get_content_from_path(&self, path: &Path) -> Result<Option<Entry>> {
        debug!("File path: {}", path.display());

        if !path.exists() {
            return Ok(None);
        }

        let entry = if path.is_dir() {
            let mut children = Vec::new();
            for child in fs::read_dir(&path)? {
                let child = child?;
                let path = child.path();
                let display = path.file_name().unwrap().to_str().unwrap().to_string();
                let is_dir = child.metadata()?.is_dir();

                let href = if path == self.static_dir() {
                    String::from("/archive/")
                } else {
                    let rel_path = path.strip_prefix(&self.static_dir()).unwrap();
                    format!("/archive/{}", rel_path.display())
                };

                let child_entry = DirEntry {
                    display,
                    href,
                    is_dir,
                };
                children.push(child_entry);
            }
            let show_parent = path != self.static_dir();

            Entry::Dir {
                children,
                path: path.to_path_buf(),
                show_parent,
            }
        } else {
            // TODO: inject header
            let contents = fs::read_to_string(&path)?;
            Entry::File(contents)
        };

        Ok(Some(entry))
    }

    pub async fn link_redirect(&self, link: &str) -> Result<Option<String>> {
        // TODO
        Ok(None)
    }

    fn process_html(&self, raw: &str) -> Result<String> {
        let html = process(raw, &self.settings, 0)?;
        Ok(html)
    }

    pub async fn save(&self, job: ArchiveJob) -> Result<()> {
        let metadata = job.req.metadata;
        let title = metadata.title;
        let tags = metadata.tags;

        let state = ArchiveState::NeedsReview;

        let orig_url = metadata.url;
        let url = GenericUrl::from_str(&orig_url)?;
        let url = clean_url(&url);

        let base_dir = &self.settings.archive_dir;
        let path = path_from_url(base_dir, url);

        let timestamp = Utc::now();
        let metadata = NewArchive {
            title,
            url: orig_url,
            state,
            path: path.clone(),
            tags,
            timestamp,
        };

        // 1. Save static html file to archive dir
        let html = self.process_html(&job.req.html)?;

        let parent = path.parent().unwrap();
        fs::create_dir_all(&parent)?;
        let mut f = File::create(&path)?;

        debug!("Writing html to {}", path.display());
        write!(f, "{html}")?;

        // 2. Save metadata to db

        todo!();
    }
}
