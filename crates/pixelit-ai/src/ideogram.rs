//! Ideogram 4.6 through its own API.
//!
//! One request draws a new picture or changes one that is sent with it. The
//! first picture of a request is the one being changed; the others show what
//! the result should look like. The key travels in the `Api-Key` header and
//! is kept for the host of the service, like every other key.

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::Value;

use pixelit_core::pipeline::{Mask, ResizeFilter};
use pixelit_core::{ops, CancelToken, Error, Image, Result};

use crate::config::AiSettings;
use crate::generate::{access, decode_image, opaque_png, png, Job, Source, Tick};
use crate::net::{self, Net, Part};

/// The address of the service when the settings name none.
pub const URL: &str = "https://api.ideogram.ai";

/// The model this section speaks to.
const ROUTE: &str = "/v2/image/generate/ideogram-4-6";

/// The rendering qualities of the service, the cheapest first. They stand
/// where other generators have a list of models.
pub const QUALITIES: [&str; 4] = ["very_low", "low", "medium", "high"];

/// The quality used when none is chosen.
pub const QUALITY: &str = "medium";

/// Most pictures one request carries, the changed one among them.
pub const MAX_IMAGES: usize = 5;

/// Most pictures besides the changed one when the request has a mask.
const MAX_BESIDE_MASK: usize = 3;

/// Longest side of a picture that is sent.
const SIDE: u32 = 4096;

/// Sides of an exact size are multiples of this.
const GRID: u32 = 32;

/// Most pixels of an exact size at the lowest quality, and at the others.
const LOW_AREA: u64 = 2048 * 2048;
const AREA: u64 = 4096 * 4096;

/// The largest seed the service takes.
const MAX_SEED: u64 = 2_147_483_647;

/// Most pictures of one request.
const MAX_COUNT: u32 = 8;

const WAIT: Duration = Duration::from_mins(15);

/// The address of the service: the one of the settings, or its own.
pub fn base(settings: &AiSettings) -> &str {
    match settings.generation.ideogram.url.trim() {
        "" => URL,
        url => url.trim_end_matches('/'),
    }
}

/// The quality a request asks for; a name the service does not know is the usual one.
pub fn quality(asked: &str) -> &'static str {
    QUALITIES
        .into_iter()
        .find(|name| *name == asked.trim())
        .unwrap_or(QUALITY)
}

/// The closest size the service draws: sides on its grid, inside its limits.
fn exact_size(width: u32, height: u32, quality: &str) -> (u32, u32) {
    let limit = if quality == "very_low" {
        LOW_AREA
    } else {
        AREA
    };
    let area = u64::from(width.max(1)) * u64::from(height.max(1));
    let scale = if area > limit {
        (limit as f64 / area as f64).sqrt()
    } else {
        1.0
    };
    let snap = |side: u32| {
        let scaled = (f64::from(side) * scale / f64::from(GRID)).floor() as u32;
        (scaled * GRID).max(256)
    };
    (snap(width), snap(height))
}

/// A picture small enough to send, as an opaque PNG.
fn sent(image: &Image) -> Result<Vec<u8>> {
    let longest = image.width().max(image.height());
    if longest <= SIDE {
        return opaque_png(image);
    }
    let side =
        |value: u32| ((u64::from(value) * u64::from(SIDE) / u64::from(longest)).max(1)) as u32;
    let small = ops::resize::resize_to(
        image,
        side(image.width()),
        side(image.height()),
        ResizeFilter::Lanczos3,
        false,
        None,
    )?;
    opaque_png(&small)
}

/// The mask as the service reads it: black where the picture changes, white
/// where it stays. `None` for a mask that covers everything or nothing,
/// which the service refuses.
fn mask_png(mask: &Mask, width: u32, height: u32) -> Result<Option<Vec<u8>>> {
    let changes = mask.data.iter().any(|cover| *cover > 127);
    let keeps = mask.data.iter().any(|cover| *cover <= 127);
    if !changes || !keeps {
        return Ok(None);
    }
    let mut rgba = Vec::with_capacity(mask.data.len() * 4);
    for cover in &mask.data {
        let level = if *cover > 127 { 0 } else { 255 };
        rgba.extend_from_slice(&[level, level, level, 255]);
    }
    let mut image = Image::from_rgba8(mask.width, mask.height, rgba)?;
    image.set_has_alpha(false);
    if mask.width != width || mask.height != height {
        image = ops::resize::resize_to(&image, width, height, ResizeFilter::Box, false, None)?;
    }
    png(&image).map(Some)
}

fn failed(detail: impl std::fmt::Display) -> Error {
    Error::new("generationFailed").detail(detail)
}

/// The pictures of an answer: every `url` of its `data`.
fn urls(answer: &Value) -> Vec<&str> {
    answer["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["url"].as_str())
        .collect()
}

pub(crate) fn generate(
    net: &Net,
    settings: &AiSettings,
    job: &Job<'_>,
    source: Option<&Source<'_>>,
    cancel: &CancelToken,
    tick: &Tick<'_>,
) -> Result<Vec<Image>> {
    let base = base(settings);
    let host = net::host_of(base).ok_or_else(|| Error::new("badUrl").with("url", base))?;
    let key =
        access(settings, base)?.ok_or_else(|| Error::new("keyMissing").with("host", &host))?;
    let quality = quality(job.checkpoint);

    let mut pictures = Vec::new();
    let mut mask = None;
    let mut sent_size = None;
    if let Some(source) = source {
        let bytes = sent(source.image)?;
        // The mask has the size of the picture as it is sent.
        let small = decode_image(&bytes)?;
        sent_size = Some((small.width(), small.height()));
        if let Some(area) = source.mask {
            mask = mask_png(area, small.width(), small.height())?;
        }
        pictures.push(bytes);
    }
    let room = if mask.is_some() {
        MAX_BESIDE_MASK
    } else {
        MAX_IMAGES - pictures.len()
    };
    for reference in job.references.iter().take(room) {
        pictures.push(sent(reference)?);
    }

    let count = job.count.clamp(1, MAX_COUNT).to_string();
    let seed = (job.seed % (MAX_SEED + 1)).to_string();
    let size = match (sent_size, mask.is_some()) {
        // A masked request always comes back at the size of its picture.
        (Some(_), true) => None,
        (Some(_), false) => Some(String::from("source")),
        (None, _) => {
            let (width, height) = exact_size(job.width, job.height, quality);
            Some(format!("{width}x{height}"))
        }
    };
    let mut parts = vec![
        Part::field("prompt", job.prompt),
        Part::field("quality", quality),
        Part::field("num_images", &count),
        Part::field("seed", &seed),
    ];
    if let Some(size) = &size {
        parts.push(Part::field("size", size));
    }
    for picture in &pictures {
        parts.push(Part::file("images", "image.png", "image/png", picture));
    }
    if let Some(mask) = &mask {
        parts.push(Part::file("mask", "mask.png", "image/png", mask));
    }

    tick(0, job.count, 0, 0, None);
    let url = format!("{base}{ROUTE}");
    let headers = [("Api-Key", key.as_str())];
    let (sender, receiver) = mpsc::channel();
    let answer = thread::scope(|scope| {
        scope.spawn(|| {
            let _ = sender.send(net.post_form_with(&url, &headers, &parts, Some(WAIT)));
        });
        loop {
            match receiver.recv_timeout(Duration::from_millis(300)) {
                Ok(answer) => break answer,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if cancel.is_cancelled() {
                        break Err(Error::cancelled());
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break Err(failed("the request ended without an answer"));
                }
            }
        }
    })?;
    let mut images = Vec::new();
    for url in urls(&answer) {
        cancel.check()?;
        images.push(decode_image(&net.get(
            url,
            None,
            Some(Duration::from_secs(180)),
        )?)?);
    }
    if images.is_empty() {
        return Err(failed("the service returned no pictures"));
    }
    Ok(images)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_size_lands_on_the_grid_inside_the_limits() {
        assert_eq!(exact_size(1024, 1024, "medium"), (1024, 1024));
        assert_eq!(exact_size(1000, 700, "medium"), (992, 672));
        assert_eq!(exact_size(100, 100, "medium"), (256, 256));
        let (width, height) = exact_size(4096, 4096, "very_low");
        assert!(u64::from(width) * u64::from(height) <= LOW_AREA);
        assert_eq!((width % GRID, height % GRID), (0, 0));
    }

    #[test]
    fn an_unknown_quality_is_the_usual_one() {
        assert_eq!(quality(" high "), "high");
        assert_eq!(quality("sdxl.safetensors"), QUALITY);
        assert_eq!(quality(""), QUALITY);
    }

    #[test]
    fn a_mask_is_black_where_the_picture_changes() {
        let half = Mask {
            width: 2,
            height: 1,
            data: vec![255, 0],
        };
        let bytes = mask_png(&half, 2, 1).unwrap().unwrap();
        let rgba = decode_image(&bytes).unwrap().to_rgba8();
        assert_eq!(&rgba[..3], &[0, 0, 0]);
        assert_eq!(&rgba[4..7], &[255, 255, 255]);
        let all = Mask {
            width: 2,
            height: 1,
            data: vec![255, 255],
        };
        assert!(mask_png(&all, 2, 1).unwrap().is_none());
    }

    #[test]
    fn the_pictures_of_an_answer_are_its_links() {
        let answer = json!({ "data": [
            { "url": "https://example.com/1.png", "seed": 1 },
            { "is_image_safe": false },
            { "url": "https://example.com/2.png" },
        ] });
        assert_eq!(
            urls(&answer),
            ["https://example.com/1.png", "https://example.com/2.png"]
        );
        assert!(urls(&json!({})).is_empty());
    }

    #[test]
    fn the_address_of_the_settings_wins() {
        let mut settings = AiSettings::default();
        assert_eq!(base(&settings), URL);
        settings.generation.ideogram.url = String::from("https://proxy.example/");
        assert_eq!(base(&settings), "https://proxy.example");
    }
}
