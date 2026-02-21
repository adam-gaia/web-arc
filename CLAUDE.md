# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Build & Run Commands

This project uses `just` as a task runner. Common commands:

```bash
just run          # Build everything and run server (RUST_LOG=debug)
just build        # Build extension + Rust crates
just build-extension  # Build only the browser extension
just gen-bindings # Generate TypeScript types from Rust models
just fmt          # Format code with treefmt
```

Individual component commands:

```bash
cargo build                        # Build Rust crates
cargo run                          # Run server
cargo test                         # Run all tests
cargo test --package webarc        # Test archive crate
cargo test --package web-arc-db    # Test database crate
tsc --project tsconfig.json        # Compile TypeScript
```

## Architecture

**Web Archive** is a local web page archival system with two main components:

### Server (Rust/Axum)

- Entry point: `src/main.rs`
- Runs on `localhost:3000`
- Main routes:
  - `POST /save` - Accepts archive requests from browser extension (rejects duplicate URLs)
  - `GET /archive/{*path}` - Serves archived pages with injected banner
  - `GET /link-redirect` - Handles rewritten links in archived pages
  - `GET /random` - Redirects to a random archived page
- API routes:
  - `GET/PATCH /api/archive/{id}` - Get/update archive metadata
  - `POST /api/archive/{id}/delete` - Delete an archive
  - `POST /api/archive/{id}/project` - Assign archive to a project
  - `GET /projects` - List all projects (JSON)
  - `POST /projects/create` - Create a new project
- Uses async job queue (Tokio MPSC channel) in `src/job.rs` for background processing

### Browser Extension (TypeScript)

- Located in `extension/`
- Manifest V2 format (`manifest.json`)
- Popup collects metadata (title, URL, tags, notes, project) and POSTs to server
- TypeScript types are generated from Rust models via `ts-rs` into `bindings/`

### Workspace Crates

| Crate | Purpose |
|-------|---------|
| `webarc` | Core archival logic - HTML processing, file storage, link rewriting, content search |
| `web-arc-db` | SQLite database layer using sqlx |
| `web-arc-model` | Shared data types, exports TypeScript definitions |
| `simpleurl` | URL parsing with winnow parser combinators |

### Data Flow

1. Extension captures page HTML and metadata
1. `POST /save` enqueues an `ArchiveJob`
1. Job processor (`src/job.rs`) calls `WebArchive.save()`
1. HTML is processed (scripts stripped, links rewritten) and saved to `~/.local/share/web-arc/archive/{domain}/{path}`
1. Text content extracted and saved to `~/.local/share/web-arc/content-index/{uuid}.txt` for full-text search
1. Metadata saved to SQLite at `~/.local/share/web-arc/data.db`
1. Banner is injected at serve time (not stored in file)

### HTML Processing

The `crates/archive/src/process.rs` module uses `dom_query` to:

- Strip scripts and DarkReader artifacts
- Rewrite links to route through `/link-redirect`
- Inject a metadata banner (at serve time) with breadcrumbs, edit form, and original URL

## Key Files

- `src/server.rs` - HTTP handlers and `WebArchiveServer` struct
- `crates/archive/src/lib.rs` - `WebArc` struct, save logic, URL-to-path mapping
- `crates/archive/src/process.rs` - HTML transformation (script removal, link rewriting, banner injection)
- `crates/archive/src/text_extract.rs` - Text extraction from HTML for content indexing
- `crates/archive/src/search.rs` - Ripgrep-based content search
- `crates/db/src/lib.rs` - Database operations and `SearchQuery` parsing
- `templates/` - Askama HTML templates (index, directory listing, unlinked page)

## Search

The search supports GitHub-style modifiers:

- Plain text: Full-text search on title/URL/notes (SQLite FTS)
- `url:github` - URL contains "github"
- `tag:rust` - Has tag "rust"
- `title:tutorial` - Title contains "tutorial"
- `notes:important` - Notes contain "important"
- `content:kubernetes` - Full-text search in archived page content (uses ripgrep)

Content search requires `rg` (ripgrep) to be installed. Text content is extracted from HTML at save time and stored in `content-index/` directory.

## Notes

- When updating the database schema, please add a new migration so that user data isn't lost, but updated
- All features must have automated tests. All bugfixes must have test(s) proving the bug is fixed
- We want most things to be static html. Keep the javascript to a minimum
