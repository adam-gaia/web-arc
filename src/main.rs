use anyhow::{Result, bail};
use axum::extract::{Path as AxumPath, Query};
use axum::{
    Json, Router, ServiceExt,
    extract::State,
    http::{Method, Response, StatusCode},
    response::{Html, IntoResponse},
    routing::{get, post},
};
use directories::ProjectDirs;
use std::collections::HashMap;
use std::path::PathBuf;
use std::{fs, net::SocketAddr};
use tokio::sync::mpsc;
use tower_http::cors::{Any, CorsLayer};
use tracing::{debug, error, info};
use tracing_subscriber::{EnvFilter, fmt, prelude::*};
use web_archive_model::{ArchiveJob, ArchiveRequest, WebArchiveSettings};

mod job;
use job::job_processor;

mod server;
use server::WebArchiveServer;

// TODO: browser extension should show error message if server doesn't return ok (server isnt running or has issue)

const THIS_CRATE_NAME: &str = "web-archive";

async fn index(State(state): State<AppState>) -> Html<String> {
    state.server.index().await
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

async fn save_page(
    State(state): State<AppState>,
    Json(req): Json<ArchiveRequest>,
) -> impl IntoResponse {
    let url = req.metadata.url.clone();
    let job = ArchiveJob::new(req);

    // Enqueue the job
    match state.job_tx.send(job).await {
        Ok(()) => {
            info!("Queued job for {url}");
            StatusCode::ACCEPTED
        }
        Err(e) => {
            error!("Error for job {url}: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

#[derive(Clone)]
struct AppState {
    server: WebArchiveServer,
    job_tx: mpsc::Sender<ArchiveJob>,
}

impl AppState {
    pub fn new(server: WebArchiveServer, job_tx: mpsc::Sender<ArchiveJob>) -> Self {
        Self { server, job_tx }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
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

    let settings = WebArchiveSettings::new(data_dir.to_path_buf());
    let server = WebArchiveServer::new(settings).await?;

    let (job_tx, job_rx) = mpsc::channel::<ArchiveJob>(100);
    tokio::spawn(job_processor(job_rx, server.web_archive().clone()));

    let state = AppState::new(server, job_tx);

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::POST])
        .allow_headers(Any);

    let app = Router::new()
        .route("/", get(index))
        .route("/archive", get(serve_root))
        .route("/archive/", get(serve_root_dir)) // Need this because neither '/archive' or '/archive/{*path}' capture it
        .route("/archive/{*path}", get(serve))
        .route("/save", post(save_page))
        .route("/link-redirect", get(link_redirect))
        .with_state(state)
        .layer(cors);

    let addr = SocketAddr::from(([127, 0, 0, 1], 3000));
    info!("Listening on http://{}", addr);

    axum::serve(tokio::net::TcpListener::bind(addr).await.unwrap(), app).await?;

    Ok(())
}
