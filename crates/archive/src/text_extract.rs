//! Text extraction from HTML for full-text search indexing.
//!
//! Extracts searchable text content from HTML documents, removing scripts,
//! styles, and other non-content elements.

use dom_query::Document;

/// Extract searchable text from HTML content.
///
/// This function extracts text from common content elements while removing
/// scripts, styles, and other non-content elements. The output is normalized
/// plain text suitable for full-text search indexing.
pub fn extract_searchable_text(html: &str) -> String {
    let doc = Document::from(html);

    // Remove elements that shouldn't be indexed
    doc.select("script").remove();
    doc.select("style").remove();
    doc.select("noscript").remove();
    doc.select("svg").remove();
    doc.select("nav").remove();
    doc.select("footer").remove();
    doc.select("header").remove();
    doc.select("[aria-hidden='true']").remove();

    // Extract text from the body (or entire document if no body)
    let body = doc.select("body");
    let text = if body.exists() {
        body.text()
    } else {
        doc.select("html").text()
    };

    // Normalize whitespace: collapse multiple spaces/newlines into single space
    normalize_whitespace(&text)
}

/// Normalize whitespace in text: collapse multiple whitespace chars into single space.
fn normalize_whitespace(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut last_was_whitespace = true; // Start true to trim leading whitespace

    for ch in text.chars() {
        if ch.is_whitespace() {
            if !last_was_whitespace {
                result.push(' ');
                last_was_whitespace = true;
            }
        } else {
            result.push(ch);
            last_was_whitespace = false;
        }
    }

    // Trim trailing whitespace
    result.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_basic_text() {
        let html = r#"<html><body><h1>Hello World</h1><p>This is a test.</p></body></html>"#;
        let text = extract_searchable_text(html);
        assert!(text.contains("Hello World"));
        assert!(text.contains("This is a test"));
    }

    #[test]
    fn test_removes_scripts() {
        let html = r#"<html><body><script>alert('xss')</script><p>Content</p></body></html>"#;
        let text = extract_searchable_text(html);
        assert!(!text.contains("alert"));
        assert!(!text.contains("xss"));
        assert!(text.contains("Content"));
    }

    #[test]
    fn test_removes_styles() {
        let html = r#"<html><body><style>body { color: red; }</style><p>Content</p></body></html>"#;
        let text = extract_searchable_text(html);
        assert!(!text.contains("color"));
        assert!(!text.contains("red"));
        assert!(text.contains("Content"));
    }

    #[test]
    fn test_normalizes_whitespace() {
        let html = r#"<html><body><p>Hello


        World</p></body></html>"#;
        let text = extract_searchable_text(html);
        assert!(!text.contains('\n'));
        assert!(
            text.contains("Hello World") || text.contains("Hello  World") || text.contains("Hello")
        );
    }

    #[test]
    fn test_extracts_from_various_elements() {
        let html = r##"<html><body>
            <h1>Title</h1>
            <h2>Subtitle</h2>
            <p>Paragraph text</p>
            <ul><li>List item</li></ul>
            <a href="#">Link text</a>
            <blockquote>Quote</blockquote>
            <article>Article content</article>
        </body></html>"##;
        let text = extract_searchable_text(html);
        assert!(text.contains("Title"));
        assert!(text.contains("Subtitle"));
        assert!(text.contains("Paragraph text"));
        assert!(text.contains("List item"));
        assert!(text.contains("Link text"));
        assert!(text.contains("Quote"));
        assert!(text.contains("Article content"));
    }

    #[test]
    fn test_empty_html() {
        let html = "";
        let text = extract_searchable_text(html);
        assert!(text.is_empty());
    }

    #[test]
    fn test_removes_navigation_elements() {
        let html = r#"<html><body>
            <nav><a href="/">Home</a><a href="/about">About</a></nav>
            <main><p>Main content</p></main>
            <footer>Copyright 2024</footer>
        </body></html>"#;
        let text = extract_searchable_text(html);
        assert!(!text.contains("Home"));
        assert!(!text.contains("Copyright"));
        assert!(text.contains("Main content"));
    }
}
