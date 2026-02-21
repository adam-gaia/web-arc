//! Asset downloading and management for archived pages.
//!
//! This module handles extracting, downloading, and storing assets (images, CSS, fonts)
//! from archived web pages, then rewriting URLs to point to local copies.

use anyhow::{Context, Result, bail};
use dom_query::Document;
use futures::stream::{self, StreamExt};
use regex::Regex;
use reqwest::Client;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::fs;
use tracing::{debug, warn};
use url::Url;

/// Configuration for asset downloading limits.
#[derive(Debug, Clone)]
pub struct AssetConfig {
    /// Maximum size of a single asset in bytes (default: 10MB)
    pub max_asset_size: u64,
    /// Maximum total size of all assets per page in bytes (default: 50MB)
    pub max_total_size: u64,
    /// Timeout for downloading a single asset (default: 30s)
    pub timeout: Duration,
    /// Maximum number of concurrent downloads (default: 4)
    pub max_concurrent: usize,
}

impl Default for AssetConfig {
    fn default() -> Self {
        Self {
            max_asset_size: 10 * 1024 * 1024, // 10MB
            max_total_size: 50 * 1024 * 1024, // 50MB
            timeout: Duration::from_secs(30),
            max_concurrent: 4,
        }
    }
}

/// Allowed asset types with their file extensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetType {
    Css,
    Image,
    Font,
}

impl AssetType {
    /// Determine asset type from URL or content-type.
    pub fn from_url(url: &str) -> Option<Self> {
        let lower = url.to_lowercase();
        let path = lower.split('?').next().unwrap_or(&lower);

        if path.ends_with(".css") {
            return Some(AssetType::Css);
        }

        // Images
        for ext in &[
            ".jpg", ".jpeg", ".png", ".gif", ".webp", ".svg", ".ico", ".avif",
        ] {
            if path.ends_with(ext) {
                return Some(AssetType::Image);
            }
        }

        // Fonts
        for ext in &[".woff", ".woff2", ".ttf", ".otf", ".eot"] {
            if path.ends_with(ext) {
                return Some(AssetType::Font);
            }
        }

        None
    }

    /// Get file extension for this asset type based on content-type.
    pub fn extension_from_content_type(content_type: &str) -> Option<&'static str> {
        let ct = content_type.to_lowercase();

        // CSS
        if ct.contains("text/css") {
            return Some("css");
        }

        // Images
        if ct.contains("image/jpeg") {
            return Some("jpg");
        }
        if ct.contains("image/png") {
            return Some("png");
        }
        if ct.contains("image/gif") {
            return Some("gif");
        }
        if ct.contains("image/webp") {
            return Some("webp");
        }
        if ct.contains("image/svg") {
            return Some("svg");
        }
        if ct.contains("image/x-icon") || ct.contains("image/vnd.microsoft.icon") {
            return Some("ico");
        }
        if ct.contains("image/avif") {
            return Some("avif");
        }

        // Fonts
        if ct.contains("font/woff2") {
            return Some("woff2");
        }
        if ct.contains("font/woff") || ct.contains("application/font-woff") {
            return Some("woff");
        }
        if ct.contains("font/ttf") || ct.contains("application/x-font-ttf") {
            return Some("ttf");
        }
        if ct.contains("font/otf") {
            return Some("otf");
        }

        None
    }
}

/// Represents a discovered asset URL.
#[derive(Debug, Clone)]
pub struct AssetRef {
    /// The original URL as found in the HTML/CSS
    pub original_url: String,
    /// The resolved absolute URL
    pub absolute_url: Url,
    /// The type of asset
    pub asset_type: AssetType,
}

/// Represents a downloaded asset.
#[derive(Debug)]
pub struct DownloadedAsset {
    /// The original URL
    pub original_url: String,
    /// The local filename (hash-based)
    pub local_filename: String,
    /// The content bytes
    pub content: Vec<u8>,
    /// The asset type
    pub asset_type: AssetType,
}

/// Extract asset URLs from HTML document.
pub fn extract_assets_from_html(html: &str, base_url: &Url) -> Vec<AssetRef> {
    let doc = Document::from(html);
    let mut assets = Vec::new();

    // Extract <img src="...">
    for el in doc.select("img[src]").iter() {
        if let Some(src) = el.attr("src") {
            if let Some(asset) = resolve_asset_url(&src, base_url, Some(AssetType::Image)) {
                assets.push(asset);
            }
        }
        // Also check srcset
        if let Some(srcset) = el.attr("srcset") {
            for asset in parse_srcset(&srcset, base_url) {
                assets.push(asset);
            }
        }
    }

    // Extract <link rel="stylesheet" href="...">
    for el in doc.select("link[rel='stylesheet'][href]").iter() {
        if let Some(href) = el.attr("href") {
            if let Some(asset) = resolve_asset_url(&href, base_url, Some(AssetType::Css)) {
                assets.push(asset);
            }
        }
    }

    // Extract <source src="..."> and <source srcset="...">
    for el in doc.select("source[src], source[srcset]").iter() {
        if let Some(src) = el.attr("src") {
            if let Some(asset) = resolve_asset_url(&src, base_url, Some(AssetType::Image)) {
                assets.push(asset);
            }
        }
        if let Some(srcset) = el.attr("srcset") {
            for asset in parse_srcset(&srcset, base_url) {
                assets.push(asset);
            }
        }
    }

    // Extract <video poster="...">
    for el in doc.select("video[poster]").iter() {
        if let Some(poster) = el.attr("poster") {
            if let Some(asset) = resolve_asset_url(&poster, base_url, Some(AssetType::Image)) {
                assets.push(asset);
            }
        }
    }

    // Extract background images from inline styles
    for el in doc.select("[style]").iter() {
        if let Some(style) = el.attr("style") {
            for asset in extract_urls_from_css(&style, base_url) {
                assets.push(asset);
            }
        }
    }

    // Deduplicate by absolute URL
    let mut seen = std::collections::HashSet::new();
    assets.retain(|a| seen.insert(a.absolute_url.to_string()));

    assets
}

/// Parse srcset attribute and extract URLs.
fn parse_srcset(srcset: &str, base_url: &Url) -> Vec<AssetRef> {
    let mut assets = Vec::new();

    for part in srcset.split(',') {
        let part = part.trim();
        // srcset format: "url descriptor" e.g. "image.jpg 2x" or "image.jpg 300w"
        if let Some(url_part) = part.split_whitespace().next() {
            if let Some(asset) = resolve_asset_url(url_part, base_url, Some(AssetType::Image)) {
                assets.push(asset);
            }
        }
    }

    assets
}

/// Resolve a potentially relative URL to an absolute URL.
fn resolve_asset_url(
    url_str: &str,
    base_url: &Url,
    hint_type: Option<AssetType>,
) -> Option<AssetRef> {
    let url_str = url_str.trim();

    // Skip data URIs and empty URLs
    if url_str.is_empty() || url_str.starts_with("data:") {
        return None;
    }

    // Resolve relative URLs
    let absolute_url = base_url.join(url_str).ok()?;

    // Only allow http/https
    if absolute_url.scheme() != "http" && absolute_url.scheme() != "https" {
        return None;
    }

    // Determine asset type
    let asset_type = hint_type.or_else(|| AssetType::from_url(absolute_url.as_str()))?;

    Some(AssetRef {
        original_url: url_str.to_string(),
        absolute_url,
        asset_type,
    })
}

/// Regex for CSS url() references.
static CSS_URL_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"url\(\s*["']?([^"')]+)["']?\s*\)"#).unwrap());

/// Regex for CSS @import statements.
static CSS_IMPORT_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"@import\s+(?:url\(\s*)?["']([^"']+)["'](?:\s*\))?"#).unwrap());

/// Extract asset URLs from CSS content.
pub fn extract_urls_from_css(css: &str, base_url: &Url) -> Vec<AssetRef> {
    let mut assets = Vec::new();

    // Extract url() references
    for cap in CSS_URL_REGEX.captures_iter(css) {
        if let Some(url_match) = cap.get(1) {
            let url_str = url_match.as_str();
            // Determine type from URL extension
            let hint_type = AssetType::from_url(url_str);
            if let Some(asset) = resolve_asset_url(url_str, base_url, hint_type) {
                assets.push(asset);
            }
        }
    }

    // Extract @import statements
    for cap in CSS_IMPORT_REGEX.captures_iter(css) {
        if let Some(url_match) = cap.get(1) {
            if let Some(asset) =
                resolve_asset_url(url_match.as_str(), base_url, Some(AssetType::Css))
            {
                assets.push(asset);
            }
        }
    }

    assets
}

/// Generate a hash-based filename for an asset.
pub fn hash_filename(content: &[u8], extension: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content);
    let hash = hasher.finalize();
    // Format first 8 bytes as hex
    let hex: String = hash[..8].iter().map(|b| format!("{:02x}", b)).collect();
    format!("{}.{}", hex, extension)
}

/// Get extension from URL path.
pub fn extension_from_url(url: &Url) -> Option<String> {
    url.path()
        .rsplit('/')
        .next()
        .and_then(|filename| filename.rsplit('.').next())
        .filter(|ext| ext.len() <= 10 && ext.chars().all(|c| c.is_alphanumeric()))
        .map(|s| s.to_lowercase())
}

/// Download a single asset with size limits.
pub async fn download_asset(
    client: &Client,
    asset: &AssetRef,
    config: &AssetConfig,
) -> Result<DownloadedAsset> {
    let url = &asset.absolute_url;

    debug!("Downloading asset: {}", url);

    // Make request
    let response = client
        .get(url.as_str())
        .timeout(config.timeout)
        .send()
        .await
        .with_context(|| format!("Failed to fetch {}", url))?;

    // Check status
    if !response.status().is_success() {
        bail!("HTTP {} for {}", response.status(), url);
    }

    // Check content-length if available
    if let Some(len) = response.content_length() {
        if len > config.max_asset_size {
            bail!(
                "Asset too large: {} bytes (max {})",
                len,
                config.max_asset_size
            );
        }
    }

    // Get content-type for extension (extract before consuming response)
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .unwrap_or_default();

    // Download with size limit
    let bytes = response.bytes().await?;

    if bytes.len() as u64 > config.max_asset_size {
        bail!(
            "Asset too large: {} bytes (max {})",
            bytes.len(),
            config.max_asset_size
        );
    }

    // Determine extension
    let extension = AssetType::extension_from_content_type(&content_type)
        .map(|s| s.to_string())
        .or_else(|| extension_from_url(url))
        .unwrap_or_else(|| "bin".to_string());

    let local_filename = hash_filename(&bytes, &extension);

    Ok(DownloadedAsset {
        original_url: asset.original_url.clone(),
        content: bytes.to_vec(),
        local_filename,
        asset_type: asset.asset_type,
    })
}

/// Download multiple assets concurrently.
pub async fn download_assets(
    client: &Client,
    assets: Vec<AssetRef>,
    config: &AssetConfig,
) -> (Vec<DownloadedAsset>, u64) {
    let mut downloaded = Vec::new();
    let mut total_size: u64 = 0;

    let results: Vec<_> = stream::iter(assets)
        .map(|asset| {
            let client = client.clone();
            let config = config.clone();
            async move { download_asset(&client, &asset, &config).await }
        })
        .buffer_unordered(config.max_concurrent)
        .collect()
        .await;

    for result in results {
        match result {
            Ok(asset) => {
                let size = asset.content.len() as u64;
                if total_size + size <= config.max_total_size {
                    total_size += size;
                    downloaded.push(asset);
                } else {
                    warn!("Skipping asset due to total size limit");
                }
            }
            Err(e) => {
                warn!("Failed to download asset: {}", e);
            }
        }
    }

    (downloaded, total_size)
}

/// Save downloaded assets to disk.
pub async fn save_assets(
    assets: &[DownloadedAsset],
    assets_dir: &Path,
) -> Result<HashMap<String, String>> {
    // Create assets directory
    fs::create_dir_all(assets_dir).await?;

    let mut url_map = HashMap::new();

    for asset in assets {
        let path = assets_dir.join(&asset.local_filename);
        fs::write(&path, &asset.content).await?;

        // Map original URL to local path (relative to HTML)
        url_map.insert(
            asset.original_url.clone(),
            format!("assets/{}", asset.local_filename),
        );
    }

    Ok(url_map)
}

/// Rewrite asset URLs in HTML to point to local copies.
pub fn rewrite_html_assets(html: &str, url_map: &HashMap<String, String>) -> String {
    let doc = Document::from(html);

    // Rewrite img src
    for el in doc.select("img[src]").iter() {
        if let Some(src) = el.attr("src") {
            if let Some(local) = url_map.get(src.as_ref()) {
                el.set_attr("src", local);
            }
        }
    }

    // Rewrite img srcset
    for el in doc.select("img[srcset]").iter() {
        if let Some(srcset) = el.attr("srcset") {
            let new_srcset = rewrite_srcset(&srcset, url_map);
            el.set_attr("srcset", &new_srcset);
        }
    }

    // Rewrite link stylesheet href
    for el in doc.select("link[rel='stylesheet'][href]").iter() {
        if let Some(href) = el.attr("href") {
            if let Some(local) = url_map.get(href.as_ref()) {
                el.set_attr("href", local);
            }
        }
    }

    // Rewrite source src and srcset
    for el in doc.select("source[src]").iter() {
        if let Some(src) = el.attr("src") {
            if let Some(local) = url_map.get(src.as_ref()) {
                el.set_attr("src", local);
            }
        }
    }
    for el in doc.select("source[srcset]").iter() {
        if let Some(srcset) = el.attr("srcset") {
            let new_srcset = rewrite_srcset(&srcset, url_map);
            el.set_attr("srcset", &new_srcset);
        }
    }

    // Rewrite video poster
    for el in doc.select("video[poster]").iter() {
        if let Some(poster) = el.attr("poster") {
            if let Some(local) = url_map.get(poster.as_ref()) {
                el.set_attr("poster", local);
            }
        }
    }

    // Rewrite inline styles
    for el in doc.select("[style]").iter() {
        if let Some(style) = el.attr("style") {
            let new_style = rewrite_css_urls(&style, url_map);
            if new_style != style.as_ref() {
                el.set_attr("style", &new_style);
            }
        }
    }

    doc.html().to_string()
}

/// Rewrite srcset attribute URLs.
fn rewrite_srcset(srcset: &str, url_map: &HashMap<String, String>) -> String {
    srcset
        .split(',')
        .map(|part| {
            let part = part.trim();
            let parts: Vec<&str> = part.split_whitespace().collect();
            if let Some(url) = parts.first() {
                if let Some(local) = url_map.get(*url) {
                    if parts.len() > 1 {
                        format!("{} {}", local, parts[1..].join(" "))
                    } else {
                        local.clone()
                    }
                } else {
                    part.to_string()
                }
            } else {
                part.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Rewrite url() references in CSS.
pub fn rewrite_css_urls(css: &str, url_map: &HashMap<String, String>) -> String {
    CSS_URL_REGEX
        .replace_all(css, |caps: &regex::Captures| {
            if let Some(url_match) = caps.get(1) {
                let url = url_match.as_str();
                if let Some(local) = url_map.get(url) {
                    format!("url(\"{}\")", local)
                } else {
                    caps[0].to_string()
                }
            } else {
                caps[0].to_string()
            }
        })
        .to_string()
}

/// Rewrite @import and url() in CSS file content.
pub fn rewrite_css_content(css: &str, url_map: &HashMap<String, String>) -> String {
    let mut result = css.to_string();

    // Rewrite @import
    result = CSS_IMPORT_REGEX
        .replace_all(&result, |caps: &regex::Captures| {
            if let Some(url_match) = caps.get(1) {
                let url = url_match.as_str();
                if let Some(local) = url_map.get(url) {
                    format!("@import \"{}\"", local)
                } else {
                    caps[0].to_string()
                }
            } else {
                caps[0].to_string()
            }
        })
        .to_string();

    // Rewrite url()
    result = rewrite_css_urls(&result, url_map);

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_asset_type_from_url() {
        assert_eq!(AssetType::from_url("style.css"), Some(AssetType::Css));
        assert_eq!(AssetType::from_url("image.jpg"), Some(AssetType::Image));
        assert_eq!(AssetType::from_url("image.PNG"), Some(AssetType::Image));
        assert_eq!(AssetType::from_url("font.woff2"), Some(AssetType::Font));
        assert_eq!(AssetType::from_url("script.js"), None);
        assert_eq!(
            AssetType::from_url("https://example.com/pic.webp?v=1"),
            Some(AssetType::Image)
        );
    }

    #[test]
    fn test_extract_assets_from_html() {
        let html = r#"
            <html>
            <head>
                <link rel="stylesheet" href="/styles/main.css">
            </head>
            <body>
                <img src="/images/logo.png">
                <img src="photo.jpg" srcset="photo-2x.jpg 2x, photo-3x.jpg 3x">
            </body>
            </html>
        "#;
        let base = Url::parse("https://example.com/page/").unwrap();
        let assets = extract_assets_from_html(html, &base);

        assert_eq!(assets.len(), 5);
        assert!(
            assets
                .iter()
                .any(|a| a.absolute_url.as_str() == "https://example.com/styles/main.css")
        );
        assert!(
            assets
                .iter()
                .any(|a| a.absolute_url.as_str() == "https://example.com/images/logo.png")
        );
        assert!(
            assets
                .iter()
                .any(|a| a.absolute_url.as_str() == "https://example.com/page/photo.jpg")
        );
    }

    #[test]
    fn test_extract_urls_from_css() {
        let css = r#"
            @import "other.css";
            body { background: url('/images/bg.png'); }
            .icon { background-image: url("icons/star.svg"); }
        "#;
        let base = Url::parse("https://example.com/css/").unwrap();
        let assets = extract_urls_from_css(css, &base);

        assert_eq!(assets.len(), 3);
        assert!(
            assets
                .iter()
                .any(|a| a.absolute_url.as_str() == "https://example.com/css/other.css")
        );
        assert!(
            assets
                .iter()
                .any(|a| a.absolute_url.as_str() == "https://example.com/images/bg.png")
        );
    }

    #[test]
    fn test_hash_filename() {
        let content = b"test content";
        let filename = hash_filename(content, "png");
        assert!(filename.ends_with(".png"));
        assert!(filename.len() > 5);
    }

    #[test]
    fn test_rewrite_html_assets() {
        let html = r#"<html><body><img src="/images/logo.png"></body></html>"#;
        let mut url_map = HashMap::new();
        url_map.insert(
            "/images/logo.png".to_string(),
            "assets/abc123.png".to_string(),
        );

        let result = rewrite_html_assets(html, &url_map);
        assert!(result.contains(r#"src="assets/abc123.png""#));
    }

    #[test]
    fn test_rewrite_css_urls() {
        let css = r#"body { background: url('/bg.png'); }"#;
        let mut url_map = HashMap::new();
        url_map.insert("/bg.png".to_string(), "assets/def456.png".to_string());

        let result = rewrite_css_urls(css, &url_map);
        assert!(result.contains(r#"url("assets/def456.png")"#));
    }
}
