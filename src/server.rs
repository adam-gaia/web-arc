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
use web_archive::{DirEntry, Entry, WebArchive};
use web_archive_model::{ArchiveJob, ArchiveRequest, WebArchiveSettings};

use askama::Template;

// TODO: unify styles

#[derive(Debug, Clone)]
pub struct ServeDir {
    root_dir: PathBuf,
}

#[derive(Debug, Template)]
#[template(path = "index.html")]
struct IndexTemplate {}

#[derive(Debug, Template)]
#[template(path = "unlinked.html")]
struct UnlinkedTemplate<'a> {
    link: &'a str,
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
pub struct WebArchiveServer {
    archive: WebArchive,
}

impl WebArchiveServer {
    pub async fn new(settings: WebArchiveSettings) -> Result<Self> {
        let archive = WebArchive::new(settings.clone()).await?;

        Ok(Self { archive })
    }

    pub fn web_archive(&self) -> &WebArchive {
        &self.archive
    }

    pub async fn index(&self) -> Html<String> {
        let index = IndexTemplate {}.render().unwrap();
        Html(index)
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
                Some(entry) => {
                    let html = match entry {
                        Entry::File(html) => html,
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
                            html
                        }
                    };
                    (StatusCode::OK, Html(html)).into_response()
                }

                None => StatusCode::NOT_FOUND.into_response(),
            },
            Err(e) => {
                error!("Error getting path '{path:?}': {e}");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }
    }
}
