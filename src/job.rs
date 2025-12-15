use anyhow::{Result, bail};
use axum::body::Body;
use axum::extract::Path as AxumPath;
use axum::http::header;
use axum::{
    Json, Router, ServiceExt,
    extract::State,
    http::{Method, Response, StatusCode},
    response::{Html, IntoResponse},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use directories::ProjectDirs;
use serde::Deserialize;
use serde::Serialize;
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
use web_archive::WebArchive;
use web_archive_model::{ArchiveJob, ArchiveRequest, WebArchiveSettings};

async fn process_job(job: ArchiveJob, archive: &WebArchive) -> anyhow::Result<()> {
    let url = job.req.metadata.url.clone();
    info!("Processing archive job for url '{url}'");

    debug!("{job:#?}");

    archive.save(job).await?;

    info!("Done with job url '{url}'");

    Ok(())
}

pub async fn job_processor(mut job_rx: mpsc::Receiver<ArchiveJob>, archive: WebArchive) {
    info!("job processor started");

    while let Some(job) = job_rx.recv().await {
        if let Err(err) = process_job(job, &archive).await {
            error!("job failed: {err}");
        }
    }

    info!("job processor exiting (channel closed)");
}
