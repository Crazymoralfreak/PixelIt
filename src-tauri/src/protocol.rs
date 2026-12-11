//! The `pixelit://` protocol: pictures for the interface without passing
//! megabytes through JSON.
//!
//! - `/thumb?path=<file>&size=<pixels>`: a cached thumbnail;
//! - `/preview?path=<file>&size=<pixels>&page=<number>`: a file reduced for the screen;
//! - `/editor/<id>/base` and `/editor/<id>/render`: pictures of an editor session;
//! - `/video?path=<file>`: a clip the studio has made, in the parts the
//!   player asks for.
//!
//! Pictures leave this module decoded and re-encoded, never as the bytes of
//! a file. The bytes of a clip do leave it, and only from the folder of
//! generated files, so the protocol cannot be used to read arbitrary files.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use rayon::{ThreadPool, ThreadPoolBuilder};
use tauri::http::{header, Request, Response, StatusCode};
use tauri::{AppHandle, Manager, UriSchemeResponder, Url};

use pixelit_ai::video::{clip_extension, clip_mime};
use pixelit_core::{CancelToken, Error, Result};
use pixelit_engine::thumbs;

use crate::app::{lock, Core, Encoded};

pub const SCHEME: &str = "pixelit";

/// Pictures are decoded on a few threads of their own: a folder with a
/// thousand files asks for a thousand thumbnails at once.
const WORKERS: usize = 4;
const DEFAULT_THUMB: u32 = 256;
const DEFAULT_PREVIEW: u32 = 2048;
const MAX_SIDE: u32 = 8192;

/// Most bytes of a clip in one answer. A player asks for the rest as it
/// plays, and jumps by asking for another part.
const CLIP_PART: u64 = 2 * 1024 * 1024;

static POOL: LazyLock<Option<ThreadPool>> = LazyLock::new(|| {
    ThreadPoolBuilder::new()
        .num_threads(WORKERS)
        .thread_name(|index| format!("pixelit-image-{index}"))
        .build()
        .ok()
});

/// A request taken apart: the path segments and the query values.
struct Query {
    segments: Vec<String>,
    path: Option<PathBuf>,
    size: Option<u32>,
    page: u32,
}

fn parse(uri: &str) -> Option<Query> {
    let url = Url::parse(uri).ok()?;
    let segments = url
        .path_segments()?
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect();
    let mut query = Query {
        segments,
        path: None,
        size: None,
        page: 0,
    };
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "path" => query.path = Some(PathBuf::from(value.as_ref())),
            "size" => query.size = value.parse().ok(),
            "page" => query.page = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    Some(query)
}

fn serve(core: &Core, query: &Query) -> Result<Encoded> {
    let not_found = || Error::new("notFound");
    let cancel = CancelToken::new();
    let segments: Vec<&str> = query.segments.iter().map(String::as_str).collect();
    match segments.as_slice() {
        ["thumb"] => {
            let path = query.path.as_ref().ok_or_else(not_found)?;
            let side = query.size.unwrap_or(DEFAULT_THUMB).clamp(16, MAX_SIDE);
            thumbs::thumbnail(core.paths(), &core.engine.runner(), path, side, &cancel)
        }
        ["preview"] => {
            let path = query.path.as_ref().ok_or_else(not_found)?;
            let side = query.size.unwrap_or(DEFAULT_PREVIEW).clamp(16, MAX_SIDE);
            thumbs::preview_bytes(&core.engine.runner(), path, side, query.page, &cancel)
        }
        ["editor", id, kind] => {
            let editor = core.editor(id.parse().map_err(|_| not_found())?)?;
            match *kind {
                "base" => Ok(editor.base.clone()),
                "render" => Ok(lock(&editor.rendered).clone()),
                _ => Err(not_found()),
            }
        }
        _ => Err(not_found()),
    }
}

fn respond(responder: UriSchemeResponder, result: Result<Encoded>) {
    let response = match result {
        Ok((bytes, mime)) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, mime)
            // The interface puts the change time of the file, or the version
            // of an editor render, into the address: equal addresses are
            // equal pictures.
            .header(header::CACHE_CONTROL, "private, max-age=3600")
            .body(bytes),
        Err(error) => {
            let status = if error.code == "notFound" || error.code == "sessionMissing" {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::UNPROCESSABLE_ENTITY
            };
            Response::builder()
                .status(status)
                .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                .body(error.code.into_bytes())
        }
    };
    if let Ok(response) = response {
        responder.respond(response);
    }
}

/// A part of a clip: its bytes, where they lie and how long the file is.
struct ClipPart {
    bytes: Vec<u8>,
    mime: &'static str,
    start: u64,
    total: u64,
    /// The request named a range, so the answer names it too.
    ranged: bool,
}

/// The first and the last byte a `Range` header asks for. `None` for a
/// header that cannot be met.
fn range_of(header: &str, total: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    // Several ranges in one request are not served; a player asks for one.
    let (first, last) = spec.split(',').next()?.trim().split_once('-')?;
    let last_byte = total.checked_sub(1)?;
    if first.is_empty() {
        let tail: u64 = last.parse().ok()?;
        return (tail > 0).then(|| (total.saturating_sub(tail), last_byte));
    }
    let start: u64 = first.parse().ok()?;
    let end = match last {
        "" => last_byte,
        last => last.parse::<u64>().ok()?.min(last_byte),
    };
    (start <= end).then_some((start, end))
}

/// Whether `path` is a clip inside the folder of generated files.
fn generated_clip(home: &Path, path: &Path) -> Option<PathBuf> {
    let file = path.canonicalize().ok()?;
    let home = home.canonicalize().ok()?;
    let name = file.file_name()?.to_str()?;
    (file.starts_with(&home) && file.is_file() && clip_extension(name).is_some()).then_some(file)
}

fn clip_part(core: &Core, query: &Query, range: Option<&str>) -> Result<Option<ClipPart>> {
    let not_found = || Error::new("notFound");
    let asked = query.path.as_ref().ok_or_else(not_found)?;
    let path = generated_clip(&core.paths().generated(), asked).ok_or_else(not_found)?;
    let mut file = File::open(&path)?;
    let total = file.metadata()?.len();
    let (start, end) = match range {
        Some(header) => match range_of(header, total) {
            Some((start, end)) => (start, end.min(start + CLIP_PART - 1)),
            None => return Ok(None),
        },
        None => (0, total.saturating_sub(1)),
    };
    let length = if total == 0 { 0 } else { end - start + 1 };
    let mut bytes = vec![0u8; length as usize];
    file.seek(SeekFrom::Start(start))?;
    file.read_exact(&mut bytes)?;
    Ok(Some(ClipPart {
        bytes,
        mime: clip_mime(&path.to_string_lossy()),
        start,
        total,
        ranged: range.is_some(),
    }))
}

fn respond_clip(responder: UriSchemeResponder, result: Result<Option<ClipPart>>) {
    let part = match result {
        Ok(Some(part)) => part,
        Ok(None) => {
            if let Ok(response) = Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .body(Vec::new())
            {
                responder.respond(response);
            }
            return;
        }
        Err(error) => return respond(responder, Err(error)),
    };
    let mut builder = Response::builder()
        .header(header::CONTENT_TYPE, part.mime)
        .header(header::ACCEPT_RANGES, "bytes")
        // The player draws a frame onto a canvas for "frame to the editor",
        // which a page may read back only with this header.
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::CACHE_CONTROL, "private, max-age=3600");
    builder = if part.ranged {
        let end = (part.start + part.bytes.len() as u64).saturating_sub(1);
        builder.status(StatusCode::PARTIAL_CONTENT).header(
            header::CONTENT_RANGE,
            format!("bytes {}-{end}/{}", part.start, part.total),
        )
    } else {
        builder.status(StatusCode::OK)
    };
    if let Ok(response) = builder.body(part.bytes) {
        responder.respond(response);
    }
}

/// Answers a request of the web view. Called on the main thread, so the work
/// goes to the pool.
pub fn handle(app: &AppHandle, request: &Request<Vec<u8>>, responder: UriSchemeResponder) {
    let Some(core) = app.try_state::<Arc<Core>>().map(|core| Arc::clone(&core)) else {
        respond(responder, Err(Error::new("notFound")));
        return;
    };
    let Some(query) = parse(&request.uri().to_string()) else {
        respond(responder, Err(Error::new("notFound")));
        return;
    };
    let clip = query.segments.len() == 1 && query.segments[0] == "video";
    let range = request
        .headers()
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let work = move || {
        if clip {
            respond_clip(responder, clip_part(&core, &query, range.as_deref()));
        } else {
            respond(responder, serve(&core, &query));
        }
    };
    match POOL.as_ref() {
        Some(pool) => pool.spawn(work),
        None => work(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_taken_apart() {
        let query = parse("http://pixelit.localhost/thumb?path=C%3A%5CPhotos%5Ca%20b.jpg&size=320")
            .unwrap();
        assert_eq!(query.segments, ["thumb"]);
        assert_eq!(query.path, Some(PathBuf::from(r"C:\Photos\a b.jpg")));
        assert_eq!(query.size, Some(320));
        let editor = parse("pixelit://localhost/editor/7/render?v=3").unwrap();
        assert_eq!(editor.segments, ["editor", "7", "render"]);
        assert_eq!(editor.page, 0);
        assert!(parse("not a url").is_none());
    }

    #[test]
    fn a_range_names_the_bytes_a_player_asks_for() {
        assert_eq!(range_of("bytes=0-", 100), Some((0, 99)));
        assert_eq!(range_of("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(range_of("bytes=90-500", 100), Some((90, 99)));
        assert_eq!(range_of("bytes=-10", 100), Some((90, 99)));
        assert_eq!(range_of("bytes=100-", 100), None);
        assert_eq!(range_of("bytes=20-10", 100), None);
        assert_eq!(range_of("bytes=0-", 0), None);
        assert_eq!(range_of("items=0-1", 100), None);
    }

    #[test]
    fn only_clips_of_the_generated_folder_are_handed_out() {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().join("generated");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("clip.mp4"), b"clip").unwrap();
        std::fs::write(home.join("picture.png"), b"png").unwrap();
        std::fs::write(folder.path().join("other.mp4"), b"clip").unwrap();
        assert!(generated_clip(&home, &home.join("clip.mp4")).is_some());
        assert!(generated_clip(&home, &home.join("picture.png")).is_none());
        assert!(generated_clip(&home, &home.join("missing.mp4")).is_none());
        assert!(generated_clip(&home, &folder.path().join("other.mp4")).is_none());
        assert!(generated_clip(&home, &home.join("..").join("other.mp4")).is_none());
    }
}
