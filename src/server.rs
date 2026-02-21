use anyhow::Result;
use axum::response::{IntoResponse, Redirect};

use axum::body::Body;
use axum::extract::Path as AxumPath;
use axum::http::{HeaderValue, header};
use axum::{
    Json, Router, ServiceExt,
    extract::State,
    http::{Method, Response, StatusCode},
    response::Html,
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use directories::ProjectDirs;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Component;
use std::{
    fs,
    io::Write,
    net::SocketAddr,
    path::{Path, PathBuf},
};
use tokio::fs::File;
use tokio::sync::mpsc;
use tokio_util::io::ReaderStream;
use tower_http::cors::{Any, CorsLayer};
use tracing::{debug, error, info};
use tracing_subscriber::{EnvFilter, fmt, prelude::*};
use web_arc_model::{ArchiveJob, ArchiveRequest, PageInfo, WebArcSettings};
use webarc::{DirEntry, Entry, WebArc};

use askama::Template;

// TODO: unify styles

#[derive(Debug, Clone)]
pub struct ServeDir {
    root_dir: PathBuf,
}

/// Archive entry for display in templates
#[derive(Debug, Clone)]
pub struct ArchiveEntry {
    pub id: String,
    pub title: String,
    pub url: String,
    pub path: String,
    pub saved_at: String,
    pub tags: Vec<String>,
    pub notes: Option<String>,
    pub projects: Vec<ProjectEntry>,
    /// Matching snippet from content search (if applicable)
    pub snippet: Option<String>,
}

/// Query parameters for the index page
#[derive(Debug, Clone, Default, Deserialize)]
pub struct IndexQuery {
    /// Comma-separated list of tags to filter by
    pub tags: Option<String>,
    /// Project ID to filter by
    pub project: Option<i64>,
    /// Search query
    pub q: Option<String>,
    /// Sort field
    pub sort: Option<String>,
    /// Sort order (asc/desc)
    pub order: Option<String>,
    /// Page number for latest archives section (1-indexed)
    pub page_latest: Option<u32>,
    /// Page number for most viewed section (1-indexed)
    pub page_viewed: Option<u32>,
    /// Page number for forgotten section (1-indexed)
    pub page_forgotten: Option<u32>,
    /// Page number for all archives section (1-indexed)
    pub page_all: Option<u32>,
}

/// Project for display in templates
#[derive(Debug, Clone)]
pub struct ProjectEntry {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Template)]
#[template(path = "index.html")]
struct IndexTemplate {
    recent_archives: Vec<ArchiveEntry>,
    most_viewed_archives: Vec<ArchiveEntry>,
    forgotten_archives: Vec<ArchiveEntry>,
    all_archives: Vec<ArchiveEntry>,
    all_tags: Vec<String>,
    active_tags: Vec<String>,
    all_projects: Vec<ProjectEntry>,
    active_project: Option<ProjectEntry>,
    search_query: String,
    sort_by: String,
    sort_order: String,
    // Pagination info
    page_latest: u32,
    page_viewed: u32,
    page_forgotten: u32,
    page_all: u32,
    total_archives: u32,
    total_most_viewed: u32,
    total_pages_all: u32,
}

/// Partial template for HTMX responses (archive list only)
#[derive(Debug, Template)]
#[template(path = "partials/archive_list.html")]
struct ArchiveListPartial {
    archives: Vec<ArchiveEntry>,
}

#[derive(Debug, Template)]
#[template(path = "unlinked.html")]
struct UnlinkedTemplate<'a> {
    link: &'a str,
}

#[derive(Debug, Template)]
#[template(path = "projects.html")]
struct ProjectsTemplate {
    projects: Vec<ProjectEntry>,
    message: Option<String>,
    error: Option<String>,
}

fn unlinked_page(link: &str) -> Html<String> {
    let unlinked = UnlinkedTemplate { link }.render().unwrap();
    Html(unlinked)
}

#[derive(Debug, Template)]
#[template(path = "dir_list.html")]
struct DirListingTemplate {
    title: String,
    show_parent: bool,
    entries: Vec<DirEntry>,
}

#[derive(Debug, Clone)]
pub struct WebArcServer {
    archive: WebArc,
}

impl WebArcServer {
    pub async fn new(settings: WebArcSettings) -> Result<Self> {
        let archive = WebArc::new(settings.clone()).await?;
        Ok(Self { archive })
    }

    pub fn webarc(&self) -> &WebArc {
        &self.archive
    }

    pub async fn index(&self, query: IndexQuery) -> Html<String> {
        // Get all available tags
        let all_tags = self.archive.db().list_all_tags().await.unwrap_or_default();

        // Get all projects
        let projects = self.archive.db().list_projects().await.unwrap_or_default();

        let all_projects: Vec<ProjectEntry> = projects
            .iter()
            .map(|p| ProjectEntry {
                id: p.id,
                name: p.name.clone(),
                description: p.description.clone(),
            })
            .collect();

        // Find active project
        let active_project: Option<ProjectEntry> = query.project.and_then(|pid| {
            projects.iter().find(|p| p.id == pid).map(|p| ProjectEntry {
                id: p.id,
                name: p.name.clone(),
                description: p.description.clone(),
            })
        });

        // Parse active tags from query
        let active_tags: Vec<String> = query
            .tags
            .as_ref()
            .map(|t| {
                t.split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        // Get search query
        let search_query = query.q.clone().unwrap_or_default();
        let sort_by = query
            .sort
            .clone()
            .unwrap_or_else(|| "created_at".to_string());
        let sort_order = query.order.clone().unwrap_or_else(|| "desc".to_string());
        let ascending = sort_order == "asc";

        // Parse pagination params (1-indexed, default to 1)
        let page_latest = query.page_latest.unwrap_or(1).max(1);
        let page_viewed = query.page_viewed.unwrap_or(1).max(1);
        let page_forgotten = query.page_forgotten.unwrap_or(1).max(1);
        let page_all = query.page_all.unwrap_or(1).max(1);

        const SECTION_PAGE_SIZE: u32 = 3;
        const ALL_PAGE_SIZE: u32 = 30;

        // Get counts for pagination
        let total_archives = self.archive.db().count_all_archives().await.unwrap_or(0) as u32;
        let total_most_viewed = self.archive.db().count_most_viewed().await.unwrap_or(0) as u32;

        // Snippets from content search (keyed by archive ID)
        let mut snippets: HashMap<String, String> = HashMap::new();

        // Fetch archives based on filters
        let (recent, forgotten) = if !search_query.is_empty() {
            // Advanced search with modifier support
            let parsed = web_arc_db::SearchQuery::parse(&search_query);

            // Check if content search is requested
            let recent = if parsed.has_content_search() {
                // Use ripgrep content search
                let content_query = parsed.content.as_deref().unwrap_or("");
                let results = self
                    .archive
                    .search_content(content_query, 50)
                    .await
                    .unwrap_or_default();

                // Extract archives and store snippets
                let mut archives = Vec::new();
                for (archive, snippet) in results {
                    snippets.insert(archive.id.to_string(), snippet);
                    archives.push(archive);
                }
                archives
            } else {
                self.archive
                    .db()
                    .advanced_search(&parsed, 50)
                    .await
                    .unwrap_or_default()
            };
            (recent, vec![])
        } else if let Some(ref project) = active_project {
            // Filter by project
            let recent = self
                .archive
                .db()
                .search_by_project(project.id, 50)
                .await
                .unwrap_or_default();
            (recent, vec![])
        } else if !active_tags.is_empty() {
            // Filter by tags
            let recent = self
                .archive
                .db()
                .search_by_tags(&active_tags, 50)
                .await
                .unwrap_or_default();
            (recent, vec![])
        } else if sort_by != "created_at" || ascending {
            // Custom sorting
            let recent = self
                .archive
                .db()
                .get_archives_sorted(&sort_by, ascending, 50)
                .await
                .unwrap_or_default();
            (recent, vec![])
        } else {
            // Default view with pagination
            let latest_offset = (page_latest - 1) * SECTION_PAGE_SIZE;
            let forgotten_offset = (page_forgotten - 1) * SECTION_PAGE_SIZE;

            let recent = self
                .archive
                .db()
                .get_recent_archives_paged(SECTION_PAGE_SIZE, latest_offset)
                .await
                .unwrap_or_default();
            let forgotten = self
                .archive
                .db()
                .get_forgotten_archives_paged(SECTION_PAGE_SIZE, forgotten_offset)
                .await
                .unwrap_or_default();
            (recent, forgotten)
        };

        // Get most viewed archives (always shown in default view)
        let most_viewed = if active_tags.is_empty()
            && active_project.is_none()
            && search_query.is_empty()
            && sort_by == "created_at"
            && !ascending
        {
            let viewed_offset = (page_viewed - 1) * SECTION_PAGE_SIZE;
            self.archive
                .db()
                .get_most_viewed_paged(SECTION_PAGE_SIZE, viewed_offset)
                .await
                .unwrap_or_default()
        } else {
            vec![]
        };

        // Get all archives for the "All Archives" section
        let all_offset = (page_all - 1) * ALL_PAGE_SIZE;
        let all_archives_raw = self
            .archive
            .db()
            .get_all_archives_paged(ALL_PAGE_SIZE, all_offset)
            .await
            .unwrap_or_default();

        // Build archive entries with projects
        let mut recent_archives = Vec::new();
        for a in recent {
            let archive_id = a.id.to_string();
            let archive_projects = self
                .archive
                .db()
                .get_archive_projects(a.id)
                .await
                .unwrap_or_default();
            recent_archives.push(ArchiveEntry {
                snippet: snippets.get(&archive_id).cloned(),
                id: archive_id,
                title: a.title,
                url: a.url,
                path: a.path.to_string_lossy().to_string(),
                saved_at: a.created_at.format("%Y-%m-%d %H:%M").to_string(),
                tags: a.tags,
                notes: a.notes,
                projects: archive_projects
                    .into_iter()
                    .map(|p| ProjectEntry {
                        id: p.id,
                        name: p.name,
                        description: p.description,
                    })
                    .collect(),
            });
        }

        let mut most_viewed_archives = Vec::new();
        for a in most_viewed {
            let archive_projects = self
                .archive
                .db()
                .get_archive_projects(a.id)
                .await
                .unwrap_or_default();
            most_viewed_archives.push(ArchiveEntry {
                id: a.id.to_string(),
                title: a.title,
                url: a.url,
                path: a.path.to_string_lossy().to_string(),
                saved_at: format!("{} views", a.view_count),
                tags: a.tags,
                notes: a.notes,
                projects: archive_projects
                    .into_iter()
                    .map(|p| ProjectEntry {
                        id: p.id,
                        name: p.name,
                        description: p.description,
                    })
                    .collect(),
                snippet: None,
            });
        }

        let mut forgotten_archives = Vec::new();
        for a in forgotten {
            let archive_projects = self
                .archive
                .db()
                .get_archive_projects(a.id)
                .await
                .unwrap_or_default();
            forgotten_archives.push(ArchiveEntry {
                id: a.id.to_string(),
                title: a.title,
                url: a.url,
                path: a.path.to_string_lossy().to_string(),
                saved_at: a.created_at.format("%Y-%m-%d %H:%M").to_string(),
                tags: a.tags,
                notes: a.notes,
                projects: archive_projects
                    .into_iter()
                    .map(|p| ProjectEntry {
                        id: p.id,
                        name: p.name,
                        description: p.description,
                    })
                    .collect(),
                snippet: None,
            });
        }

        let mut all_archives = Vec::new();
        for a in all_archives_raw {
            let archive_projects = self
                .archive
                .db()
                .get_archive_projects(a.id)
                .await
                .unwrap_or_default();
            all_archives.push(ArchiveEntry {
                id: a.id.to_string(),
                title: a.title,
                url: a.url,
                path: a.path.to_string_lossy().to_string(),
                saved_at: a.created_at.format("%Y-%m-%d %H:%M").to_string(),
                tags: a.tags,
                notes: a.notes,
                projects: archive_projects
                    .into_iter()
                    .map(|p| ProjectEntry {
                        id: p.id,
                        name: p.name,
                        description: p.description,
                    })
                    .collect(),
                snippet: None,
            });
        }

        let index = IndexTemplate {
            recent_archives,
            most_viewed_archives,
            forgotten_archives,
            all_archives,
            all_tags,
            active_tags,
            all_projects,
            active_project,
            search_query,
            sort_by,
            sort_order,
            page_latest,
            page_viewed,
            page_forgotten,
            page_all,
            total_archives,
            total_most_viewed,
            total_pages_all: (total_archives + 29) / 30, // ceiling division
        }
        .render()
        .unwrap();
        Html(index)
    }

    /// Search endpoint for HTMX - returns partial HTML
    pub async fn search(&self, query: IndexQuery) -> Html<String> {
        let search_query = query.q.clone().unwrap_or_default();

        // Snippets from content search (keyed by archive ID)
        let mut snippets: HashMap<String, String> = HashMap::new();

        let archives = if search_query.is_empty() {
            self.archive
                .db()
                .get_recent_archives(50)
                .await
                .unwrap_or_default()
        } else {
            // Advanced search with modifier support
            let parsed = web_arc_db::SearchQuery::parse(&search_query);

            // Check if content search is requested
            if parsed.has_content_search() {
                // Use ripgrep content search
                let content_query = parsed.content.as_deref().unwrap_or("");
                let results = self
                    .archive
                    .search_content(content_query, 50)
                    .await
                    .unwrap_or_default();

                // Extract archives and store snippets
                let mut archives = Vec::new();
                for (archive, snippet) in results {
                    snippets.insert(archive.id.to_string(), snippet);
                    archives.push(archive);
                }
                archives
            } else {
                self.archive
                    .db()
                    .advanced_search(&parsed, 50)
                    .await
                    .unwrap_or_default()
            }
        };

        let mut archive_entries = Vec::new();
        for a in archives {
            let archive_id = a.id.to_string();
            let archive_projects = self
                .archive
                .db()
                .get_archive_projects(a.id)
                .await
                .unwrap_or_default();
            archive_entries.push(ArchiveEntry {
                snippet: snippets.get(&archive_id).cloned(),
                id: archive_id,
                title: a.title,
                url: a.url,
                path: a.path.to_string_lossy().to_string(),
                saved_at: a.created_at.format("%Y-%m-%d %H:%M").to_string(),
                tags: a.tags,
                notes: a.notes,
                projects: archive_projects
                    .into_iter()
                    .map(|p| ProjectEntry {
                        id: p.id,
                        name: p.name,
                        description: p.description,
                    })
                    .collect(),
            });
        }

        let partial = ArchiveListPartial {
            archives: archive_entries,
        }
        .render()
        .unwrap();
        Html(partial)
    }

    pub async fn list_tags(&self) -> Json<Vec<String>> {
        let tags = self.archive.db().list_all_tags().await.unwrap_or_default();
        Json(tags)
    }

    pub async fn list_projects(&self) -> impl IntoResponse + use<> {
        match self.archive.db().list_projects().await {
            Ok(projects) => Json(projects).into_response(),
            Err(e) => {
                error!("Error listing projects: {e}");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }
    }

    pub async fn random_redirect(&self) -> impl IntoResponse + use<> {
        match self.archive.db().get_random_archive().await {
            Ok(Some(archive)) => {
                let path = format!("/archive/{}", archive.path.to_string_lossy());
                Redirect::to(&path).into_response()
            }
            Ok(None) => {
                // No archives exist, redirect to index
                Redirect::to("/").into_response()
            }
            Err(e) => {
                error!("Error getting random archive: {e}");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }
    }

    pub async fn link_redirect(
        &self,
        params: HashMap<String, String>,
    ) -> impl IntoResponse + use<> {
        let Some(link) = params.get("link") else {
            // TODO: error message?
            return StatusCode::BAD_REQUEST.into_response();
        };

        match self.archive.link_redirect(link).await {
            Ok(redirect) => match redirect {
                Some(html) => (StatusCode::OK, Html(html)).into_response(),
                None => (StatusCode::SEE_OTHER, unlinked_page(link)).into_response(),
            },
            Err(e) => {
                error!("Error getting link '{link}': {e}");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }

        // TODO

        // Check if page is saved
        //   do: redirect to page
        //   else: display meta page
    }

    pub async fn serve(&self, raw_path: Option<String>) -> impl IntoResponse + use<> {
        debug!("raw url path: {raw_path:?}");

        let (path, trailing_slash) = match raw_path {
            Some(path) => {
                let trailing_slash = path.ends_with("/");

                let path = self.archive.static_dir().join(path);
                let path = if path == PathBuf::from("/") {
                    self.archive.static_dir()
                } else {
                    path
                };

                (path, trailing_slash)
            }
            None => (self.archive.static_dir(), false),
        };
        debug!("file path: {}", path.display());

        if path.is_dir() && !trailing_slash {
            let fixed = if path == self.archive.static_dir() {
                String::from("/archive/")
            } else {
                let rel = path.strip_prefix(&self.archive.static_dir()).unwrap();
                format!("/archive/{}/", rel.display())
            };

            debug!("Redirecting to {fixed}");
            return Redirect::to(&fixed).into_response();
        }

        match self.archive.get_content_from_path(&path).await {
            Ok(entry) => match entry {
                Some(entry) => match entry {
                    Entry::HtmlFile(html) => (StatusCode::OK, Html(html)).into_response(),
                    Entry::BinaryFile { content, mime_type } => Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, mime_type)
                        .body(Body::from(content))
                        .unwrap()
                        .into_response(),
                    Entry::Dir {
                        path,
                        children,
                        show_parent,
                    } => {
                        let name = path.file_name().unwrap().to_str().unwrap().to_string();

                        let html = DirListingTemplate {
                            entries: children,
                            title: name,
                            show_parent,
                        }
                        .render()
                        .unwrap();
                        (StatusCode::OK, Html(html)).into_response()
                    }
                },

                None => StatusCode::NOT_FOUND.into_response(),
            },
            Err(e) => {
                error!("Error getting path '{path:?}': {e}");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }
    }

    /// Run database migrations (for testing)
    pub async fn migrate(&self) -> Result<()> {
        self.archive.migrate().await
    }

    /// Render the projects management page
    pub async fn projects_page(
        &self,
        message: Option<String>,
        error: Option<String>,
    ) -> Html<String> {
        let projects = self.archive.db().list_projects().await.unwrap_or_default();

        let projects: Vec<ProjectEntry> = projects
            .into_iter()
            .map(|p| ProjectEntry {
                id: p.id,
                name: p.name,
                description: p.description,
            })
            .collect();

        let html = ProjectsTemplate {
            projects,
            message,
            error,
        }
        .render()
        .unwrap();

        Html(html)
    }

    /// Create a new project
    pub async fn create_project(&self, name: String, description: Option<String>) -> Result<i64> {
        let project = self
            .archive
            .db()
            .create_project(&name, description.as_deref())
            .await?;
        Ok(project.id)
    }

    /// Delete a project
    pub async fn delete_project(&self, id: i64) -> Result<()> {
        self.archive.db().delete_project(id).await?;
        Ok(())
    }

    /// Delete an archive by ID
    pub async fn delete_archive(&self, id: uuid::Uuid) -> Result<()> {
        self.archive.delete(id).await
    }

    /// Get an archive by ID
    pub async fn get_archive(&self, id: uuid::Uuid) -> Result<Option<web_arc_db::Archive>> {
        self.archive.get_by_id(id).await
    }

    /// Update an archive's metadata
    pub async fn update_archive(
        &self,
        id: uuid::Uuid,
        update: web_arc_db::ArchiveUpdate,
    ) -> Result<()> {
        self.archive.db().update_archive(id, update).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Path as AxumPath, Query};
    use axum::routing::{get, post};
    use axum_test::TestServer;
    use tempfile::TempDir;
    use tokio::sync::mpsc;

    #[derive(Clone)]
    struct TestAppState {
        server: WebArcServer,
        job_tx: mpsc::Sender<ArchiveJob>,
    }

    async fn test_index(
        State(state): State<TestAppState>,
        Query(query): Query<IndexQuery>,
    ) -> Html<String> {
        state.server.index(query).await
    }

    async fn test_serve(
        State(state): State<TestAppState>,
        AxumPath(path): AxumPath<String>,
    ) -> impl IntoResponse {
        state.server.serve(Some(path)).await
    }

    async fn test_serve_root(State(state): State<TestAppState>) -> impl IntoResponse {
        state.server.serve(None).await
    }

    async fn test_link_redirect(
        State(state): State<TestAppState>,
        Query(params): Query<HashMap<String, String>>,
    ) -> impl IntoResponse {
        state.server.link_redirect(params).await
    }

    async fn test_save_page(
        State(state): State<TestAppState>,
        Json(req): Json<ArchiveRequest>,
    ) -> impl IntoResponse {
        let url = req.metadata.url.clone();

        // Prevent archiving already-archived pages
        let is_archive_url = url.contains("localhost:3000")
            || url.contains("127.0.0.1:3000")
            || url.contains("/archive/")
            || url.starts_with("/archive");

        if is_archive_url {
            return (
                StatusCode::BAD_REQUEST,
                "Cannot archive already-archived pages",
            )
                .into_response();
        }

        let job = ArchiveJob::new(req);
        match state.job_tx.send(job).await {
            Ok(()) => StatusCode::ACCEPTED.into_response(),
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }

    async fn setup() -> (TempDir, TestServer) {
        let temp_dir = TempDir::new().unwrap();
        let settings = WebArcSettings {
            archive_dir: temp_dir.path().join("archive"),
            css_file: temp_dir.path().join("style.css"),
            db_url: format!("sqlite:{}/test.db", temp_dir.path().display()),
            link_redirect_base: "http://localhost:3000/link-redirect?link=".to_string(),
            content_index_dir: temp_dir.path().join("content-index"),
        };

        let server = WebArcServer::new(settings).await.unwrap();
        server.migrate().await.unwrap();

        let (job_tx, mut job_rx) = mpsc::channel::<ArchiveJob>(100);

        // Spawn a job processor for tests
        let archive = server.archive.clone();
        tokio::spawn(async move {
            while let Some(job) = job_rx.recv().await {
                if let Err(e) = archive.save(job).await {
                    panic!("Job failed: {e:?}");
                }
            }
        });

        let state = TestAppState { server, job_tx };

        let app = Router::new()
            .route("/", get(test_index))
            .route("/archive", get(test_serve_root))
            .route("/archive/{*path}", get(test_serve))
            .route("/save", post(test_save_page))
            .route("/link-redirect", get(test_link_redirect))
            .with_state(state);

        let test_server = TestServer::new(app).unwrap();
        (temp_dir, test_server)
    }

    #[tokio::test]
    async fn test_index_returns_html() {
        let (_temp, server) = setup().await;
        let response = server.get("/").await;
        response.assert_status_ok();
        response.assert_header("content-type", "text/html; charset=utf-8");
    }

    #[tokio::test]
    async fn test_archive_root_returns_directory_listing() {
        let (_temp, server) = setup().await;
        let response = server.get("/archive").await;
        // Should redirect to /archive/ with trailing slash
        response.assert_status(StatusCode::SEE_OTHER);
    }

    #[tokio::test]
    async fn test_save_accepts_post() {
        let (_temp, server) = setup().await;
        let response = server
            .post("/save")
            .json(&ArchiveRequest {
                html: "<html><body>Test</body></html>".to_string(),
                metadata: PageInfo {
                    title: "Test".to_string(),
                    url: "https://example.com".to_string(),
                    tags: vec![],
                    notes: None,
                    project_id: None,
                    reimport: false,
                },
            })
            .await;
        response.assert_status(StatusCode::ACCEPTED);
    }

    #[tokio::test]
    async fn test_archive_not_found() {
        let (_temp, server) = setup().await;
        let response = server.get("/archive/nonexistent.com/page").await;
        response.assert_status_not_found();
    }

    #[tokio::test]
    async fn test_link_redirect_missing_param() {
        let (_temp, server) = setup().await;
        let response = server.get("/link-redirect").await;
        response.assert_status(StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_link_redirect_not_found() {
        let (_temp, server) = setup().await;
        let response = server
            .get("/link-redirect")
            .add_query_param("link", "https%3A%2F%2Fnonexistent.com")
            .await;
        // Should return SEE_OTHER with unlinked page
        response.assert_status(StatusCode::SEE_OTHER);
    }

    #[tokio::test]
    async fn test_save_rejects_archive_urls() {
        let (_temp, server) = setup().await;

        // Test localhost:3000
        let response = server
            .post("/save")
            .json(&ArchiveRequest {
                html: "<html><body>Test</body></html>".to_string(),
                metadata: PageInfo {
                    title: "Test".to_string(),
                    url: "http://localhost:3000/archive/example.com/page".to_string(),
                    tags: vec![],
                    notes: None,
                    project_id: None,
                    reimport: false,
                },
            })
            .await;
        response.assert_status(StatusCode::BAD_REQUEST);
        assert!(
            response
                .text()
                .contains("Cannot archive already-archived pages")
        );

        // Test 127.0.0.1:3000
        let response = server
            .post("/save")
            .json(&ArchiveRequest {
                html: "<html><body>Test</body></html>".to_string(),
                metadata: PageInfo {
                    title: "Test".to_string(),
                    url: "http://127.0.0.1:3000/archive/test".to_string(),
                    tags: vec![],
                    notes: None,
                    project_id: None,
                    reimport: false,
                },
            })
            .await;
        response.assert_status(StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_save_and_retrieve() {
        let (_temp, server) = setup().await;

        // Save a page
        let save_response = server
            .post("/save")
            .json(&ArchiveRequest {
                html: "<html><body><p>Saved content</p></body></html>".to_string(),
                metadata: PageInfo {
                    title: "Saved Page".to_string(),
                    url: "https://test.com/page".to_string(),
                    tags: vec!["test".to_string()],
                    notes: None,
                    project_id: None,
                    reimport: false,
                },
            })
            .await;
        save_response.assert_status(StatusCode::ACCEPTED);

        // Wait a bit for the job to be processed
        tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;

        // Try to retrieve via link-redirect
        let encoded_url = urlencoding::encode("https://test.com/page");
        let redirect_response = server
            .get("/link-redirect")
            .add_query_param("link", &encoded_url)
            .await;
        redirect_response.assert_status_ok();

        let body = redirect_response.text();
        assert!(
            body.contains("Saved content"),
            "Should contain saved content"
        );
    }
}
