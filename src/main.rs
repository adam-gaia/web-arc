use anyhow::{Result, bail};
use axum::extract::{Form, Path as AxumPath, Query};
use axum::{
    Json, Router,
    extract::State,
    http::{Method, StatusCode},
    response::{Html, IntoResponse, Redirect},
    routing::{get, post},
};
use chrono;
use clap::Parser;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use tokio::sync::mpsc;
use tower_http::cors::{Any, CorsLayer};
use tracing::{debug, error, info};
use tracing_subscriber::{EnvFilter, fmt, prelude::*};
use uuid::Uuid;
use web_arc_db::ArchiveUpdate;
use web_arc_model::{ArchiveJob, ArchiveRequest, WebArcSettings};

mod job;
use job::job_processor;

mod server;
use server::WebArcServer;

#[derive(Parser)]
#[command(name = "web-arc-server")]
#[command(about = "A local web page archival server")]
struct Cli {
    /// Host address to bind to
    #[arg(long, default_value = "0.0.0.0")]
    host: IpAddr,

    /// Port to listen on
    #[arg(short, long, default_value_t = 3000)]
    port: u16,
}

// TODO: browser extension should show error message if server doesn't return ok (server isnt running or has issue)

const THIS_CRATE_NAME: &str = "web-arc";

use server::IndexQuery;

/// Form data for creating a project
#[derive(Debug, Deserialize)]
struct CreateProjectForm {
    name: String,
    description: Option<String>,
}

async fn index(State(state): State<AppState>, Query(query): Query<IndexQuery>) -> Html<String> {
    state.server.index(query).await
}

async fn list_tags(State(state): State<AppState>) -> Json<Vec<String>> {
    state.server.list_tags().await
}

async fn list_projects(State(state): State<AppState>) -> impl IntoResponse {
    state.server.list_projects().await
}

async fn search(State(state): State<AppState>, Query(query): Query<IndexQuery>) -> Html<String> {
    state.server.search(query).await
}

async fn serve(
    State(state): State<AppState>,
    AxumPath(path): AxumPath<String>,
) -> impl IntoResponse {
    state.server.serve(Some(path)).await
}

async fn serve_root(State(state): State<AppState>) -> impl IntoResponse {
    state.server.serve(None).await
}

async fn serve_root_dir(State(state): State<AppState>) -> impl IntoResponse {
    state.server.serve(Some(String::from("/"))).await
}

async fn link_redirect(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    state.server.link_redirect(params).await
}

async fn random_redirect(State(state): State<AppState>) -> impl IntoResponse {
    state.server.random_redirect().await
}

async fn projects_manage(State(state): State<AppState>) -> Html<String> {
    state.server.projects_page(None, None).await
}

async fn create_project(
    State(state): State<AppState>,
    Form(form): Form<CreateProjectForm>,
) -> impl IntoResponse {
    let name = form.name.trim();
    if name.is_empty() {
        return state
            .server
            .projects_page(None, Some("Project name cannot be empty".to_string()))
            .await
            .into_response();
    }

    match state
        .server
        .create_project(
            name.to_string(),
            form.description.filter(|s| !s.trim().is_empty()),
        )
        .await
    {
        Ok(_) => Redirect::to("/projects/manage").into_response(),
        Err(e) => state
            .server
            .projects_page(None, Some(format!("Failed to create project: {}", e)))
            .await
            .into_response(),
    }
}

async fn delete_project(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> impl IntoResponse {
    match state.server.delete_project(id).await {
        Ok(_) => Redirect::to("/projects/manage").into_response(),
        Err(e) => state
            .server
            .projects_page(None, Some(format!("Failed to delete project: {}", e)))
            .await
            .into_response(),
    }
}

async fn delete_archive(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<Uuid>,
) -> impl IntoResponse {
    match state.server.delete_archive(id).await {
        Ok(_) => StatusCode::OK.into_response(),
        Err(e) => {
            error!("Failed to delete archive {}: {}", id, e);
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn reimport_archive(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<Uuid>,
) -> impl IntoResponse {
    // Get the existing archive to retrieve its URL
    let archive = match state.server.get_archive(id).await {
        Ok(Some(archive)) => archive,
        Ok(None) => {
            return (StatusCode::NOT_FOUND, "Archive not found").into_response();
        }
        Err(e) => {
            error!("Failed to get archive {}: {}", id, e);
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };

    // Create a new archive job with the original URL
    // Note: This requires fetching the page from the web, which we can't do here
    // Instead, we'll return a response with the URL for the extension to re-fetch
    Json(serde_json::json!({
        "status": "reimport_required",
        "url": archive.url,
        "message": "Please re-visit this URL in your browser and save it again using the extension"
    }))
    .into_response()
}

/// Response for archive metadata API
#[derive(Debug, Serialize)]
struct ArchiveMetadataResponse {
    id: String,
    title: String,
    url: String,
    notes: Option<String>,
    tags: Vec<String>,
    created_at: String,
    last_modified: String,
}

/// Response for check-url API
#[derive(Debug, Serialize)]
struct CheckUrlResponse {
    archived: bool,
    archive_id: Option<String>,
    title: Option<String>,
    tags: Option<Vec<String>>,
    notes: Option<String>,
    project_ids: Option<Vec<i64>>,
}

async fn check_url(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let Some(url) = params.get("url") else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": "Missing url parameter"})),
        )
            .into_response();
    };

    match state.server.webarc().db().get_by_url(url).await {
        Ok(Some(archive)) => {
            // Also get projects for this archive
            let projects = state
                .server
                .webarc()
                .db()
                .get_archive_projects(archive.id)
                .await
                .unwrap_or_default();

            Json(CheckUrlResponse {
                archived: true,
                archive_id: Some(archive.id.to_string()),
                title: Some(archive.title),
                tags: Some(archive.tags),
                notes: archive.notes,
                project_ids: Some(projects.iter().map(|p| p.id).collect()),
            })
            .into_response()
        }
        Ok(None) => Json(CheckUrlResponse {
            archived: false,
            archive_id: None,
            title: None,
            tags: None,
            notes: None,
            project_ids: None,
        })
        .into_response(),
        Err(e) => {
            error!("Error checking URL: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn get_archive_metadata(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<Uuid>,
) -> impl IntoResponse {
    match state.server.get_archive(id).await {
        Ok(Some(archive)) => Json(ArchiveMetadataResponse {
            id: archive.id.to_string(),
            title: archive.title,
            url: archive.url,
            notes: archive.notes,
            tags: archive.tags,
            created_at: archive.created_at.to_rfc3339(),
            last_modified: archive.last_modified.to_rfc3339(),
        })
        .into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, "Archive not found").into_response(),
        Err(e) => {
            error!("Failed to get archive {}: {}", id, e);
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Request body for updating archive metadata
#[derive(Debug, Deserialize)]
struct ArchiveUpdateRequest {
    title: Option<String>,
    notes: Option<String>,
    tags: Option<Vec<String>>,
}

/// Form data for assigning archive to project
#[derive(Debug, Deserialize)]
struct AssignProjectForm {
    project_id: Option<i64>,
}

async fn update_archive_metadata(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<Uuid>,
    Json(req): Json<ArchiveUpdateRequest>,
) -> impl IntoResponse {
    let update = ArchiveUpdate {
        title: req.title,
        notes: req.notes.map(|n| if n.is_empty() { None } else { Some(n) }),
        tags: req.tags,
        last_modified: Some(chrono::Utc::now()),
        ..Default::default()
    };

    match state.server.update_archive(id, update).await {
        Ok(()) => StatusCode::OK.into_response(),
        Err(e) => {
            error!("Failed to update archive {}: {}", id, e);
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn assign_archive_project(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<Uuid>,
    Form(form): Form<AssignProjectForm>,
) -> impl IntoResponse {
    let db = state.server.webarc().db();

    // First, remove from all existing projects
    if let Ok(existing_projects) = db.get_archive_projects(id).await {
        for project in existing_projects {
            let _ = db.remove_archive_from_project(id, project.id).await;
        }
    }

    // Add to new project if specified
    if let Some(project_id) = form.project_id {
        if project_id > 0 {
            if let Err(e) = db.add_archive_to_project(id, project_id).await {
                error!(
                    "Failed to assign archive {} to project {}: {}",
                    id, project_id, e
                );
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        }
    }

    Redirect::to("/").into_response()
}

async fn save_page(
    State(state): State<AppState>,
    Json(req): Json<ArchiveRequest>,
) -> impl IntoResponse {
    let url = req.metadata.url.clone();
    let is_reimport = req.metadata.reimport;

    // Prevent archiving already-archived pages
    // Check for localhost:3000, 127.0.0.1:3000, or /archive paths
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

    // Check for existing URL
    match state.server.webarc().db().get_by_url(&url).await {
        Ok(Some(existing)) => {
            if is_reimport {
                // Re-import: update existing archive content
                match state.server.webarc().reimport(existing.id, &req.html).await {
                    Ok(()) => {
                        info!("Re-imported archive for {url}");
                        StatusCode::OK.into_response()
                    }
                    Err(e) => {
                        error!("Re-import failed for {url}: {e}");
                        (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            format!("Re-import failed: {e}"),
                        )
                            .into_response()
                    }
                }
            } else {
                // Not a reimport - reject duplicate
                (
                    StatusCode::CONFLICT,
                    format!("URL already archived: \"{}\"", existing.title),
                )
                    .into_response()
            }
        }
        Ok(None) => {
            // URL not found - normal save
            let job = ArchiveJob::new(req);
            match state.job_tx.send(job).await {
                Ok(()) => {
                    info!("Queued job for {url}");
                    StatusCode::ACCEPTED.into_response()
                }
                Err(e) => {
                    error!("Error for job {url}: {e}");
                    StatusCode::INTERNAL_SERVER_ERROR.into_response()
                }
            }
        }
        Err(e) => {
            error!("Error checking URL: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[derive(Clone)]
struct AppState {
    server: WebArcServer,
    job_tx: mpsc::Sender<ArchiveJob>,
}

impl AppState {
    pub fn new(server: WebArcServer, job_tx: mpsc::Sender<ArchiveJob>) -> Self {
        Self { server, job_tx }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    tracing_subscriber::registry()
        .with(fmt::layer())
        .with(EnvFilter::from_default_env())
        .init();

    let Some(proj_dirs) = ProjectDirs::from("", "", THIS_CRATE_NAME) else {
        bail!("Unable to get XDG project dir");
    };
    let data_dir = proj_dirs.data_dir();
    if !data_dir.is_dir() {
        fs::create_dir_all(&data_dir)?;
    }

    let settings = WebArcSettings::new(data_dir.to_path_buf());
    let server = WebArcServer::new(settings).await?;

    // Run database migrations
    info!("Running database migrations...");
    server.migrate().await?;

    // Check if content index needs backfilling
    if server.webarc().needs_content_index_backfill()? {
        info!("Backfilling content index for full-text search...");
        let count = server.webarc().backfill_content_index().await?;
        info!(
            "Content index backfill complete: {} archives indexed",
            count
        );
    }

    let (job_tx, job_rx) = mpsc::channel::<ArchiveJob>(100);
    tokio::spawn(job_processor(job_rx, server.webarc().clone()));

    let state = AppState::new(server, job_tx);

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::POST])
        .allow_headers(Any);

    let app = Router::new()
        .route("/", get(index))
        .route("/tags", get(list_tags))
        .route("/projects", get(list_projects))
        .route("/projects/manage", get(projects_manage))
        .route("/projects/create", post(create_project))
        .route("/projects/{id}/delete", post(delete_project))
        .route("/search", get(search))
        .route("/random", get(random_redirect))
        .route("/archive", get(serve_root))
        .route("/archive/", get(serve_root_dir)) // Need this because neither '/archive' or '/archive/{*path}' capture it
        .route("/archive/{*path}", get(serve))
        .route(
            "/api/archive/{id}",
            get(get_archive_metadata).patch(update_archive_metadata),
        )
        .route("/api/archive/{id}/delete", post(delete_archive))
        .route("/api/archive/{id}/reimport", post(reimport_archive))
        .route("/api/archive/{id}/project", post(assign_archive_project))
        .route("/api/check-url", get(check_url))
        .route("/save", post(save_page))
        .route("/link-redirect", get(link_redirect))
        .with_state(state)
        .layer(cors);

    let addr = SocketAddr::new(cli.host, cli.port);
    info!("Listening on http://{}", addr);

    axum::serve(tokio::net::TcpListener::bind(addr).await?, app).await?;

    Ok(())
}
