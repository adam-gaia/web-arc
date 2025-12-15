use anyhow::Result;
use anyhow::bail;
use chrono::{DateTime, Utc};
use dom_query::Document;
use maud::Render;
use maud::html;
use std::path::Path;
use web_archive_db::NewArchive;
use web_archive_model::WebArchiveSettings;

const KEY: &str = "__web_archive";

fn populate_banner_template(metadata: &NewArchive) -> String {
    let timestamp = &metadata.timestamp;
    let url = &metadata.url;

    let mut s = String::new();
    html! {
        div id="__web_archive_meta_banner" {
            div class="__web_archive-meta-inner" {
                div class="__web_archive-meta-row" {
                    span class="__web_archive-meta-label" { "Saved:" }
                    span class="__web_archive-meta-value" { (timestamp) }
                }
            }
            div class="__web_archive-meta-row" {
                span class="__web_archive-meta-label" { "Original URL:" }
                a class="__web_archive-meta-link" href=(url) { (url) }
            }
        }
    }
    .render_to(&mut s);
    s
}

fn banner_style_html(css_file_path: &Path) -> String {
    format!(
        r#"<link rel="stylesheet" href="{}" id="__web_archive_meta_css">"#,
        css_file_path.display()
    )
}

pub fn banner_css_content() -> &'static str {
    indoc::indoc! {r#"
        #__web_archive_meta_banner {
          display: block;
          width: 100%;
          max-width: none;
          position: relative;
          margin: 0;
          padding: 0.4rem 0;p
          background: #fdf6e3;
          border-bottom: 1px solid #ccc;
          z-index: 2147483647;
        }
        #__web_archive_meta_banner .__web_archive-meta-inner {
          width: 100%;
          max-width: 960px;
          margin: 0 auto;
          padding: 0 0.8rem;
        }
        #__web_archive_meta_banner .__web_archive-meta-row {
          display: flex;
          flex-wrap: wrap;
          gap: 0.3rem;
        }
        #__web_archive_meta_banner .__web_archive-meta-label {
          font-weight: 600;
        }
        #__web_archive_meta_banner .__web_archive-meta-link {
          text-decoration: underline;
          word-break: break-all;
        }
    "#}
}

const LINK_REDIRECT: &str = "localhost:3000/link-redirect?link="; // TODO

pub fn process(raw: &str, settings: &WebArchiveSettings, depth: usize) -> Result<String> {
    let doc = Document::from(raw);

    /*
    // Inject header and header styling
    let style = banner_style_html(&settings.css_file);
    let header = populate_banner_template(metadata);
    let body = doc.select("body");
    body.prepend_html(style);
    body.prepend_html(header);
    */

    // Remove <script> tags
    doc.select("script").remove();

    // Replace links
    doc.select("a").iter().for_each(|el| {
        let orig = el.attr("href").unwrap(); // TODO: unwrap_or() to a default page that tells that the link is broken
        let orig = orig.to_string();
        let orig = urlencoding::encode(&orig);
        let redirect = format!("{LINK_REDIRECT}{orig}");
        el.set_attr("href", &redirect);
    });

    // TODO: dl the linked pages/images/video/etc?

    Ok(doc.html().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn test_process_strip_script() {
        let html = "<html><head></head><body><script></script></body></html>";
        let result = process(html, &WebArchiveSettings::new(PathBuf::from("/tmp/foo")), 0).unwrap();
        assert_eq!(
            result,
            "<html><head></head><body></body></html>".to_string()
        );
    }

    #[test]
    fn test_process_strip_multi_script() {
        let html = "<html><head></head><body><script>a</script><script>a</script></body></html>";
        let result = process(html, &WebArchiveSettings::new(PathBuf::from("/tmp/foo")), 0).unwrap();
        assert_eq!(
            result,
            "<html><head></head><body></body></html>".to_string()
        );
    }
}
