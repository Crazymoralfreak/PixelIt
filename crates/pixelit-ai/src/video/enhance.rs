//! A clip made better: sharper, smoother, or both.
//!
//! The built-in way makes a clip sharper frame by frame: FFmpeg takes the
//! clip apart, the upscaler of the catalogue enlarges every frame four
//! times, the frame is brought down to twice its size, which calms the
//! flicker of fine detail, and FFmpeg puts the clip together with its sound.
//! ComfyUI does both with the templates of its kit: SeedVR2 keeps the frames
//! alike while it sharpens them, RIFE draws the frames between frames.
//! Sharpness always comes first.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use pixelit_core::{CancelToken, Error, Image, Result};
use pixelit_engine::Paths;

use super::media::{self, Media};
use super::{
    clip_extension, comfy, free_file, Made, Progress, VideoRequest, VideoSource, VideoTask,
};
use crate::catalog;
use crate::config::AiSettings;
use crate::generate::{decode_image, opaque_png};
use crate::history::{self, GeneratedKind, Picture, Record};
use crate::install;
use crate::kits;
use crate::net::{self, Net};
use crate::onnx::Onnx;
use crate::upscale;

/// The `service` of a clip that was made better.
pub const ENHANCE: &str = "enhance";

/// How much larger a sharper clip is.
const SCALE: u32 = 2;

/// The scale of the progress, and the parts of it the frames take.
const WHOLE: u32 = 1000;
const TAKEN: u32 = 50;
const SCALED: u32 = 900;

/// What makes the clip better.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Way {
    /// The upscaler of the catalogue and FFmpeg, on this computer.
    #[default]
    Builtin,
    /// The templates of the ComfyUI kit.
    Comfy,
}

/// One request to make a clip better.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EnhanceRequest {
    pub file: String,
    /// Twice the size, with the detail drawn in.
    pub sharp: bool,
    /// Twice the frames a second.
    pub smooth: bool,
    pub way: Way,
}

/// What is in place for making clips better.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnhanceChoice {
    /// Catalogue entries the built-in sharpness still needs.
    pub needs: Vec<String>,
    /// What those entries take to download.
    pub needs_bytes: u64,
    /// Whether the ComfyUI kit is in place.
    pub comfy: bool,
    /// Whether ComfyUI runs on another computer.
    pub remote: bool,
}

/// What each way has and lacks.
pub fn choice(paths: &Paths, settings: &AiSettings) -> EnhanceChoice {
    let mut needs = Vec::new();
    let mut needs_bytes = 0;
    for id in [catalog::FFMPEG, upscale::BUILTIN_ID] {
        if !install::is_installed(paths, id) {
            needs_bytes += install::install_size(paths, id).unwrap_or(0);
            needs.push(id.to_owned());
        }
    }
    EnhanceChoice {
        needs,
        needs_bytes,
        comfy: kits::list(paths, &settings.apps)
            .iter()
            .any(|kit| kit.id == kits::ENHANCE_KIT && kit.ready),
        remote: !net::is_local(&settings.generation.comfy_url),
    }
}

/// Whether the request sends the clip off this computer.
pub fn leaves(settings: &AiSettings, request: &EnhanceRequest) -> bool {
    request.way == Way::Comfy && !net::is_local(&settings.generation.comfy_url)
}

/// The ComfyUI template for what is asked.
fn template(request: &EnhanceRequest) -> Result<&'static str> {
    match (request.sharp, request.smooth) {
        (true, true) => Ok(kits::ENHANCE_BOTH),
        (true, false) => Ok(kits::ENHANCE_SHARP),
        (false, true) => Ok(kits::ENHANCE_SMOOTH),
        (false, false) => Err(Error::new("badArguments").with("name", "enhance")),
    }
}

/// Makes every frame of a clip larger with `scale` and puts the clip
/// together again, sound kept. `scratch` holds the frames meanwhile.
fn sharpen(
    media: &Media,
    file: &Path,
    scratch: &Path,
    target: &Path,
    scale: &mut dyn FnMut(&Image) -> Result<Image>,
    cancel: &CancelToken,
    progress: &Progress<'_>,
) -> Result<()> {
    let fps = media.probe(file)?.fps;
    let (taken, made) = (scratch.join("frames"), scratch.join("sharp"));
    fs::create_dir_all(&made)?;
    let part = |from: u32, to: u32| {
        move |done: u32, whole: u32| {
            if let Some(share) = (done.min(whole) * (to - from)).checked_div(whole) {
                progress(from + share, WHOLE);
            }
        }
    };
    let count = media.frames(file, &taken, cancel, &part(0, TAKEN))?;
    let step = part(TAKEN, SCALED);
    for (index, frame) in media::frame_files(&taken)?.iter().enumerate() {
        cancel.check()?;
        let image = decode_image(&fs::read(frame)?)?;
        let sharp = scale(&image)?;
        let name = frame.file_name().unwrap_or_default();
        fs::write(made.join(name), opaque_png(&sharp)?)?;
        // The frame is no longer needed: a long clip takes much room.
        let _ = fs::remove_file(frame);
        step(index as u32 + 1, count);
    }
    media.assemble(
        &made,
        fps,
        Some(file),
        None,
        target,
        cancel,
        &part(SCALED, WHOLE),
    )?;
    progress(WHOLE, WHOLE);
    Ok(())
}

/// Makes a clip better and writes the new clip into the history.
pub fn run(
    onnx: &Onnx,
    net: &Net,
    paths: &Paths,
    settings: &AiSettings,
    request: &EnhanceRequest,
    cancel: &CancelToken,
    progress: &Progress<'_>,
) -> Result<Record> {
    cancel.check()?;
    let file = Path::new(request.file.trim());
    if !file.is_file() {
        return Err(Error::new("notFound").with("path", &request.file));
    }
    if clip_extension(&request.file).is_none() {
        return Err(Error::new("unsupportedFormat").with("path", &request.file));
    }
    let wanted = template(request)?;
    let made = match request.way {
        Way::Comfy => comfy(
            net,
            paths,
            settings,
            &VideoRequest {
                task: VideoTask::Clip,
                source: VideoSource::Comfy,
                clip: request.file.trim().to_owned(),
                template: wanted.to_owned(),
                ..VideoRequest::default()
            },
            None,
            cancel,
            progress,
        )?,
        Way::Builtin => {
            if request.smooth {
                return Err(Error::new("enhanceNeedsComfy"));
            }
            let media = Media::of(paths)?;
            let scratch = paths
                .temp()
                .join(format!("enhance-{:08x}", fastrand::u32(..)));
            let target = free_file(paths, "mp4")?;
            let mut scale = |image: &Image| {
                upscale::scale(onnx, net, settings, image, upscale::BUILTIN, SCALE, cancel)
            };
            let done = sharpen(
                &media, file, &scratch, &target, &mut scale, cancel, progress,
            );
            let _ = fs::remove_dir_all(&scratch);
            if let Err(error) = done {
                let _ = fs::remove_file(&target);
                return Err(error);
            }
            Made {
                file: target,
                seed: 0,
                width: 0,
                height: 0,
                duration: 0,
                model: String::from(upscale::BUILTIN_NAME),
                template: String::new(),
            }
        }
    };
    remember(paths, &request.file, &made.file, &made.model)
}

/// Writes the better clip into the history with the request of the clip it
/// was made from. Its size is read from the file when FFmpeg is there.
fn remember(paths: &Paths, origin: &str, file: &Path, model: &str) -> Result<Record> {
    let first = history::find(paths, origin).unwrap_or_default();
    let (width, height) = Media::of(paths)
        .and_then(|media| media.probe(file))
        .map_or((0, 0), |probe| (probe.width, probe.height));
    history::record(
        paths,
        Record {
            id: String::new(),
            created: 0,
            model: model.to_owned(),
            width,
            height,
            source: origin.trim().to_owned(),
            kind: GeneratedKind::Video,
            pictures: vec![Picture {
                file: file
                    .file_name()
                    .map_or_default(|name| name.to_string_lossy().into_owned()),
                width,
                height,
                ..Picture::default()
            }],
            task: VideoTask::Clip.id().to_owned(),
            service: String::from(ENHANCE),
            ..first
        },
    )
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use pixelit_core::ops::resize::resize_to;
    use pixelit_core::pipeline::ResizeFilter;

    use super::*;
    use crate::video::media::testing::{live, sample};
    use crate::video::quiet;

    fn asked(sharp: bool, smooth: bool, way: Way) -> EnhanceRequest {
        EnhanceRequest {
            file: String::from("clip.mp4"),
            sharp,
            smooth,
            way,
        }
    }

    #[test]
    fn the_template_follows_what_is_asked() {
        assert_eq!(
            template(&asked(true, false, Way::Comfy)).unwrap(),
            "enhance-sharp"
        );
        assert_eq!(
            template(&asked(false, true, Way::Comfy)).unwrap(),
            "enhance-smooth"
        );
        assert_eq!(
            template(&asked(true, true, Way::Comfy)).unwrap(),
            "enhance-both"
        );
        assert_eq!(
            template(&asked(false, false, Way::Comfy)).unwrap_err().code,
            "badArguments"
        );
    }

    #[test]
    fn an_empty_computer_names_what_the_built_in_way_needs() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let settings = AiSettings::default();
        let choice = choice(&paths, &settings);
        assert_eq!(choice.needs, [catalog::FFMPEG, upscale::BUILTIN_ID]);
        assert!(choice.needs_bytes > 0);
        assert!(!choice.comfy && !choice.remote);
        assert!(!leaves(&settings, &asked(true, false, Way::Builtin)));
        assert!(!leaves(&settings, &asked(true, false, Way::Comfy)));

        // Smoothness is the work of ComfyUI, and a clip has to be there.
        let clip = home.path().join("clip.mp4");
        fs::write(&clip, b"clip").unwrap();
        let net = Net::new();
        let onnx = Onnx::new(paths.clone());
        let cancel = CancelToken::new();
        let mut request = asked(false, true, Way::Builtin);
        request.file = clip.display().to_string();
        let run = |request: &EnhanceRequest| {
            run(&onnx, &net, &paths, &settings, request, &cancel, &quiet)
                .unwrap_err()
                .code
        };
        assert_eq!(run(&request), "enhanceNeedsComfy");
        request.smooth = false;
        request.sharp = true;
        assert_eq!(run(&request), "mediaMissing");
        request.file = home.path().join("absent.mp4").display().to_string();
        assert_eq!(run(&request), "notFound");
    }

    #[test]
    fn a_live_clip_comes_back_twice_as_large_with_its_sound() {
        let Some((media, folder)) = live() else {
            return;
        };
        let cancel = CancelToken::new();
        let clip = folder.path().join("clip.mp4");
        sample(&media, &clip, "160x120", 12, 1, true);
        let target = folder.path().join("sharp.mp4");
        let scratch = folder.path().join("scratch");
        let last = AtomicU32::new(0);
        let progress = |done: u32, whole: u32| {
            assert_eq!(whole, WHOLE);
            // The share never goes back.
            assert!(last.swap(done, Ordering::Relaxed) <= done);
        };
        let mut frames = 0;
        let mut scale = |image: &Image| {
            frames += 1;
            resize_to(
                image,
                image.width() * SCALE,
                image.height() * SCALE,
                ResizeFilter::Nearest,
                false,
                None,
            )
        };
        sharpen(
            &media, &clip, &scratch, &target, &mut scale, &cancel, &progress,
        )
        .unwrap();
        assert_eq!(frames, 12);
        assert_eq!(last.load(Ordering::Relaxed), WHOLE);
        let probe = media.probe(&target).unwrap();
        assert_eq!((probe.width, probe.height), (320, 240));
        assert!((probe.fps - 12.0).abs() < 0.01);
        assert!(probe.audio);
        assert!(
            (900..=1150).contains(&probe.duration_ms),
            "{}",
            probe.duration_ms
        );
        // The frames of the source were dropped as they were used.
        assert!(media::frame_files(&scratch.join("frames"))
            .unwrap()
            .is_empty());
    }
}
