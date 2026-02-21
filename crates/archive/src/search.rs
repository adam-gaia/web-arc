//! Content search using ripgrep.
//!
//! Searches through text content index files using ripgrep for fast full-text search.

use anyhow::Result;
use std::path::Path;
use std::process::Command;
use tracing::debug;
use uuid::Uuid;

/// Result from content search including the matching snippet.
#[derive(Debug, Clone)]
pub struct ContentSearchResult {
    pub archive_id: Uuid,
    pub snippet: String,
}

/// Search content index files using ripgrep.
///
/// Returns UUIDs of archives that match the query.
/// The `content_dir` should contain `.txt` files named by archive UUID.
pub fn content_search(query: &str, content_dir: &Path, limit: usize) -> Result<Vec<Uuid>> {
    // Skip if query is empty
    if query.trim().is_empty() {
        return Ok(Vec::new());
    }

    // Skip if content directory doesn't exist
    if !content_dir.exists() {
        debug!(
            "Content index directory does not exist: {}",
            content_dir.display()
        );
        return Ok(Vec::new());
    }

    // Run ripgrep to find matching files
    // -l: only print file names (not matching lines)
    // -i: case insensitive
    // --max-count=1: stop after first match in each file (we just need to know if it matches)
    debug!(
        "Running: rg -l -i --max-count=1 '{}' {}",
        query,
        content_dir.display()
    );

    let output = Command::new("rg")
        .args([
            "-l",
            "-i",
            "--max-count=1",
            query,
            content_dir.to_str().unwrap_or("."),
        ])
        .output();

    let output = match output {
        Ok(o) => o,
        Err(e) => {
            // ripgrep not installed or other error
            debug!("Failed to run ripgrep: {}", e);
            return Ok(Vec::new());
        }
    };

    // ripgrep exits with 1 if no matches found (not an error)
    if !output.status.success() && output.status.code() != Some(1) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        debug!("ripgrep error: {}", stderr);
        return Ok(Vec::new());
    }

    // Parse output: one file path per line
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut results = Vec::new();

    for line in stdout.lines() {
        if results.len() >= limit {
            break;
        }

        // Extract UUID from filename
        // Filename format: {uuid}.txt
        if let Some(uuid) = extract_uuid_from_path(line) {
            results.push(uuid);
        }
    }

    debug!(
        "Content search found {} matches for '{}'",
        results.len(),
        query
    );
    Ok(results)
}

/// Search content index files using ripgrep, returning snippets.
///
/// Returns UUIDs and matching text snippets for archives that match the query.
pub fn content_search_with_snippets(
    query: &str,
    content_dir: &Path,
    limit: usize,
) -> Result<Vec<ContentSearchResult>> {
    // Skip if query is empty
    if query.trim().is_empty() {
        return Ok(Vec::new());
    }

    // Skip if content directory doesn't exist
    if !content_dir.exists() {
        debug!(
            "Content index directory does not exist: {}",
            content_dir.display()
        );
        return Ok(Vec::new());
    }

    // Run ripgrep to find matching files with context
    // -i: case insensitive
    // -m 1: max 1 match per file
    // -H: always print filename
    // --no-heading: don't group by file
    // -n: show line numbers (helps with parsing)
    debug!(
        "Running: rg -i -m 1 -H --no-heading '{}' {}",
        query,
        content_dir.display()
    );

    let output = Command::new("rg")
        .args([
            "-i",
            "-m",
            "1",
            "-H",
            "--no-heading",
            query,
            content_dir.to_str().unwrap_or("."),
        ])
        .output();

    let output = match output {
        Ok(o) => o,
        Err(e) => {
            debug!("Failed to run ripgrep: {}", e);
            return Ok(Vec::new());
        }
    };

    // ripgrep exits with 1 if no matches found (not an error)
    if !output.status.success() && output.status.code() != Some(1) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        debug!("ripgrep error: {}", stderr);
        return Ok(Vec::new());
    }

    // Parse output: {filepath}:{line_content}
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut results = Vec::new();
    let mut seen_uuids = std::collections::HashSet::new();

    for line in stdout.lines() {
        if results.len() >= limit {
            break;
        }

        // Format: /path/to/uuid.txt:matching line content
        if let Some((path, raw_snippet)) = line.split_once(':') {
            if let Some(uuid) = extract_uuid_from_path(path) {
                // Only take first match per file
                if seen_uuids.insert(uuid) {
                    // Create centered, highlighted snippet with ~40 chars context on each side
                    let snippet = create_highlighted_snippet(raw_snippet, query, 40);

                    results.push(ContentSearchResult {
                        archive_id: uuid,
                        snippet,
                    });
                }
            }
        }
    }

    debug!(
        "Content search found {} matches with snippets for '{}'",
        results.len(),
        query
    );
    Ok(results)
}

/// Extract UUID from a file path ending in `{uuid}.txt`
fn extract_uuid_from_path(path: &str) -> Option<Uuid> {
    let filename = Path::new(path)
        .file_stem()? // Get filename without extension
        .to_str()?;

    Uuid::parse_str(filename).ok()
}

/// Create a highlighted snippet centered around the match.
///
/// Returns a snippet with:
/// - Context before the match (up to `context_chars`)
/// - The match wrapped in `<mark>` tags
/// - Context after the match (up to `context_chars`)
/// - Ellipsis (...) when truncated
///
/// The line content is HTML-escaped to prevent XSS.
pub fn create_highlighted_snippet(line: &str, query: &str, context_chars: usize) -> String {
    // Find the match position (case-insensitive)
    let line_lower = line.to_lowercase();
    let query_lower = query.to_lowercase();

    if let Some(match_start) = line_lower.find(&query_lower) {
        let match_end = match_start + query.len();

        // Calculate context boundaries
        let start = match_start.saturating_sub(context_chars);
        let end = (match_end + context_chars).min(line.len());

        // Extract the actual matched text (preserving original case)
        let matched_text = &line[match_start..match_end];

        // Build prefix/suffix indicators
        let prefix = if start > 0 { "..." } else { "" };
        let suffix = if end < line.len() { "..." } else { "" };

        // Extract context (HTML-escaped)
        let before = html_escape(&line[start..match_start]);
        let after = html_escape(&line[match_end..end]);
        let matched_escaped = html_escape(matched_text);

        format!(
            "{}{}<mark>{}</mark>{}{}",
            prefix, before, matched_escaped, after, suffix
        )
    } else {
        // Fallback: no match found, just truncate with HTML escaping
        let truncated = if line.len() > 150 {
            format!("{}...", &line[..147])
        } else {
            line.to_string()
        };
        html_escape(&truncated)
    }
}

/// Simple HTML escaping for snippet content.
fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn test_extract_uuid_from_path() {
        let uuid = Uuid::parse_str("550e8400-e29b-41d4-a716-446655440000").unwrap();
        let path = "/tmp/content/550e8400-e29b-41d4-a716-446655440000.txt";
        assert_eq!(extract_uuid_from_path(path), Some(uuid));
    }

    #[test]
    fn test_extract_uuid_from_path_invalid() {
        assert_eq!(extract_uuid_from_path("/tmp/content/not-a-uuid.txt"), None);
        assert_eq!(extract_uuid_from_path("/tmp/content/"), None);
    }

    #[test]
    fn test_content_search_empty_query() {
        let dir = tempdir().unwrap();
        let results = content_search("", dir.path(), 100).unwrap();
        assert!(results.is_empty());
    }

    #[test]
    fn test_content_search_nonexistent_dir() {
        let results = content_search("test", Path::new("/nonexistent/dir"), 100).unwrap();
        assert!(results.is_empty());
    }

    #[test]
    fn test_content_search_finds_matching_file() {
        let dir = tempdir().unwrap();
        let uuid = Uuid::new_v4();
        let file_path = dir.path().join(format!("{}.txt", uuid));
        fs::write(
            &file_path,
            "This is a test document with searchable content",
        )
        .unwrap();

        let results = content_search("searchable", dir.path(), 100).unwrap();
        assert_eq!(results, vec![uuid]);
    }

    #[test]
    fn test_content_search_respects_limit() {
        let dir = tempdir().unwrap();

        // Create multiple matching files
        for _ in 0..5 {
            let uuid = Uuid::new_v4();
            let file_path = dir.path().join(format!("{}.txt", uuid));
            fs::write(&file_path, "common keyword").unwrap();
        }

        let results = content_search("keyword", dir.path(), 2).unwrap();
        assert_eq!(results.len(), 2);
    }

    #[test]
    fn test_content_search_case_insensitive() {
        let dir = tempdir().unwrap();
        let uuid = Uuid::new_v4();
        let file_path = dir.path().join(format!("{}.txt", uuid));
        fs::write(&file_path, "KUBERNETES deployment").unwrap();

        let results = content_search("kubernetes", dir.path(), 100).unwrap();
        assert_eq!(results, vec![uuid]);
    }

    #[test]
    fn test_content_search_no_matches() {
        let dir = tempdir().unwrap();
        let uuid = Uuid::new_v4();
        let file_path = dir.path().join(format!("{}.txt", uuid));
        fs::write(&file_path, "This is some content").unwrap();

        let results = content_search("notfound", dir.path(), 100).unwrap();
        assert!(results.is_empty());
    }

    #[test]
    fn test_content_search_with_snippets() {
        let dir = tempdir().unwrap();
        let uuid = Uuid::new_v4();
        let file_path = dir.path().join(format!("{}.txt", uuid));
        fs::write(
            &file_path,
            "This document talks about Kubernetes deployments",
        )
        .unwrap();

        let results = content_search_with_snippets("kubernetes", dir.path(), 100).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].archive_id, uuid);
        // Should contain the highlighted match
        assert!(results[0].snippet.contains("<mark>Kubernetes</mark>"));
    }

    #[test]
    fn test_content_search_with_snippets_truncates_long_lines() {
        let dir = tempdir().unwrap();
        let uuid = Uuid::new_v4();
        let file_path = dir.path().join(format!("{}.txt", uuid));
        // Create a very long line with keyword in the middle
        let long_content = format!("{}keyword{}", "a".repeat(100), "b".repeat(100));
        fs::write(&file_path, &long_content).unwrap();

        let results = content_search_with_snippets("keyword", dir.path(), 100).unwrap();
        assert_eq!(results.len(), 1);
        // Should have ellipsis on both sides and contain the highlighted match
        assert!(results[0].snippet.starts_with("..."));
        assert!(results[0].snippet.ends_with("..."));
        assert!(results[0].snippet.contains("<mark>keyword</mark>"));
    }

    #[test]
    fn test_create_highlighted_snippet_basic() {
        let snippet = create_highlighted_snippet(
            "This is a test document about kubernetes deployment",
            "kubernetes",
            15,
        );
        assert!(snippet.contains("<mark>kubernetes</mark>"));
        assert!(snippet.contains("about"));
        assert!(snippet.contains("deployment"));
    }

    #[test]
    fn test_create_highlighted_snippet_at_start() {
        let snippet = create_highlighted_snippet("kubernetes is great", "kubernetes", 10);
        // Should not have leading ellipsis
        assert!(!snippet.starts_with("..."));
        assert!(snippet.contains("<mark>kubernetes</mark>"));
        assert!(snippet.contains("is great"));
    }

    #[test]
    fn test_create_highlighted_snippet_at_end() {
        let snippet = create_highlighted_snippet("I love kubernetes", "kubernetes", 10);
        // Should not have trailing ellipsis
        assert!(!snippet.ends_with("..."));
        assert!(snippet.contains("<mark>kubernetes</mark>"));
        assert!(snippet.contains("I love"));
    }

    #[test]
    fn test_create_highlighted_snippet_case_insensitive() {
        let snippet =
            create_highlighted_snippet("This is about KUBERNETES config", "kubernetes", 10);
        // Should preserve original case in the highlight
        assert!(snippet.contains("<mark>KUBERNETES</mark>"));
    }

    #[test]
    fn test_create_highlighted_snippet_html_escaping() {
        let snippet = create_highlighted_snippet(
            "Use <script>alert('xss')</script> with kubernetes",
            "kubernetes",
            50,
        );
        // Should escape HTML in context
        assert!(snippet.contains("&lt;script&gt;"));
        assert!(!snippet.contains("<script>"));
        // But mark tag should be present
        assert!(snippet.contains("<mark>kubernetes</mark>"));
    }

    #[test]
    fn test_create_highlighted_snippet_with_ellipsis() {
        let long_text = format!("{}keyword{}", "a".repeat(100), "b".repeat(100));
        let snippet = create_highlighted_snippet(&long_text, "keyword", 20);
        // Should have ellipsis on both sides
        assert!(snippet.starts_with("..."));
        assert!(snippet.ends_with("..."));
        assert!(snippet.contains("<mark>keyword</mark>"));
    }

    #[test]
    fn test_html_escape() {
        assert_eq!(html_escape("<script>"), "&lt;script&gt;");
        assert_eq!(html_escape("a & b"), "a &amp; b");
        assert_eq!(html_escape("\"quoted\""), "&quot;quoted&quot;");
        assert_eq!(html_escape("it's"), "it&#x27;s");
    }
}
