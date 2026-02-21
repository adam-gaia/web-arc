use anyhow::Result;
use chrono::{DateTime, Utc};
use dom_query::Document;
use maud::{Render, html};
use url::Url;
use uuid::Uuid;
use web_arc_db::NewArchive;
use web_arc_model::WebArcSettings;

/// Extended metadata for banner display (includes notes and archive ID)
#[derive(Debug, Clone)]
pub struct BannerMetadata {
    pub id: Uuid,
    pub title: String,
    pub url: String,
    pub tags: Vec<String>,
    pub notes: Option<String>,
    pub timestamp: DateTime<Utc>,
}

impl From<&NewArchive> for BannerMetadata {
    fn from(archive: &NewArchive) -> Self {
        BannerMetadata {
            id: Uuid::nil(), // Will be overridden when available
            title: archive.title.clone(),
            url: archive.url.clone(),
            tags: archive.tags.clone(),
            notes: None,
            timestamp: archive.timestamp,
        }
    }
}

/// Build breadcrumb segments from the archive URL
fn build_breadcrumbs(url: &str) -> Vec<(String, String)> {
    // Parse URL to extract path components
    let parsed = match url::Url::parse(url) {
        Ok(u) => u,
        Err(_) => return vec![],
    };

    let host = parsed.host_str().unwrap_or("");
    let path = parsed.path();

    // Build breadcrumb trail: archive / domain / path / components
    let mut breadcrumbs = Vec::new();

    // Archive index link
    breadcrumbs.push(("archive".to_string(), "/".to_string()));

    // Domain link
    if !host.is_empty() {
        breadcrumbs.push((host.to_string(), format!("/archive/{}/", host)));
    }

    // Path components
    let path_parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let mut accumulated_path = format!("/archive/{}", host);

    for (i, part) in path_parts.iter().enumerate() {
        accumulated_path.push('/');
        accumulated_path.push_str(part);

        // Add .html extension if needed for display
        let display = if i == path_parts.len() - 1 && !part.contains('.') {
            format!("{}.html", part)
        } else {
            part.to_string()
        };

        // Last component is not a link
        if i == path_parts.len() - 1 {
            breadcrumbs.push((display, String::new()));
        } else {
            breadcrumbs.push((display, format!("{}/", accumulated_path)));
        }
    }

    breadcrumbs
}

/// Generate the banner HTML content (used inside shadow DOM)
fn banner_html_content(metadata: &BannerMetadata) -> String {
    let timestamp = &metadata.timestamp;
    let url = &metadata.url;
    let archive_id = metadata.id.to_string();

    // Format timestamp for display: "Jan 15, 2024 at 10:30 AM UTC"
    let formatted_time = timestamp.format("%b %d, %Y at %I:%M %p UTC").to_string();
    // ISO 8601 format for the datetime attribute
    let iso_time = timestamp.to_rfc3339();

    // Home icon SVG
    let home_icon = r#"<svg width="14" height="14" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M10 20v-6h4v6h5v-8h3L12 3 2 12h3v8z"/></svg>"#;

    // Archive icon SVG with explicit dimensions to prevent page CSS interference
    let archive_icon = r#"<svg width="12" height="12" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M20 6h-8l-2-2H4c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V8c0-1.1-.9-2-2-2zm-1 12H5v-2h14v2zm0-4H5v-2h14v2z"/></svg>"#;

    // Build breadcrumbs
    let breadcrumbs = build_breadcrumbs(url);

    // Escape values for JSON strings (inside double quotes)
    let title_escaped = metadata
        .title
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    let notes_escaped = metadata
        .notes
        .as_deref()
        .unwrap_or("")
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    let tags_json = serde_json::to_string(&metadata.tags).unwrap_or_else(|_| "[]".to_string());

    let mut s = String::new();
    html! {
        div class="banner" data-archive-id=(archive_id) {
            // Top bar with home, breadcrumbs, and actions
            div class="top-bar" {
                a class="home-btn" href="/" title="Archive Index" {
                    (maud::PreEscaped(home_icon))
                }
                nav class="breadcrumbs" {
                    @for (i, (name, link)) in breadcrumbs.iter().enumerate() {
                        @if i > 0 {
                            span class="breadcrumb-sep" { " / " }
                        }
                        @if link.is_empty() {
                            span class="breadcrumb-current" { (name) }
                        } @else {
                            a class="breadcrumb-link" href=(link) { (name) }
                        }
                    }
                }
                div class="top-actions" {
                    a class="action-btn reimport-btn" href=(url) target="_blank" rel="noopener" title="Visit the original page to re-import with updated content" {
                        "Visit to re-import"
                    }
                }
            }
            // Main content
            div class="inner" {
                span class="badge" {
                    (maud::PreEscaped(archive_icon))
                    "Archived"
                }
                div class="row" {
                    span class="label" { "Saved:" }
                    time class="value" datetime=(iso_time) data-webarc-time="true" {
                        (formatted_time)
                    }
                }
                div class="row" {
                    span class="label" { "Source:" }
                    a class="link" href=(url) target="_blank" rel="noopener" { (url) }
                }
                @if !metadata.tags.is_empty() {
                    div class="row tags-row" data-tags-row="true" {
                        span class="label" { "Tags:" }
                        div class="tags" {
                            @for tag in &metadata.tags {
                                span class="tag-badge" { (tag) }
                            }
                        }
                    }
                }
                @if let Some(notes) = &metadata.notes {
                    @if !notes.trim().is_empty() {
                        div class="row notes-row" data-notes-row="true" {
                            span class="label" { "Notes:" }
                            span class="notes-text" { (notes) }
                        }
                    }
                }
                button class="edit-btn" data-edit-btn="true" title="Edit metadata" {
                    "Edit"
                }
            }
            // Inline edit form (collapsed by default)
            div class="edit-panel" data-edit-panel="true" style="display:none" {
                div class="edit-form" {
                    div class="edit-field" {
                        label for="edit-title" { "Title" }
                        input id="edit-title" type="text" value=(metadata.title);
                    }
                    div class="edit-field" {
                        label for="edit-tags" { "Tags" }
                        input id="edit-tags" type="text" placeholder="comma-separated" value=(metadata.tags.join(", "));
                    }
                    div class="edit-field edit-field-notes" {
                        label for="edit-notes" { "Notes" }
                        input id="edit-notes" type="text" value=(metadata.notes.as_deref().unwrap_or(""));
                    }
                    div class="edit-actions" {
                        button class="btn btn-secondary" data-cancel-btn="true" { "Cancel" }
                        button class="btn btn-primary" data-save-btn="true" { "Save" }
                    }
                }
            }
        }
        // Hidden data for JavaScript
        script data-webarc-keep type="application/json" id="__webarc_metadata" {
            (maud::PreEscaped(format!(r#"{{"id":"{}","title":"{}","notes":"{}","tags":{}}}"#, archive_id, title_escaped, notes_escaped, tags_json)))
        }
    }
    .render_to(&mut s);
    s
}

/// Generate the complete Shadow DOM banner with inline CSS and initialization script.
/// Shadow DOM provides complete CSS isolation from the host page.
fn shadow_dom_banner(metadata: &BannerMetadata) -> String {
    let css = shadow_dom_css();
    let html = banner_html_content(metadata);

    // Escape for JavaScript template literal inside a <script> tag:
    // 1. Backslashes -> double backslash (must be first)
    // 2. Backticks -> escaped backtick (template literal delimiter)
    // 3. ${...} -> escaped (template literal interpolation)
    // 4. </script -> <\/script (prevent HTML parser from closing outer script tag)
    // 5. </style -> <\/style (same reason, for safety)
    let css_escaped = css
        .replace('\\', "\\\\")
        .replace('`', "\\`")
        .replace("${", "\\${");
    let html_escaped = html
        .replace('\\', "\\\\")
        .replace('`', "\\`")
        .replace("${", "\\${")
        .replace("</script", "<\\/script")
        .replace("</style", "<\\/style");

    format!(
        r#"<div id="__web_arc_banner_host"></div>
<script data-webarc-keep>
(function() {{
  var host = document.getElementById('__web_arc_banner_host');
  if (!host) return;

  // Detect and counter page-level CSS inversions that could affect the banner
  function hasInversion(el) {{
    if (!el) return false;
    var style = window.getComputedStyle(el);
    var filter = style.filter || style.webkitFilter || '';
    return filter.includes('invert');
  }}

  // Check for DarkReader or page-level inversions
  var hasDarkReader = document.querySelector('meta[name="darkreader"]') !== null ||
                       document.querySelector('style.darkreader') !== null;

  if (hasDarkReader) {{
    host.style.setProperty('filter', 'none', 'important');
  }}

  // Counter page-level inversion if detected
  if (hasInversion(document.documentElement) || hasInversion(document.body)) {{
    host.style.setProperty('filter', 'invert(1)', 'important');
  }}

  var shadow = host.attachShadow({{ mode: 'closed' }});
  shadow.innerHTML = `<style>{css_escaped}</style>{html_escaped}`;

  // Format timestamp in local timezone
  var el = shadow.querySelector('time[data-webarc-time]');
  if (el && el.dateTime) {{
    var d = new Date(el.dateTime);
    if (!isNaN(d)) {{
      var opts = {{ year: 'numeric', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' }};
      el.textContent = d.toLocaleString(undefined, opts);
    }}
  }}

  // Inline edit panel functionality
  var editPanel = shadow.querySelector('[data-edit-panel]');
  var editBtn = shadow.querySelector('[data-edit-btn]');
  var cancelBtn = shadow.querySelector('[data-cancel-btn]');
  var saveBtn = shadow.querySelector('[data-save-btn]');
  var banner = shadow.querySelector('.banner');
  var archiveId = banner ? banner.getAttribute('data-archive-id') : null;

  function openEditPanel() {{
    if (editPanel) {{
      editPanel.style.display = 'block';
      editBtn.style.display = 'none';
      var titleInput = shadow.querySelector('#edit-title');
      if (titleInput) titleInput.focus();
    }}
  }}

  function closeEditPanel() {{
    if (editPanel) {{
      editPanel.style.display = 'none';
      editBtn.style.display = '';
    }}
  }}

  if (editBtn) {{
    editBtn.addEventListener('click', openEditPanel);
  }}

  if (cancelBtn) {{
    cancelBtn.addEventListener('click', closeEditPanel);
  }}

  // Save functionality
  if (saveBtn && archiveId) {{
    saveBtn.addEventListener('click', function() {{
      var titleInput = shadow.querySelector('#edit-title');
      var tagsInput = shadow.querySelector('#edit-tags');
      var notesInput = shadow.querySelector('#edit-notes');

      var title = titleInput ? titleInput.value.trim() : '';
      var tagsStr = tagsInput ? tagsInput.value : '';
      var notes = notesInput ? notesInput.value.trim() : '';

      var tags = tagsStr.split(',').map(function(t) {{ return t.trim(); }}).filter(function(t) {{ return t.length > 0; }});

      saveBtn.disabled = true;
      saveBtn.textContent = 'Saving...';

      fetch('/api/archive/' + archiveId, {{
        method: 'PATCH',
        headers: {{ 'Content-Type': 'application/json' }},
        body: JSON.stringify({{ title: title, tags: tags, notes: notes }})
      }})
      .then(function(res) {{
        if (res.ok) {{
          window.location.reload();
        }} else {{
          alert('Failed to save changes');
        }}
      }})
      .catch(function(err) {{
        alert('Error saving: ' + err.message);
      }})
      .finally(function() {{
        saveBtn.disabled = false;
        saveBtn.textContent = 'Save';
      }});
    }});
  }}
}})();
</script>"#
    )
}

/// Minimal host element styling injected into the main document.
/// This is the only CSS that could potentially be affected by page styles,
/// but with !important and a unique ID, conflicts are extremely unlikely.
fn host_element_style() -> &'static str {
    r#"<style id="__web_arc_host_style">
#__web_arc_banner_host {
  /* Reset all inherited styles */
  all: initial !important;
  display: block !important;
  position: relative !important;
  z-index: 2147483647 !important;
  margin: 0 !important;
  padding: 0 !important;
  /* Prevent any inherited filters from affecting the banner */
  filter: none !important;
  -webkit-filter: none !important;
  /* Reset any color scheme inversions */
  color-scheme: light !important;
  /* Prevent mix-blend-mode issues */
  mix-blend-mode: normal !important;
  isolation: isolate !important;
  /* Reset transforms that could cause issues */
  transform: none !important;
  /* Ensure visibility */
  opacity: 1 !important;
  visibility: visible !important;
  /* Reset background in case inherited */
  background: transparent !important;
}
</style>"#
}

/// Archive favicon as a data URI SVG (a simple archive/folder icon in purple)
fn archive_favicon_data_uri() -> &'static str {
    "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='%237c3aed'%3E%3Cpath d='M20 6h-8l-2-2H4c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V8c0-1.1-.9-2-2-2zm-1 12H5v-2h14v2zm0-4H5v-2h14v2z'/%3E%3C/svg%3E"
}

/// CSS for the banner inside Shadow DOM.
/// Simpler selectors since Shadow DOM provides complete isolation.
fn shadow_dom_css() -> &'static str {
    indoc::indoc! {r#"
        :host {
          all: initial;
          display: block;
          /* Explicit color scheme to prevent OS dark mode interference */
          color-scheme: light;
        }
        .banner {
          display: block;
          width: 100%;
          margin: 0;
          padding: 0;
          /* Use explicit RGB colors to prevent any color manipulation */
          background: linear-gradient(to bottom, rgb(30, 27, 75) 0%, rgb(49, 46, 129) 100%);
          border-top: 4px solid rgb(124, 58, 237);
          border-bottom: 2px solid rgb(76, 29, 149);
          box-shadow: 0 4px 20px rgba(0, 0, 0, 0.5);
          font-family: ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
          font-size: 13px;
          line-height: 1.4;
          color: rgb(224, 231, 255);
          box-sizing: border-box;
          /* Ensure no filter inheritance */
          filter: none;
          -webkit-filter: none;
        }
        *, *::before, *::after {
          box-sizing: border-box;
        }
        /* Top bar with home, breadcrumbs, actions */
        .top-bar {
          display: flex;
          align-items: center;
          gap: 0.75rem;
          padding: 0.4rem 1rem;
          background: rgba(0, 0, 0, 0.2);
          border-bottom: 1px solid rgba(124, 58, 237, 0.3);
        }
        .home-btn {
          display: inline-flex;
          align-items: center;
          justify-content: center;
          width: 28px;
          height: 28px;
          background: rgba(124, 58, 237, 0.25);
          border: 1px solid rgba(124, 58, 237, 0.4);
          border-radius: 4px;
          color: #c4b5fd;
          text-decoration: none;
          transition: all 0.15s ease;
        }
        .home-btn:hover {
          background: rgba(124, 58, 237, 0.4);
          border-color: rgba(124, 58, 237, 0.6);
          color: #e0e7ff;
        }
        .breadcrumbs {
          flex: 1;
          display: flex;
          flex-wrap: wrap;
          align-items: center;
          gap: 0;
          font-size: 12px;
          color: #a5b4fc;
        }
        .breadcrumb-sep {
          color: #6366f1;
          margin: 0 0.25rem;
        }
        .breadcrumb-link {
          color: #93c5fd;
          text-decoration: none;
          transition: color 0.15s;
        }
        .breadcrumb-link:hover {
          color: #bfdbfe;
          text-decoration: underline;
        }
        .breadcrumb-current {
          color: #e0e7ff;
          font-weight: 500;
        }
        .top-actions {
          display: flex;
          gap: 0.5rem;
        }
        .action-btn {
          padding: 0.3rem 0.6rem;
          font-size: 11px;
          font-family: inherit;
          text-decoration: none;
          border-radius: 4px;
          cursor: pointer;
          transition: all 0.15s ease;
        }
        .reimport-btn {
          background: rgba(59, 130, 246, 0.2);
          border: 1px solid rgba(59, 130, 246, 0.4);
          color: #93c5fd;
        }
        .reimport-btn:hover {
          background: rgba(59, 130, 246, 0.35);
          border-color: rgba(59, 130, 246, 0.6);
          color: #bfdbfe;
        }
        /* Main content area */
        .inner {
          display: flex;
          flex-wrap: wrap;
          align-items: center;
          gap: 1rem;
          width: 100%;
          max-width: 1200px;
          margin: 0 auto;
          padding: 0.6rem 1rem;
        }
        .badge {
          display: inline-flex;
          align-items: center;
          gap: 0.4rem;
          background: rgba(124, 58, 237, 0.3);
          border: 1px solid #7c3aed;
          border-radius: 4px;
          padding: 0.25rem 0.6rem;
          font-size: 11px;
          font-weight: 700;
          text-transform: uppercase;
          letter-spacing: 0.05em;
          color: #c4b5fd;
        }
        .badge svg {
          width: 12px;
          height: 12px;
          fill: currentColor;
          flex-shrink: 0;
        }
        .row {
          display: flex;
          flex-wrap: wrap;
          align-items: baseline;
          gap: 0.4rem;
        }
        .label {
          font-weight: 600;
          color: #a5b4fc;
          font-size: 12px;
        }
        .value {
          color: #e0e7ff;
        }
        .link {
          color: #93c5fd;
          text-decoration: none;
          word-break: break-all;
          transition: color 0.15s;
        }
        .link:hover {
          color: #bfdbfe;
          text-decoration: underline;
        }
        .tags {
          display: flex;
          flex-wrap: wrap;
          gap: 0.3rem;
        }
        .tag-badge {
          display: inline-block;
          background: rgba(124, 58, 237, 0.25);
          border: 1px solid rgba(124, 58, 237, 0.5);
          border-radius: 3px;
          padding: 0.15rem 0.4rem;
          font-size: 11px;
          color: #c4b5fd;
        }
        .notes-row {
          max-width: 400px;
        }
        .notes-text {
          color: #a5b4fc;
          font-size: 12px;
          font-style: italic;
        }
        .edit-btn {
          margin-left: auto;
          padding: 0.3rem 0.7rem;
          font-size: 11px;
          font-family: inherit;
          background: rgba(124, 58, 237, 0.2);
          border: 1px solid rgba(124, 58, 237, 0.4);
          border-radius: 4px;
          color: #c4b5fd;
          cursor: pointer;
          transition: all 0.15s ease;
        }
        .edit-btn:hover {
          background: rgba(124, 58, 237, 0.35);
          border-color: rgba(124, 58, 237, 0.6);
        }
        /* Inline edit panel */
        .edit-panel {
          background: rgba(0, 0, 0, 0.25);
          border-top: 1px solid rgba(124, 58, 237, 0.3);
          padding: 0.75rem 1rem;
        }
        .edit-form {
          display: flex;
          flex-wrap: wrap;
          align-items: flex-end;
          gap: 0.75rem;
          max-width: 1200px;
          margin: 0 auto;
        }
        .edit-field {
          display: flex;
          flex-direction: column;
          gap: 0.25rem;
        }
        .edit-field label {
          font-size: 10px;
          font-weight: 600;
          color: #a5b4fc;
          text-transform: uppercase;
          letter-spacing: 0.05em;
        }
        .edit-field input {
          padding: 0.4rem 0.6rem;
          font-family: inherit;
          font-size: 12px;
          background: rgba(0, 0, 0, 0.3);
          border: 1px solid rgba(124, 58, 237, 0.3);
          border-radius: 4px;
          color: #e0e7ff;
          outline: none;
          transition: border-color 0.15s;
          min-width: 150px;
        }
        .edit-field input:focus {
          border-color: #7c3aed;
        }
        .edit-field input::placeholder {
          color: #6366f1;
          font-size: 11px;
        }
        .edit-field-notes {
          flex: 1;
          min-width: 200px;
        }
        .edit-field-notes input {
          width: 100%;
        }
        .edit-actions {
          display: flex;
          gap: 0.5rem;
        }
        .btn {
          padding: 0.4rem 0.8rem;
          font-family: inherit;
          font-size: 11px;
          font-weight: 500;
          border: none;
          border-radius: 4px;
          cursor: pointer;
          transition: all 0.15s ease;
        }
        .btn-secondary {
          background: rgba(255, 255, 255, 0.1);
          color: #a5b4fc;
        }
        .btn-secondary:hover {
          background: rgba(255, 255, 255, 0.15);
        }
        .btn-primary {
          background: #7c3aed;
          color: white;
        }
        .btn-primary:hover {
          background: #6d28d9;
        }
        .btn-primary:disabled {
          opacity: 0.5;
          cursor: not-allowed;
        }
        @media (max-width: 600px) {
          .top-bar {
            flex-wrap: wrap;
          }
          .breadcrumbs {
            order: 3;
            width: 100%;
            margin-top: 0.25rem;
          }
          .inner {
            flex-direction: column;
            align-items: flex-start;
            gap: 0.5rem;
          }
          .edit-btn {
            margin-left: 0;
            margin-top: 0.5rem;
          }
          .edit-form {
            flex-direction: column;
            align-items: stretch;
          }
          .edit-field {
            width: 100%;
          }
          .edit-field input {
            width: 100%;
          }
        }
    "#}
}

/// Legacy banner CSS content - kept for external CSS file generation.
/// This is still used when initializing the archive directory.
pub fn banner_css_content() -> &'static str {
    shadow_dom_css()
}

/// Resolve a potentially relative URL to an absolute URL.
/// Returns None for links that shouldn't be rewritten (hash-only, javascript:, mailto:, etc.)
fn resolve_url(href: &str, base_url: Option<&Url>) -> Option<String> {
    let trimmed = href.trim();

    // Skip empty hrefs
    if trimmed.is_empty() {
        return None;
    }

    // Skip hash-only links (anchor links within the page)
    if trimmed.starts_with('#') {
        return None;
    }

    // Skip javascript: and other non-http schemes
    if trimmed.starts_with("javascript:")
        || trimmed.starts_with("mailto:")
        || trimmed.starts_with("tel:")
        || trimmed.starts_with("data:")
    {
        return None;
    }

    // Already absolute URL
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Some(trimmed.to_string());
    }

    // Protocol-relative URL (//example.com/path)
    if trimmed.starts_with("//") {
        return Some(format!("https:{}", trimmed));
    }

    // Relative URL - resolve against base if available
    if let Some(base) = base_url {
        match base.join(trimmed) {
            Ok(resolved) => Some(resolved.to_string()),
            Err(_) => None, // Invalid URL, skip rewriting
        }
    } else {
        // No base URL, can't resolve relative links
        None
    }
}

/// Process HTML for saving: strips scripts and rewrites links, but NO banner injection.
/// Banner is injected at serve time via `inject_banner()`.
pub fn process_for_save(
    raw: &str,
    settings: &WebArcSettings,
    base_url: Option<&Url>,
) -> Result<String> {
    let doc = Document::from(raw);

    // Remove <script> tags (except those marked with data-webarc-keep)
    doc.select("script:not([data-webarc-keep])").remove();

    // Remove DarkReader extension styles and elements
    // DarkReader injects various elements we don't want to preserve
    doc.select("style.darkreader").remove();
    doc.select("style[class*='darkreader']").remove();
    doc.select("meta[name='darkreader-lock']").remove();
    doc.select("meta[name='darkreader']").remove();

    // Remove inline DarkReader attributes from elements
    // These are data-darkreader-inline-* attributes added to elements
    let darkreader_attrs = [
        "data-darkreader-inline-bgcolor",
        "data-darkreader-inline-color",
        "data-darkreader-inline-border",
        "data-darkreader-inline-border-top",
        "data-darkreader-inline-border-right",
        "data-darkreader-inline-border-bottom",
        "data-darkreader-inline-border-left",
        "data-darkreader-inline-outline",
        "data-darkreader-inline-fill",
        "data-darkreader-inline-stroke",
        "data-darkreader-inline-boxshadow",
        "data-darkreader-inline-invert",
    ];
    for attr in darkreader_attrs {
        doc.select(&format!("[{attr}]")).iter().for_each(|el| {
            el.remove_attr(attr);
        });
    }

    // Replace links - resolve relative URLs to absolute first
    doc.select("a").iter().for_each(|el| {
        if let Some(orig) = el.attr("href") {
            let orig = orig.to_string();

            // Try to resolve the URL (handles relative -> absolute conversion)
            if let Some(absolute_url) = resolve_url(&orig, base_url) {
                let encoded = urlencoding::encode(&absolute_url);
                let redirect = format!("{}{encoded}", settings.link_redirect_base);
                el.set_attr("href", &redirect);
            }
            // If resolve_url returns None, we leave the link unchanged
            // (for hash links, javascript:, etc.)
        }
    });

    Ok(doc.html().to_string())
}

/// Inject banner, title prefix, and favicon into HTML at serve time.
/// Uses Shadow DOM for complete CSS isolation from the host page.
pub fn inject_banner(
    html: &str,
    metadata: &BannerMetadata,
    _settings: &WebArcSettings,
) -> Result<String> {
    let doc = Document::from(html);

    // Inject Shadow DOM banner (includes host element, script, and inline styles)
    let banner = shadow_dom_banner(metadata);
    let host_style = host_element_style();
    let body = doc.select("body");
    body.prepend_html(banner);

    // Inject host element styling into head
    let head = doc.select("head");
    if head.exists() {
        head.append_html(host_style.to_string());
    }

    // Prepend "[Archived] " to page title
    let title_sel = doc.select("title");
    if title_sel.exists() {
        for title in title_sel.iter() {
            let current = title.text().to_string();
            if !current.starts_with("[Archived]") {
                title.set_html(format!("[Archived] {}", current));
            }
        }
    } else {
        // No title exists, insert one in head
        let head = doc.select("head");
        if head.exists() {
            head.append_html("<title>[Archived]</title>");
        }
    }

    // Replace favicon links with archive favicon
    let favicon_uri = archive_favicon_data_uri();
    let favicon_selectors = [
        "link[rel='icon']",
        "link[rel='shortcut icon']",
        "link[rel='apple-touch-icon']",
        "link[rel='apple-touch-icon-precomposed']",
    ];
    for selector in favicon_selectors {
        doc.select(selector).iter().for_each(|el| {
            el.set_attr("href", favicon_uri);
        });
    }

    // If no favicon exists, add one
    let has_favicon = favicon_selectors.iter().any(|s| doc.select(s).exists());
    if !has_favicon {
        let head = doc.select("head");
        if head.exists() {
            let favicon_link = format!(
                r#"<link rel="icon" href="{}" type="image/svg+xml">"#,
                favicon_uri
            );
            head.append_html(favicon_link);
        }
    }

    Ok(doc.html().to_string())
}

/// Legacy process function - kept for compatibility with tests.
/// Calls process_for_save() and optionally inject_banner().
pub fn process(
    raw: &str,
    settings: &WebArcSettings,
    metadata: Option<&NewArchive>,
    _depth: usize,
) -> Result<String> {
    // Use metadata URL as base URL if available, otherwise None
    let base_url = metadata.and_then(|m| Url::parse(&m.url).ok());
    let processed = process_for_save(raw, settings, base_url.as_ref())?;

    match metadata {
        Some(meta) => {
            let banner_meta = BannerMetadata::from(meta);
            inject_banner(&processed, &banner_meta, settings)
        }
        None => Ok(processed),
    }
}

/// Process function with explicit base URL for testing link resolution.
#[cfg(test)]
pub fn process_with_base_url(
    raw: &str,
    settings: &WebArcSettings,
    base_url: &Url,
) -> Result<String> {
    process_for_save(raw, settings, Some(base_url))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    use insta::assert_snapshot;
    use std::path::PathBuf;

    fn test_settings() -> WebArcSettings {
        WebArcSettings::new(PathBuf::from("/tmp/test-archive"))
    }

    // === Script removal tests ===

    #[test]
    fn test_process_strip_script() {
        let html = "<html><head></head><body><script></script></body></html>";
        let result = process(html, &test_settings(), None, 0).unwrap();
        assert_eq!(result, "<html><head></head><body></body></html>");
    }

    #[test]
    fn test_process_strip_multi_script() {
        let html = "<html><head></head><body><script>a</script><script>a</script></body></html>";
        let result = process(html, &test_settings(), None, 0).unwrap();
        assert_eq!(result, "<html><head></head><body></body></html>");
    }

    #[test]
    fn snapshot_strip_inline_and_src_scripts() {
        let html = r#"<html><body><script src="app.js"></script><script>inline()</script><p>Content</p></body></html>"#;
        let result = process(html, &test_settings(), None, 0).unwrap();
        assert_snapshot!(result);
    }

    // === Link rewriting tests ===

    fn test_base_url() -> Url {
        Url::parse("https://example.com/page/").unwrap()
    }

    #[test]
    fn snapshot_rewrite_absolute_links() {
        let html = r#"<html><body><a href="https://example.com/page">Link</a></body></html>"#;
        let result = process_with_base_url(html, &test_settings(), &test_base_url()).unwrap();
        assert_snapshot!(result);
    }

    #[test]
    fn snapshot_rewrite_relative_links() {
        let html = r#"<html><body><a href="/about">About</a><a href="./contact">Contact</a></body></html>"#;
        let result = process_with_base_url(html, &test_settings(), &test_base_url()).unwrap();
        assert_snapshot!(result);
    }

    #[test]
    fn snapshot_rewrite_links_with_special_chars() {
        let html = r#"<html><body><a href="https://example.com/search?q=foo&bar=baz">Search</a></body></html>"#;
        let result = process_with_base_url(html, &test_settings(), &test_base_url()).unwrap();
        assert_snapshot!(result);
    }

    #[test]
    fn snapshot_preserve_anchor_without_href() {
        let html = r#"<html><body><a name="section1">Anchor</a></body></html>"#;
        let result = process_with_base_url(html, &test_settings(), &test_base_url()).unwrap();
        assert_snapshot!(result);
    }

    #[test]
    fn test_hash_links_preserved() {
        let html = r##"<html><body><a href="#section">Jump</a></body></html>"##;
        let result = process_with_base_url(html, &test_settings(), &test_base_url()).unwrap();
        // Hash links should be preserved unchanged
        assert!(result.contains(r##"href="#section""##));
    }

    #[test]
    fn test_javascript_links_preserved() {
        let html = r#"<html><body><a href="javascript:void(0)">Click</a></body></html>"#;
        let result = process_with_base_url(html, &test_settings(), &test_base_url()).unwrap();
        // JavaScript links should be preserved unchanged
        assert!(result.contains(r#"href="javascript:void(0)""#));
    }

    #[test]
    fn test_mailto_links_preserved() {
        let html = r#"<html><body><a href="mailto:test@example.com">Email</a></body></html>"#;
        let result = process_with_base_url(html, &test_settings(), &test_base_url()).unwrap();
        // Mailto links should be preserved unchanged
        assert!(result.contains(r#"href="mailto:test@example.com""#));
    }

    // === Banner injection tests ===

    #[test]
    fn snapshot_banner_injection() {
        let html = r#"<html><head><title>Test</title></head><body><p>Content</p></body></html>"#;
        let metadata = NewArchive {
            title: "Test Page".to_string(),
            url: "https://example.com/test".to_string(),
            path: PathBuf::from("/archive/example.com/test.html"),
            tags: vec!["test".to_string()],
            timestamp: Utc.with_ymd_and_hms(2024, 1, 15, 10, 30, 0).unwrap(),
        };
        let result = process(html, &test_settings(), Some(&metadata), 0).unwrap();
        assert_snapshot!(result);
    }

    // === Edge cases ===

    #[test]
    fn snapshot_empty_body() {
        let html = r#"<html><head></head><body></body></html>"#;
        let result = process(html, &test_settings(), None, 0).unwrap();
        assert_snapshot!(result);
    }

    #[test]
    fn snapshot_minimal_html() {
        let html = "<p>Just a paragraph</p>";
        let result = process(html, &test_settings(), None, 0).unwrap();
        assert_snapshot!(result);
    }

    #[test]
    fn snapshot_complex_nested_structure() {
        let html = r#"<html>
        <head><title>Complex</title></head>
        <body>
            <nav><a href="/home">Home</a><a href="/about">About</a></nav>
            <main>
                <article>
                    <h1>Title</h1>
                    <p>Text with <a href="https://external.com">external link</a></p>
                    <script>tracking()</script>
                </article>
            </main>
            <footer><a href="/privacy">Privacy</a></footer>
        </body>
        </html>"#;
        let base_url = Url::parse("https://example.com/page/").unwrap();
        let result = process_with_base_url(html, &test_settings(), &base_url).unwrap();
        assert_snapshot!(result);
    }

    // === Title and favicon tests ===

    #[test]
    fn snapshot_title_prepended_with_archived() {
        let html = r#"<html><head><title>My Page</title></head><body><p>Content</p></body></html>"#;
        let metadata = NewArchive {
            title: "My Page".to_string(),
            url: "https://example.com/my-page".to_string(),
            path: PathBuf::from("/archive/example.com/my-page.html"),
            tags: vec![],
            timestamp: Utc.with_ymd_and_hms(2024, 1, 15, 10, 30, 0).unwrap(),
        };
        let result = process(html, &test_settings(), Some(&metadata), 0).unwrap();
        assert!(result.contains("<title>[Archived] My Page</title>"));
    }

    #[test]
    fn snapshot_no_title_inserts_archived_title() {
        let html = r#"<html><head></head><body><p>Content</p></body></html>"#;
        let metadata = NewArchive {
            title: "No Title".to_string(),
            url: "https://example.com/no-title".to_string(),
            path: PathBuf::from("/archive/example.com/no-title.html"),
            tags: vec![],
            timestamp: Utc.with_ymd_and_hms(2024, 1, 15, 10, 30, 0).unwrap(),
        };
        let result = process(html, &test_settings(), Some(&metadata), 0).unwrap();
        assert!(result.contains("<title>[Archived]</title>"));
    }

    #[test]
    fn snapshot_favicon_replaced() {
        let html =
            r#"<html><head><link rel="icon" href="/favicon.ico"></head><body></body></html>"#;
        let metadata = NewArchive {
            title: "Test".to_string(),
            url: "https://example.com/test".to_string(),
            path: PathBuf::from("/archive/example.com/test.html"),
            tags: vec![],
            timestamp: Utc.with_ymd_and_hms(2024, 1, 15, 10, 30, 0).unwrap(),
        };
        let result = process(html, &test_settings(), Some(&metadata), 0).unwrap();
        assert!(result.contains("data:image/svg+xml"));
        assert!(!result.contains("/favicon.ico"));
    }

    #[test]
    fn snapshot_no_favicon_adds_archive_favicon() {
        let html = r#"<html><head><title>No Favicon</title></head><body></body></html>"#;
        let metadata = NewArchive {
            title: "No Favicon".to_string(),
            url: "https://example.com/no-favicon".to_string(),
            path: PathBuf::from("/archive/example.com/no-favicon.html"),
            tags: vec![],
            timestamp: Utc.with_ymd_and_hms(2024, 1, 15, 10, 30, 0).unwrap(),
        };
        let result = process(html, &test_settings(), Some(&metadata), 0).unwrap();
        assert!(result.contains(r#"<link rel="icon" href="data:image/svg+xml"#));
    }

    // === Escaping tests ===

    #[test]
    fn test_script_tag_in_metadata_escaped() {
        // Ensure </script> in generated HTML doesn't break the outer script tag
        let html = r#"<html><head><title>Test</title></head><body><p>Content</p></body></html>"#;
        let metadata = NewArchive {
            title: "Test Page".to_string(),
            url: "https://example.com/test".to_string(),
            path: PathBuf::from("/archive/example.com/test.html"),
            tags: vec!["test".to_string()],
            timestamp: Utc.with_ymd_and_hms(2024, 1, 15, 10, 30, 0).unwrap(),
        };
        let result = process(html, &test_settings(), Some(&metadata), 0).unwrap();

        // The inner </script> should be escaped as <\/script>
        assert!(
            result.contains(r#"<\/script>"#),
            "Inner </script> should be escaped"
        );
        // The outer script should close properly at the end
        assert!(
            result.contains("</script><p>Content</p>"),
            "Outer script should close properly"
        );
        // Should contain the edit button (proves content wasn't truncated)
        assert!(
            result.contains("Edit</button>"),
            "Edit button should be present"
        );
    }

    #[test]
    fn test_double_quotes_in_title_escaped_for_json() {
        let html = r#"<html><head></head><body></body></html>"#;
        let metadata = NewArchive {
            title: r#"My "Great" Page"#.to_string(),
            url: "https://example.com/test".to_string(),
            path: PathBuf::from("/archive/example.com/test.html"),
            tags: vec![],
            timestamp: Utc.with_ymd_and_hms(2024, 1, 15, 10, 30, 0).unwrap(),
        };
        let result = process(html, &test_settings(), Some(&metadata), 0).unwrap();

        // Double quotes should be escaped in the JSON
        // Note: The backslash gets doubled because the HTML is then escaped for the JS template literal
        assert!(
            result.contains(r#""title":"My \\"Great\\" Page""#),
            "Double quotes in title should be escaped in JSON. Result contains:\n{}",
            result
                .lines()
                .find(|l| l.contains("__webarc_metadata"))
                .unwrap_or("NOT FOUND")
        );
    }

    #[test]
    fn test_backticks_in_title_escaped() {
        let html = r#"<html><head></head><body></body></html>"#;
        let metadata = NewArchive {
            title: "Test `backtick` title".to_string(),
            url: "https://example.com/test".to_string(),
            path: PathBuf::from("/archive/example.com/test.html"),
            tags: vec![],
            timestamp: Utc.with_ymd_and_hms(2024, 1, 15, 10, 30, 0).unwrap(),
        };
        let result = process(html, &test_settings(), Some(&metadata), 0).unwrap();

        // Backticks should be escaped for the template literal
        assert!(
            result.contains(r#"\`backtick\`"#),
            "Backticks should be escaped in template literal"
        );
    }
}
