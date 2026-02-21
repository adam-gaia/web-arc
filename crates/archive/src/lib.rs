use anyhow::Result;
use chrono::Utc;
use reqwest::Client;
use simpleurl::generic::{GenericUrl, UrlDomain};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    str::FromStr,
};
use tracing::{debug, info};
use url::Url;
use web_arc_db::{NewArchive, WebArcDB};
use web_arc_model::{ArchiveJob, WebArcSettings};

pub mod assets;
mod process;
pub mod search;
pub mod text_extract;

use assets::{
    AssetConfig, AssetType, download_assets, extract_assets_from_html, extract_urls_from_css,
    rewrite_css_content, rewrite_html_assets, save_assets,
};
use process::{BannerMetadata, banner_css_content, inject_banner, process_for_save};
use search::{ContentSearchResult, content_search_with_snippets};
use text_extract::extract_searchable_text;

fn init_archive_dir(archive_dir: &Path, css_file: &Path, content_index_dir: &Path) -> Result<()> {
    if !archive_dir.is_dir() {
        fs::create_dir_all(archive_dir)?;
    }

    if !css_file.is_file() {
        let css = banner_css_content();
        let mut f = File::create(&css_file)?;
        write!(f, "{css}")?;
    }

    if !content_index_dir.is_dir() {
        fs::create_dir_all(content_index_dir)?;
    }

    Ok(())
}

#[derive(Debug)]
struct CleanedUrl<'a> {
    domain: &'a UrlDomain,
    port: Option<u32>,
    path: Vec<String>,
    query_hash: Option<String>,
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

    fn query_hash(&self) -> Option<&str> {
        self.query_hash.as_deref()
    }
}

fn clean_url(url: &GenericUrl) -> CleanedUrl {
    use sha2::{Digest, Sha256};

    let authority = url.authority().expect("url must have domain");
    let host = authority.host();
    let domain = host.domain();
    let port = host.port();

    let (path, query_hash) = match url.path() {
        Some(path) => {
            let mut parts = path.path().to_vec();
            if path.trailing_slash() || parts.is_empty() {
                parts.push(String::from("index.html"));
            } else {
                // Ensure the last path component has .html extension
                // URLs like /article become /article.html
                if let Some(last) = parts.last_mut() {
                    if !last.contains('.') {
                        last.push_str(".html");
                    }
                }
            }

            // Hash query params if present
            let query_hash = path.query().map(|queries| {
                // Reconstruct query string in sorted order for consistency
                let mut pairs: Vec<String> = queries
                    .iter()
                    .map(|q| format!("{}={}", q.key(), q.value()))
                    .collect();
                pairs.sort();
                let query_string = pairs.join("&");

                // SHA256 hash, take first 8 hex chars
                let hash = Sha256::digest(query_string.as_bytes());
                format!("{:x}", hash).chars().take(8).collect::<String>()
            });

            (parts, query_hash)
        }
        None => (vec![String::from("index.html")], None),
    };

    CleanedUrl {
        domain,
        port,
        path,
        query_hash,
    }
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

    let path_parts = url.path();
    for (i, part) in path_parts.iter().enumerate() {
        if i == path_parts.len() - 1 {
            // Last segment: insert query hash before extension if present
            if let Some(hash) = url.query_hash() {
                // Strip .html extension if present, then add hash and .html
                let name = part.strip_suffix(".html").unwrap_or(part);
                path.push(format!("{}.{}.html", name, hash));
            } else {
                path.push(part);
            }
        } else {
            path.push(part);
        }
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
    /// HTML file contents (processed with banner injection)
    HtmlFile(String),
    /// Binary file contents (images, fonts, CSS, JS, etc.)
    BinaryFile { content: Vec<u8>, mime_type: String },
    /// List of (links to) children
    Dir {
        path: PathBuf,
        children: Vec<DirEntry>,
        show_parent: bool,
    },
}

#[derive(Debug, Clone)]
pub struct WebArc {
    settings: WebArcSettings,
    db: WebArcDB,
    http_client: Client,
    asset_config: AssetConfig,
}

impl WebArc {
    pub async fn new(settings: WebArcSettings) -> Result<Self> {
        let archive_dir = &settings.archive_dir;
        let css_file = &settings.css_file;
        let content_index_dir = &settings.content_index_dir;

        init_archive_dir(&archive_dir, css_file, content_index_dir)?;

        let db_url = &settings.db_url;
        let db = WebArcDB::connect(db_url).await?;

        let http_client = Client::builder()
            .user_agent("WebArchive/1.0")
            .timeout(std::time::Duration::from_secs(30))
            .build()?;

        let asset_config = AssetConfig::default();

        Ok(Self {
            settings,
            db,
            http_client,
            asset_config,
        })
    }

    pub fn static_dir(&self) -> PathBuf {
        self.settings.archive_dir.clone()
    }

    pub fn db(&self) -> &WebArcDB {
        &self.db
    }

    /// Run database migrations
    pub async fn migrate(&self) -> Result<()> {
        self.db.migrate().await?;
        Ok(())
    }

    // TODO: need a function that takes in the url path and returns the file path. This way we can unit test it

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
            // First, check if this file is an archived page (has database entry)
            // This handles URLs with non-HTML extensions like .cgi, .php, etc.
            if let Ok(Some(archive)) = self.db.get_by_path(&path).await {
                // This is an archived HTML page - serve as HTML with banner
                let contents = fs::read_to_string(&path)?;

                // Increment view count (fire-and-forget, don't fail the request)
                let _ = self.db.increment_view_count(archive.id).await;

                let metadata = BannerMetadata {
                    id: archive.id,
                    title: archive.title,
                    url: archive.url,
                    tags: archive.tags,
                    notes: archive.notes,
                    timestamp: archive.created_at,
                };
                let with_banner = self.inject_banner_into_html(&contents, &metadata)?;
                Entry::HtmlFile(with_banner)
            } else {
                // Not in database - determine type by extension
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");

                match ext {
                    // HTML files without database entry: serve as HTML without banner
                    "html" | "htm" => {
                        let contents = fs::read_to_string(&path)?;
                        Entry::HtmlFile(contents)
                    }
                    // Binary/asset files: read as bytes with proper MIME type
                    _ => {
                        let content = fs::read(&path)?;
                        let mime_type = mime_guess::from_path(&path)
                            .first_or_octet_stream()
                            .to_string();
                        Entry::BinaryFile { content, mime_type }
                    }
                }
            }
        };

        Ok(Some(entry))
    }

    pub async fn link_redirect(&self, link: &str) -> Result<Option<String>> {
        // URL decode the link parameter
        let decoded = urlencoding::decode(link)
            .map_err(|e| anyhow::anyhow!("Failed to decode URL: {}", e))?;

        // Query database for archive with this URL
        let archive = self.db.get_by_url(&decoded).await?;

        match archive {
            Some(archive) => {
                // Increment view count (fire-and-forget, don't fail the request)
                let _ = self.db.increment_view_count(archive.id).await;

                // Read the archived HTML file
                let html = fs::read_to_string(&archive.path)?;

                // Inject banner at serve time
                let metadata = BannerMetadata {
                    id: archive.id,
                    title: archive.title,
                    url: archive.url,
                    tags: archive.tags,
                    notes: archive.notes,
                    timestamp: archive.created_at,
                };
                let with_banner = self.inject_banner_into_html(&html, &metadata)?;
                Ok(Some(with_banner))
            }
            None => Ok(None),
        }
    }

    /// Delete an archive by ID - removes from database and deletes file from disk
    pub async fn delete(&self, id: uuid::Uuid) -> Result<()> {
        // Get archive to find the file path
        let archive = self.db.get_by_id(id).await?;

        if let Some(archive) = archive {
            // Delete from database first
            self.db.delete_archive(id).await?;

            // Delete file from disk (if exists)
            if archive.path.exists() {
                fs::remove_file(&archive.path)?;

                // Try to remove parent directories if they're empty
                // This cleans up domain directories when the last archive is deleted
                if let Some(parent) = archive.path.parent() {
                    // Ignore errors when removing parent dirs (they may not be empty)
                    let _ = fs::remove_dir(parent);
                }
            }

            // Delete content index file
            let _ = self.delete_content_index(id);
        }

        Ok(())
    }

    /// Get an archive by ID
    pub async fn get_by_id(&self, id: uuid::Uuid) -> Result<Option<web_arc_db::Archive>> {
        Ok(self.db.get_by_id(id).await?)
    }

    /// Re-import an existing archive - updates HTML content but preserves metadata
    pub async fn reimport(&self, archive_id: uuid::Uuid, new_html: &str) -> Result<()> {
        // 1. Get existing archive
        let existing = self
            .db
            .get_by_id(archive_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Archive not found: {}", archive_id))?;

        // 2. Parse base URL for asset resolution
        let base_url = Url::parse(&existing.url)?;

        // 3. Process new HTML (strip scripts, rewrite links - NO banner)
        let html = self.process_html_for_save(new_html, &base_url)?;

        // 4. Download and save assets
        let url_map = self
            .download_and_save_assets(&html, &base_url, &existing.path)
            .await?;

        // 5. Rewrite asset URLs in HTML
        let final_html = if url_map.is_empty() {
            html
        } else {
            rewrite_html_assets(&html, &url_map)
        };

        // 6. Overwrite the existing HTML file
        let parent = existing.path.parent().unwrap();
        fs::create_dir_all(parent)?;
        let mut f = File::create(&existing.path)?;
        write!(f, "{final_html}")?;

        // 7. Update last_modified timestamp only (preserve tags, notes, projects)
        self.db
            .update_archive(
                archive_id,
                web_arc_db::ArchiveUpdate {
                    last_modified: Some(Utc::now()),
                    ..Default::default()
                },
            )
            .await?;

        // 8. Update content index for full-text search
        self.save_content_index(archive_id, &final_html)?;

        info!(
            "Re-imported archive {} at {}",
            archive_id,
            existing.path.display()
        );
        Ok(())
    }

    /// Process HTML for saving - strips scripts, rewrites links, NO banner injection.
    fn process_html_for_save(&self, raw: &str, base_url: &Url) -> Result<String> {
        let html = process_for_save(raw, &self.settings, Some(base_url))?;
        Ok(html)
    }

    /// Inject banner into HTML at serve time.
    fn inject_banner_into_html(&self, html: &str, metadata: &BannerMetadata) -> Result<String> {
        inject_banner(html, metadata, &self.settings)
    }

    /// Save content index file for full-text search.
    /// Extracts searchable text from HTML and saves to {content_index_dir}/{archive_id}.txt
    fn save_content_index(&self, archive_id: uuid::Uuid, html: &str) -> Result<()> {
        let text = extract_searchable_text(html);

        // Skip if no meaningful text content
        if text.trim().is_empty() {
            return Ok(());
        }

        let content_file = self
            .settings
            .content_index_dir
            .join(format!("{}.txt", archive_id));
        let mut f = File::create(&content_file)?;
        write!(f, "{text}")?;

        debug!(
            "Saved content index for {} ({} bytes)",
            archive_id,
            text.len()
        );
        Ok(())
    }

    /// Delete content index file for an archive.
    fn delete_content_index(&self, archive_id: uuid::Uuid) -> Result<()> {
        let content_file = self
            .settings
            .content_index_dir
            .join(format!("{}.txt", archive_id));
        if content_file.exists() {
            fs::remove_file(&content_file)?;
        }
        Ok(())
    }

    /// Search archives by content using ripgrep.
    /// Returns archives with matching snippets.
    pub async fn search_content(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<(web_arc_db::Archive, String)>> {
        let results = content_search_with_snippets(query, &self.settings.content_index_dir, limit)?;

        let mut archives = Vec::new();
        for result in results {
            if let Some(archive) = self.db.get_by_id(result.archive_id).await? {
                archives.push((archive, result.snippet));
            }
        }

        Ok(archives)
    }

    /// Backfill content index for all existing archives.
    /// Call this on startup if content index is empty but archives exist.
    pub async fn backfill_content_index(&self) -> Result<u32> {
        let archives = self.db.get_all_archives_paged(10000, 0).await?; // Get all archives
        let mut count = 0;

        for archive in archives {
            // Check if content index already exists
            let content_file = self
                .settings
                .content_index_dir
                .join(format!("{}.txt", archive.id));
            if content_file.exists() {
                continue;
            }

            // Read HTML file and create content index
            if archive.path.exists() {
                if let Ok(html) = fs::read_to_string(&archive.path) {
                    if self.save_content_index(archive.id, &html).is_ok() {
                        count += 1;
                    }
                }
            }
        }

        info!("Backfilled content index for {} archives", count);
        Ok(count)
    }

    /// Check if content index needs backfilling.
    pub fn needs_content_index_backfill(&self) -> Result<bool> {
        let content_dir = &self.settings.content_index_dir;

        // Check if content dir is empty or has fewer files than expected
        if !content_dir.exists() {
            return Ok(false); // Will be created, backfill needed after
        }

        let file_count = fs::read_dir(content_dir)?.filter(|e| e.is_ok()).count();

        // If no content files exist, we likely need to backfill
        Ok(file_count == 0)
    }

    pub async fn save(&self, job: ArchiveJob) -> Result<()> {
        let metadata = job.req.metadata;
        let title = metadata.title;
        let tags = metadata.tags;
        let notes = metadata.notes;
        let project_id = metadata.project_id;

        let orig_url = metadata.url;

        // Check for duplicate URL
        if let Some(existing) = self.db.get_by_url(&orig_url).await? {
            anyhow::bail!(
                "URL already archived (id: {}, title: \"{}\")",
                existing.id,
                existing.title
            );
        }
        let url = GenericUrl::from_str(&orig_url)?;
        let url = clean_url(&url);

        let base_dir = &self.settings.archive_dir;
        let path = path_from_url(base_dir, url);

        let timestamp = Utc::now();

        // Create NewArchive for banner injection
        let new_archive = NewArchive {
            title: title.clone(),
            url: orig_url.clone(),
            path: path.clone(),
            tags: tags.clone(),
            timestamp,
        };

        // Parse base URL for asset resolution
        let base_url = Url::parse(&orig_url)?;

        // 1. Process HTML (strip scripts, rewrite links - NO banner injection)
        // Banner is injected at serve time for flexibility
        let html = self.process_html_for_save(&job.req.html, &base_url)?;

        // 2. Extract and download assets
        let url_map = self
            .download_and_save_assets(&html, &base_url, &path)
            .await?;

        // 3. Rewrite asset URLs in HTML
        let final_html = if url_map.is_empty() {
            html
        } else {
            rewrite_html_assets(&html, &url_map)
        };

        // 4. Save HTML file
        let parent = path.parent().unwrap();
        fs::create_dir_all(&parent)?;
        let mut f = File::create(&path)?;

        debug!("Writing html to {}", path.display());
        write!(f, "{final_html}")?;

        // 5. Save metadata to db
        let archive_id = uuid::Uuid::new_v4();
        let archive = web_arc_db::Archive {
            id: archive_id,
            title,
            url: orig_url,
            notes,
            tags,
            path,
            last_accessed: None,
            created_at: timestamp,
            last_modified: timestamp,
            view_count: 0,
        };

        self.db.create_archive(archive).await?;

        // 6. Add to project if specified
        if let Some(pid) = project_id {
            self.db.add_archive_to_project(archive_id, pid).await?;
        }

        // 7. Save content index for full-text search
        self.save_content_index(archive_id, &final_html)?;

        Ok(())
    }

    /// Download assets from HTML and CSS, save to disk, return URL mapping.
    async fn download_and_save_assets(
        &self,
        html: &str,
        base_url: &Url,
        html_path: &Path,
    ) -> Result<std::collections::HashMap<String, String>> {
        use std::collections::HashMap;

        // Extract assets from HTML
        let mut all_assets = extract_assets_from_html(html, base_url);

        if all_assets.is_empty() {
            return Ok(HashMap::new());
        }

        info!("Found {} assets to download", all_assets.len());

        // Download initial assets
        let (mut downloaded, mut total_size) =
            download_assets(&self.http_client, all_assets.clone(), &self.asset_config).await;

        info!(
            "Downloaded {} assets ({} bytes)",
            downloaded.len(),
            total_size
        );

        // Process CSS files to find additional assets (fonts, images)
        let css_assets: Vec<_> = downloaded
            .iter()
            .filter(|a| a.asset_type == AssetType::Css)
            .collect();

        let mut css_referenced_assets = Vec::new();
        for css_asset in css_assets {
            // Parse the CSS URL to use as base for relative URLs
            if let Some(orig_asset) = all_assets
                .iter()
                .find(|a| a.original_url == css_asset.original_url)
            {
                let css_base = &orig_asset.absolute_url;
                let css_content = String::from_utf8_lossy(&css_asset.content);
                let refs = extract_urls_from_css(&css_content, css_base);
                css_referenced_assets.extend(refs);
            }
        }

        // Download CSS-referenced assets if we haven't hit limits
        if !css_referenced_assets.is_empty() && total_size < self.asset_config.max_total_size {
            // Filter out already downloaded URLs
            let downloaded_urls: std::collections::HashSet<_> =
                downloaded.iter().map(|a| a.original_url.as_str()).collect();

            let new_assets: Vec<_> = css_referenced_assets
                .into_iter()
                .filter(|a| !downloaded_urls.contains(a.original_url.as_str()))
                .collect();

            if !new_assets.is_empty() {
                info!("Found {} additional assets from CSS", new_assets.len());

                let (more_downloaded, more_size) =
                    download_assets(&self.http_client, new_assets, &self.asset_config).await;

                total_size += more_size;
                downloaded.extend(more_downloaded);
            }
        }

        if downloaded.is_empty() {
            return Ok(HashMap::new());
        }

        // Determine assets directory (sibling to HTML file)
        let assets_dir = html_path.parent().unwrap().join("assets");

        // Save assets to disk
        let mut url_map = save_assets(&downloaded, &assets_dir).await?;

        // Rewrite CSS content and save updated versions
        for asset in &downloaded {
            if asset.asset_type == AssetType::Css {
                let css_content = String::from_utf8_lossy(&asset.content);
                let rewritten_css = rewrite_css_content(&css_content, &url_map);

                if rewritten_css != css_content.as_ref() {
                    let css_path = assets_dir.join(&asset.local_filename);
                    tokio::fs::write(&css_path, rewritten_css.as_bytes()).await?;
                }
            }
        }

        info!(
            "Saved {} assets to {}",
            downloaded.len(),
            assets_dir.display()
        );

        Ok(url_map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_path_from_url_simple() {
        let base = PathBuf::from("/archive");
        let url = GenericUrl::from_str("https://example.com/page.html").unwrap();
        let cleaned = clean_url(&url);
        let path = path_from_url(&base, cleaned);
        assert_eq!(path, PathBuf::from("/archive/example.com/page.html"));
    }

    #[test]
    fn test_path_from_url_nested() {
        let base = PathBuf::from("/archive");
        let url = GenericUrl::from_str("https://example.com/blog/2024/post").unwrap();
        let cleaned = clean_url(&url);
        let path = path_from_url(&base, cleaned);
        assert_eq!(
            path,
            PathBuf::from("/archive/example.com/blog/2024/post.html")
        );
    }

    #[test]
    fn test_path_from_url_root() {
        let base = PathBuf::from("/archive");
        let url = GenericUrl::from_str("https://example.com/").unwrap();
        let cleaned = clean_url(&url);
        let path = path_from_url(&base, cleaned);
        assert_eq!(path, PathBuf::from("/archive/example.com/index.html"));
    }

    #[test]
    fn test_path_from_url_no_path() {
        let base = PathBuf::from("/archive");
        let url = GenericUrl::from_str("https://example.com").unwrap();
        let cleaned = clean_url(&url);
        let path = path_from_url(&base, cleaned);
        assert_eq!(path, PathBuf::from("/archive/example.com/index.html"));
    }

    #[test]
    fn test_path_from_url_with_port() {
        let base = PathBuf::from("/archive");
        let url = GenericUrl::from_str("https://example.com:8080/page").unwrap();
        let cleaned = clean_url(&url);
        let path = path_from_url(&base, cleaned);
        assert_eq!(path, PathBuf::from("/archive/example.com/8080/page.html"));
    }

    #[test]
    fn test_clean_url_hashes_query_params() {
        let url =
            GenericUrl::from_str("https://example.com/page?utm_source=twitter&id=123").unwrap();
        let cleaned = clean_url(&url);
        // Query params should not be in the path, but generate a hash
        assert_eq!(cleaned.path(), &["page.html"]);
        assert!(cleaned.query_hash().is_some());
    }

    #[test]
    fn test_clean_url_no_query_no_hash() {
        let url = GenericUrl::from_str("https://example.com/page").unwrap();
        let cleaned = clean_url(&url);
        assert!(cleaned.query_hash().is_none());
    }

    #[test]
    fn test_clean_url_different_query_params_different_hash() {
        let url1 = GenericUrl::from_str("https://example.com/item.cgi?file=A").unwrap();
        let url2 = GenericUrl::from_str("https://example.com/item.cgi?file=B").unwrap();

        let cleaned1 = clean_url(&url1);
        let cleaned2 = clean_url(&url2);

        // Both have query hashes
        assert!(cleaned1.query_hash().is_some());
        assert!(cleaned2.query_hash().is_some());

        // Hashes are different
        assert_ne!(cleaned1.query_hash(), cleaned2.query_hash());
    }

    #[test]
    fn test_clean_url_same_query_params_same_hash() {
        let url1 = GenericUrl::from_str("https://example.com/item.cgi?a=1&b=2").unwrap();
        let url2 = GenericUrl::from_str("https://example.com/item.cgi?b=2&a=1").unwrap();

        let cleaned1 = clean_url(&url1);
        let cleaned2 = clean_url(&url2);

        // Same params in different order should produce same hash (sorted)
        assert_eq!(cleaned1.query_hash(), cleaned2.query_hash());
    }

    #[test]
    fn test_path_from_url_with_query() {
        let base = PathBuf::from("/archive");
        let url = GenericUrl::from_str("https://example.com/item.cgi?file=test").unwrap();
        let cleaned = clean_url(&url);
        let path = path_from_url(&base, cleaned);

        // Path should contain hash segment
        let filename = path.file_name().unwrap().to_str().unwrap();
        assert!(filename.starts_with("item.cgi."));
        assert!(filename.ends_with(".html"));
        assert!(filename.len() > "item.cgi.html".len()); // Has hash
    }

    #[test]
    fn test_path_from_url_different_queries_different_paths() {
        let base = PathBuf::from("/archive");

        let url1 = GenericUrl::from_str(
            "https://netjeff.com/humor/item.cgi?file=Foryouunixhackersoutthere",
        )
        .unwrap();
        let url2 =
            GenericUrl::from_str("https://netjeff.com/humor/item.cgi?file=screw.you").unwrap();

        let path1 = path_from_url(&base, clean_url(&url1));
        let path2 = path_from_url(&base, clean_url(&url2));

        // Paths should be different
        assert_ne!(path1, path2);

        // Both should be in the same directory
        assert_eq!(path1.parent(), path2.parent());
    }

    #[test]
    fn test_path_from_url_ip_address() {
        let base = PathBuf::from("/archive");
        let url = GenericUrl::from_str("http://192.168.1.1/admin").unwrap();
        let cleaned = clean_url(&url);
        let path = path_from_url(&base, cleaned);
        assert_eq!(path, PathBuf::from("/archive/192.168.1.1/admin.html"));
    }
}
