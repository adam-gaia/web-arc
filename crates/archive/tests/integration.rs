use std::path::PathBuf;
use tempfile::TempDir;
use web_arc_model::{ArchiveJob, ArchiveRequest, PageInfo, WebArcSettings};
use webarc::WebArc;

async fn setup() -> (TempDir, WebArc) {
    let temp_dir = TempDir::new().unwrap();
    let settings = WebArcSettings {
        archive_dir: temp_dir.path().join("archive"),
        css_file: temp_dir.path().join("style.css"),
        db_url: format!("sqlite:{}/test.db", temp_dir.path().display()),
        link_redirect_base: "http://localhost:3000/link-redirect?link=".to_string(),
        content_index_dir: temp_dir.path().join("content-index"),
    };
    let archive = WebArc::new(settings).await.unwrap();
    archive.migrate().await.unwrap();
    (temp_dir, archive)
}

fn make_job(title: &str, url: &str, html: &str) -> ArchiveJob {
    ArchiveJob::new(ArchiveRequest {
        html: html.to_string(),
        metadata: PageInfo {
            title: title.to_string(),
            url: url.to_string(),
            tags: vec!["test".to_string()],
            notes: None,
            project_id: None,
            reimport: false,
        },
    })
}

#[tokio::test]
async fn test_save_creates_file_and_db_record() {
    let (_temp, archive) = setup().await;

    let job = make_job(
        "Test Page",
        "https://example.com/test",
        "<html><body><p>Test content</p></body></html>",
    );

    archive.save(job).await.unwrap();

    // Verify file exists (URLs without extension get .html appended)
    let archive_dir = archive.static_dir();
    let expected_path = archive_dir.join("example.com/test.html");
    assert!(
        expected_path.exists(),
        "Expected file at {:?}",
        expected_path
    );

    // Verify DB record exists (via link_redirect)
    let encoded_url = urlencoding::encode("https://example.com/test");
    let result = archive.link_redirect(&encoded_url).await.unwrap();
    assert!(result.is_some(), "Expected DB record for URL");
}

#[tokio::test]
async fn test_save_processes_html_removes_scripts() {
    let (_temp, archive) = setup().await;

    let job = make_job(
        "Test",
        "https://example.com/safe",
        "<html><body><script>evil()</script><p>Safe content</p></body></html>",
    );

    archive.save(job).await.unwrap();

    let encoded_url = urlencoding::encode("https://example.com/safe");
    let result = archive.link_redirect(&encoded_url).await.unwrap();
    let html = result.expect("Expected archived HTML");

    assert!(!html.contains("<script>"), "Scripts should be removed");
    assert!(html.contains("Safe content"), "Content should be preserved");
}

#[tokio::test]
async fn test_save_rewrites_links() {
    let (_temp, archive) = setup().await;

    let job = make_job(
        "Test",
        "https://example.com/links",
        r#"<html><body><a href="https://other.com/page">Link</a></body></html>"#,
    );

    archive.save(job).await.unwrap();

    let encoded_url = urlencoding::encode("https://example.com/links");
    let result = archive.link_redirect(&encoded_url).await.unwrap();
    let html = result.expect("Expected archived HTML");

    assert!(
        html.contains("link-redirect"),
        "Links should be rewritten to use redirect"
    );
    assert!(
        !html.contains(r#"href="https://other.com/page""#),
        "Original link should be replaced"
    );
}

#[tokio::test]
async fn test_save_injects_banner() {
    let (_temp, archive) = setup().await;

    let job = make_job(
        "Banner Test",
        "https://example.com/banner",
        "<html><head></head><body><p>Content</p></body></html>",
    );

    archive.save(job).await.unwrap();

    let encoded_url = urlencoding::encode("https://example.com/banner");
    let result = archive.link_redirect(&encoded_url).await.unwrap();
    let html = result.expect("Expected archived HTML");

    assert!(
        html.contains("__web_arc_banner_host"),
        "Banner should be injected"
    );
    assert!(
        html.contains("https://example.com/banner"),
        "Original URL should appear in banner"
    );
}

#[tokio::test]
async fn test_link_redirect_not_found() {
    let (_temp, archive) = setup().await;

    let encoded_url = urlencoding::encode("https://nonexistent.com/page");
    let result = archive.link_redirect(&encoded_url).await.unwrap();
    assert!(result.is_none(), "Non-existent URL should return None");
}

#[tokio::test]
async fn test_save_multiple_pages_same_domain() {
    let (_temp, archive) = setup().await;

    // Save first page
    let job1 = make_job(
        "Page 1",
        "https://example.com/page1",
        "<html><body><p>Page 1</p></body></html>",
    );
    archive.save(job1).await.unwrap();

    // Save second page
    let job2 = make_job(
        "Page 2",
        "https://example.com/page2",
        "<html><body><p>Page 2</p></body></html>",
    );
    archive.save(job2).await.unwrap();

    // Verify both exist
    let result1 = archive
        .link_redirect(&urlencoding::encode("https://example.com/page1"))
        .await
        .unwrap();
    let result2 = archive
        .link_redirect(&urlencoding::encode("https://example.com/page2"))
        .await
        .unwrap();

    assert!(result1.is_some(), "Page 1 should exist");
    assert!(result2.is_some(), "Page 2 should exist");
    assert!(
        result1.unwrap().contains("Page 1"),
        "Page 1 content should be correct"
    );
    assert!(
        result2.unwrap().contains("Page 2"),
        "Page 2 content should be correct"
    );
}

#[tokio::test]
async fn test_get_content_from_path_file() {
    let (_temp, archive) = setup().await;

    let job = make_job(
        "Test",
        "https://example.com/content.html",
        "<html><body><p>File content</p></body></html>",
    );
    archive.save(job).await.unwrap();

    let file_path = archive.static_dir().join("example.com/content.html");
    let entry = archive.get_content_from_path(&file_path).await.unwrap();

    assert!(entry.is_some(), "Should find the file");
    if let Some(webarc::Entry::HtmlFile(content)) = entry {
        assert!(content.contains("File content"));
    } else {
        panic!("Expected HtmlFile entry");
    }
}

#[tokio::test]
async fn test_get_content_from_path_directory() {
    let (_temp, archive) = setup().await;

    // Save a page to create the directory structure
    let job = make_job(
        "Test",
        "https://example.com/subdir/page",
        "<html><body><p>Content</p></body></html>",
    );
    archive.save(job).await.unwrap();

    // Get the domain directory
    let dir_path = archive.static_dir().join("example.com");
    let entry = archive.get_content_from_path(&dir_path).await.unwrap();

    assert!(entry.is_some(), "Should find the directory");
    if let Some(webarc::Entry::Dir { children, .. }) = entry {
        assert!(!children.is_empty(), "Directory should have children");
    } else {
        panic!("Expected Dir entry");
    }
}

#[tokio::test]
async fn test_get_content_from_path_not_found() {
    let (_temp, archive) = setup().await;

    let nonexistent = archive.static_dir().join("nonexistent/path");
    let entry = archive.get_content_from_path(&nonexistent).await.unwrap();

    assert!(entry.is_none(), "Should return None for nonexistent path");
}
