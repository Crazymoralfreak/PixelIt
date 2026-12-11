//! Clips: a video from a text, from a picture or from another clip, made by
//! the built-in engine, by a ComfyUI template or by a video service.
//!
//! Every source answers the same request: the task, the prompt, a picture or
//! a clip, the length, the shape and the seed. A source is listed with the
//! tasks it has and with the lengths and shapes it takes, so the form shows
//! nothing a source would refuse.

mod cloud;
pub mod engine;
pub mod enhance;
pub mod media;
pub mod setup;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use pixelit_core::{CancelToken, Error, Image, Result};
use pixelit_engine::Paths;

use crate::config::{AiSettings, GenerationProvider};
use crate::generate::{
    access, comfy_files, decode_image, opaque_png, run_comfy_outputs, upload_file, watch_comfy,
};
use crate::history::{self, GeneratedKind, Picture, Record};
use crate::kits;
use crate::net::{self, Net};
use crate::templates::{self, Output, Role, Task, Template, Values};

/// Longest wait for a clip of ComfyUI.
const COMFY_TIMEOUT: Duration = Duration::from_hours(3);

/// Largest clip that is kept or sent.
pub(crate) const MAX_CLIP: u64 = 2 * 1024 * 1024 * 1024;

/// Frames a second of a template that does not tell its own.
const DEFAULT_FPS: u32 = 24;

/// Pixels of a clip whose template has no size of its own.
const DEFAULT_AREA: u64 = 1280 * 704;

/// Lengths offered for a ComfyUI template, in seconds.
const COMFY_DURATIONS: [u32; 5] = [2, 3, 5, 8, 10];

/// Shapes offered for a ComfyUI template.
const COMFY_ASPECTS: [&str; 5] = ["16:9", "9:16", "1:1", "4:3", "3:4"];

/// The name a part cut out of a clip has in place of a source.
pub const TRIM: &str = "trim";

/// Extensions of the files a clip is kept in.
pub const CLIP_EXTENSIONS: [&str; 6] = ["mp4", "webm", "mov", "mkv", "gif", "webp"];

/// What a clip is made from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VideoTask {
    #[default]
    Text,
    Image,
    Clip,
}

impl VideoTask {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
            Self::Clip => "clip",
        }
    }

    /// The task a video template is for.
    const fn of(task: Task) -> Option<Self> {
        match task {
            Task::TextVideo => Some(Self::Text),
            Task::ImageVideo => Some(Self::Image),
            Task::ClipVideo => Some(Self::Clip),
            // A template that makes a clip better is run by `enhance`.
            Task::Create | Task::Edit | Task::Enhance => None,
        }
    }
}

/// Where a clip is made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VideoSource {
    /// stable-diffusion.cpp of the catalogue, on this computer.
    Builtin,
    #[default]
    Comfy,
    Kling,
    Luma,
    Runway,
}

impl VideoSource {
    /// Every source, in the order a request without one tries them.
    pub const ALL: [Self; 5] = [
        Self::Builtin,
        Self::Comfy,
        Self::Kling,
        Self::Luma,
        Self::Runway,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::Comfy => "comfy",
            Self::Kling => "kling",
            Self::Luma => "luma",
            Self::Runway => "runway",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Builtin => "Built-in",
            Self::Comfy => "ComfyUI",
            Self::Kling => "Kling 4.0",
            Self::Luma => "Luma Ray 3.2",
            Self::Runway => "Runway Gen-4.5",
        }
    }

    /// The source a step names; `None` for an empty or unknown name.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|source| source.id().eq_ignore_ascii_case(text.trim()))
    }
}

/// One request for a clip.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VideoRequest {
    pub task: VideoTask,
    pub source: VideoSource,
    pub prompt: String,
    /// What the clip must not have, for a template with such a field.
    pub negative: String,
    /// The picture a clip starts from.
    pub image: String,
    /// The clip to change.
    pub clip: String,
    /// Seconds; `0` is the length of the source.
    pub duration: u32,
    /// Width to height, as `16:9`. Empty is the shape of the source; a clip
    /// from a picture keeps the shape of the picture.
    pub aspect: String,
    /// `720p`, `1080p` and the like, for a service that offers a choice.
    pub resolution: String,
    pub seed: Option<u64>,
    /// ComfyUI template; empty is the first one for the task.
    pub template: String,
}

/// A ComfyUI template for a task, with what it has of its own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateChoice {
    pub id: String,
    pub name: String,
    /// Seconds of the template; `0` when it has no field for the length.
    pub duration: u32,
    /// The shape nearest to the size of the template; empty when it has no
    /// fields for the size.
    pub aspect: String,
    pub negative: bool,
    /// Lengths the model takes, in seconds; empty for the lengths of the
    /// task.
    pub durations: Vec<u32>,
}

/// One task of a source, with what the form may offer for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskChoice {
    pub task: VideoTask,
    /// What stands between the user and a clip: `engine` for the built-in
    /// engine without its programs, `kit` for an engine without a model and
    /// for a ComfyUI without a template, `cloudOff` for services that are
    /// not allowed, `key` for a service without a key. Empty when the source
    /// is ready.
    pub missing: String,
    pub durations: Vec<u32>,
    pub duration: u32,
    /// Shapes to choose from; empty when the shape follows the picture or
    /// the clip.
    pub aspects: Vec<String>,
    pub aspect: String,
    pub resolutions: Vec<String>,
    pub resolution: String,
    pub seed: bool,
    pub negative: bool,
    /// Longest clip the source changes, in seconds; `0` without a limit.
    pub longest: u32,
    pub templates: Vec<TemplateChoice>,
    /// The kit that brings what a ComfyUI without a template lacks; empty
    /// otherwise.
    pub kit: String,
}

/// A source as the form lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceChoice {
    pub source: VideoSource,
    pub name: String,
    /// Whether a request leaves this computer.
    pub remote: bool,
    /// The host a key is kept for; empty for ComfyUI.
    pub host: String,
    pub tasks: Vec<TaskChoice>,
}

impl SourceChoice {
    fn task(&self, task: VideoTask) -> Option<&TaskChoice> {
        self.tasks.iter().find(|choice| choice.task == task)
    }
}

/// A clip that has been made and saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Made {
    pub file: PathBuf,
    pub seed: u64,
    pub width: u32,
    pub height: u32,
    /// Seconds that were asked for; `0` when the source decided.
    pub duration: u32,
    /// The template or the model that made the clip.
    pub model: String,
    pub template: String,
}

/// Tells how far a clip is: the part done and the whole, `0` of `0` while
/// that is unknown.
pub type Progress<'a> = dyn Fn(u32, u32) + Sync + 'a;

pub fn quiet(_done: u32, _whole: u32) {}

// ------------------------------------------------------------------- shapes

/// The two numbers of `16:9`.
fn ratio_of(aspect: &str) -> Option<f64> {
    let (width, height) = aspect.trim().split_once(':')?;
    let width: f64 = width.trim().parse().ok()?;
    let height: f64 = height.trim().parse().ok()?;
    (width > 0.0 && height > 0.0).then(|| width / height)
}

/// The shape of `among` nearest to `ratio`.
pub(crate) fn nearest<'a>(ratio: f64, among: &[&'a str]) -> &'a str {
    let distance =
        |aspect: &str| ratio_of(aspect).map_or(f64::MAX, |other| (other.ln() - ratio.ln()).abs());
    among
        .iter()
        .copied()
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        .unwrap_or_default()
}

/// A size of the given shape with about `area` pixels, on a step of 16.
fn size_for(ratio: f64, area: u64) -> (u32, u32) {
    let side = |value: f64| (((value / 16.0).round() as u32).max(4)) * 16;
    let height = (area as f64 / ratio).sqrt();
    (side(height * ratio), side(height))
}

/// Frames of a clip of `seconds`. Video models take lengths of `4n + 1` or
/// `8n + 1` frames; the length the template has tells which.
fn frames(seconds: u32, fps: u32, own: u32) -> u32 {
    let step = match own.saturating_sub(1) {
        0 => 1,
        rest if rest % 8 == 0 => 8,
        rest if rest % 4 == 0 => 4,
        _ => 1,
    };
    let wanted = seconds.saturating_mul(fps.max(1));
    ((wanted + step / 2) / step).max(1) * step + 1
}

/// Seconds of a template of `length` frames.
fn seconds_of(length: u32, fps: u32) -> u32 {
    let fps = if fps == 0 { DEFAULT_FPS } else { fps };
    ((length.saturating_sub(1) + fps / 2) / fps).max(1)
}

/// The extension a clip of this name is kept with.
pub fn clip_extension(name: &str) -> Option<&'static str> {
    let extension = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    CLIP_EXTENSIONS
        .into_iter()
        .find(|known| *known == extension)
}

/// The media type of a clip file.
pub fn clip_mime(name: &str) -> &'static str {
    match clip_extension(name) {
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        Some("mkv") => "video/x-matroska",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        _ => "video/mp4",
    }
}

// ------------------------------------------------------------------ choices

fn template_choice(template: &Template) -> TemplateChoice {
    let own = template.defaults;
    let sized = template.has(Role::Width) && template.has(Role::Height);
    TemplateChoice {
        id: template.id.clone(),
        name: template.name.clone(),
        duration: if template.has(Role::Length) && own.length > 1 {
            seconds_of(own.length, own.fps)
        } else {
            0
        },
        aspect: if sized && own.width > 0 && own.height > 0 {
            nearest(f64::from(own.width) / f64::from(own.height), &COMFY_ASPECTS).to_owned()
        } else {
            String::new()
        },
        negative: template.has(Role::Negative),
        durations: Vec::new(),
    }
}

/// Whether a template is offered for a task of the form. A template of the
/// user that takes a clip and no text still changes a clip; the ones a kit
/// brings for that are run by `enhance`.
fn serves(template: &Template, task: VideoTask) -> bool {
    template.output == Output::Video
        && (VideoTask::of(template.task) == Some(task)
            || (task == VideoTask::Clip
                && template.task == Task::Enhance
                && template.kit.is_empty()))
}

/// ComfyUI with the video templates of the library. A text and a picture
/// are always listed, since a kit brings templates for both; a clip is
/// listed once a template takes one.
fn comfy_choice(paths: &Paths, settings: &AiSettings) -> SourceChoice {
    let found: Vec<Template> = templates::list(paths, settings)
        .into_iter()
        .filter(|template| template.output == Output::Video)
        .collect();
    let mut tasks = Vec::new();
    for task in [VideoTask::Text, VideoTask::Image, VideoTask::Clip] {
        let own: Vec<TemplateChoice> = found
            .iter()
            .filter(|template| serves(template, task))
            .map(template_choice)
            .collect();
        if own.is_empty() && task == VideoTask::Clip {
            continue;
        }
        let first = own.first().cloned().unwrap_or_default();
        tasks.push(TaskChoice {
            task,
            missing: String::from(if own.is_empty() { "kit" } else { "" }),
            durations: if task == VideoTask::Clip {
                Vec::new()
            } else {
                COMFY_DURATIONS.to_vec()
            },
            duration: first.duration,
            aspects: if task == VideoTask::Text {
                COMFY_ASPECTS
                    .iter()
                    .map(|aspect| (*aspect).to_owned())
                    .collect()
            } else {
                Vec::new()
            },
            aspect: first.aspect.clone(),
            resolutions: Vec::new(),
            resolution: String::new(),
            seed: true,
            negative: first.negative,
            longest: 0,
            kit: if own.is_empty() {
                kits::VIDEO_KIT.to_owned()
            } else {
                String::new()
            },
            templates: own,
        });
    }
    SourceChoice {
        source: VideoSource::Comfy,
        name: VideoSource::Comfy.name().to_owned(),
        remote: !net::is_local(&settings.generation.comfy_url),
        host: String::new(),
        tasks,
    }
}

/// Every source with its tasks.
pub fn options(paths: &Paths, settings: &AiSettings) -> Vec<SourceChoice> {
    VideoSource::ALL
        .into_iter()
        .map(|source| match source {
            VideoSource::Builtin => engine::choice(paths, settings),
            VideoSource::Comfy => comfy_choice(paths, settings),
            VideoSource::Kling | VideoSource::Luma | VideoSource::Runway => {
                cloud::choice(source, settings)
            }
        })
        .collect()
}

/// The source a step runs on: the one it names, or the first that is ready
/// for the task.
pub fn pick(choices: &[SourceChoice], task: VideoTask, asked: &str) -> Result<VideoSource> {
    if let Some(source) = VideoSource::parse(asked) {
        return Ok(source);
    }
    choices
        .iter()
        .find(|choice| {
            choice
                .task(task)
                .is_some_and(|ready| ready.missing.is_empty())
        })
        .map(|choice| choice.source)
        .ok_or_else(|| Error::new("videoNoSource"))
}

/// Whether a request for this source leaves the computer.
pub fn leaves(settings: &AiSettings, source: VideoSource) -> bool {
    match source {
        VideoSource::Builtin => false,
        VideoSource::Comfy => !net::is_local(&settings.generation.comfy_url),
        VideoSource::Kling | VideoSource::Luma | VideoSource::Runway => true,
    }
}

// --------------------------------------------------------------------- runs

fn failed(detail: impl std::fmt::Display) -> Error {
    Error::new("videoFailed").detail(detail)
}

fn fresh_seed() -> u64 {
    u64::from(fastrand::u32(..))
}

/// A free name in the folder of generated files.
pub fn free_file(paths: &Paths, extension: &str) -> Result<PathBuf> {
    let folder = paths.generated();
    fs::create_dir_all(&folder)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let mut number = 1u32;
    loop {
        let candidate = folder.join(format!("pixelit-{stamp}-{number}.{extension}"));
        if !candidate.exists() {
            return Ok(candidate);
        }
        number += 1;
    }
}

/// Reads the clip of a request, which has to be a file of a known kind.
fn read_clip(path: &str) -> Result<Vec<u8>> {
    let file = Path::new(path.trim());
    if path.trim().is_empty() || !file.is_file() {
        return Err(Error::new("videoNeedsClip"));
    }
    if clip_extension(path).is_none() {
        return Err(Error::new("unsupportedFormat").with("path", path));
    }
    let size = fs::metadata(file)?.len();
    if size > MAX_CLIP {
        return Err(Error::new("responseTooLarge").with("path", path));
    }
    Ok(fs::read(file)?)
}

/// Saves the clip at `url` under a free name.
fn fetch(
    net: &Net,
    paths: &Paths,
    url: &str,
    key: Option<&str>,
    extension: &str,
    cancel: &CancelToken,
) -> Result<PathBuf> {
    let target = free_file(paths, extension)?;
    net.download_capped(url, key, &target, MAX_CLIP, cancel)?;
    Ok(target)
}

struct Shape {
    width: u32,
    height: u32,
}

/// The size a template is asked for: the shape of the picture or of the
/// request at the area the template has. Zero keeps what the file has.
fn comfy_size(template: &Template, request: &VideoRequest, picture: Option<&Image>) -> Shape {
    let keep = Shape {
        width: 0,
        height: 0,
    };
    if !(template.has(Role::Width) && template.has(Role::Height)) {
        return keep;
    }
    let ratio = match picture {
        Some(image) if image.height() > 0 => {
            Some(f64::from(image.width()) / f64::from(image.height()))
        }
        _ => ratio_of(&request.aspect),
    };
    let Some(ratio) = ratio else {
        return keep;
    };
    let own = template.defaults;
    let area = match u64::from(own.width) * u64::from(own.height) {
        0 => DEFAULT_AREA,
        area => area,
    };
    let (width, height) = size_for(ratio.clamp(0.25, 4.0), area);
    Shape { width, height }
}

fn comfy(
    net: &Net,
    paths: &Paths,
    settings: &AiSettings,
    request: &VideoRequest,
    picture: Option<&Image>,
    cancel: &CancelToken,
    progress: &Progress<'_>,
) -> Result<Made> {
    let wanted = if request.template.trim().is_empty() {
        templates::list(paths, settings)
            .into_iter()
            .find(|template| serves(template, request.task))
            .map(|template| template.id)
            .ok_or_else(|| Error::new("videoNoTemplate"))?
    } else {
        request.template.trim().to_owned()
    };
    let loaded = templates::chosen(paths, settings, &wanted)?
        .ok_or_else(|| Error::new("templateMissing").with("name", &wanted))?;
    let template = &loaded.template;
    if template.output != Output::Video {
        return Err(Error::new("templateMakesPicture").with("name", &template.name));
    }
    let base = settings.generation.comfy_url.as_str();
    let key = access(settings, base)?;
    let key = key.as_deref();
    let image = match picture {
        Some(image) if template.has(Role::Image) => Some(upload_file(
            net,
            base,
            key,
            "png",
            "image/png",
            &opaque_png(image)?,
        )?),
        _ => None,
    };
    let clip = if template.has(Role::Video) {
        let bytes = read_clip(&request.clip)?;
        let extension = clip_extension(&request.clip).unwrap_or("mp4");
        Some(upload_file(
            net,
            base,
            key,
            extension,
            clip_mime(&request.clip),
            &bytes,
        )?)
    } else {
        None
    };
    let own = template.defaults;
    let fps = if own.fps == 0 { DEFAULT_FPS } else { own.fps };
    let length = if template.has(Role::Length) && request.duration > 0 {
        frames(request.duration, fps, own.length)
    } else {
        0
    };
    let size = comfy_size(template, request, picture);
    let seed = request.seed.unwrap_or_else(fresh_seed);
    let graph = loaded.fill(&Values {
        prompt: request.prompt.trim(),
        negative: request.negative.trim(),
        image: image.as_deref(),
        references: &[],
        video: clip.as_deref(),
        width: size.width,
        height: size.height,
        seed,
        steps: 0,
        cfg: 0.0,
        model: "",
        length,
        fps: 0,
    })?;
    // A missing model file is named before the server is asked to run.
    templates::check(net, base, key, &graph)?;
    let client = format!("pixelit-{:016x}", fastrand::u64(..));
    let stop = AtomicBool::new(false);
    let index = AtomicU32::new(0);
    let tick = |_index: u32, _count: u32, step: u32, steps: u32, _preview: Option<&[u8]>| {
        if steps > 0 {
            progress(step, steps);
        }
    };
    progress(0, 0);
    let outputs = thread::scope(|scope| {
        scope.spawn(|| {
            watch_comfy(net, base, key, &client, &index, 1, &stop, cancel, &tick);
        });
        let result = run_comfy_outputs(net, base, key, &client, &graph, cancel, COMFY_TIMEOUT);
        stop.store(true, Ordering::Relaxed);
        result
    })?;
    let saved = comfy_files(&outputs, &["images", "gifs", "videos"])
        .into_iter()
        .find_map(|file| clip_extension(&file.name).map(|extension| (file, extension)));
    let Some((file, extension)) = saved else {
        return Err(failed("the workflow saved no clip"));
    };
    let target = fetch(net, paths, &file.url(base), key, extension, cancel)?;
    Ok(Made {
        file: target,
        seed,
        width: if size.width > 0 {
            size.width
        } else {
            own.width
        },
        height: if size.height > 0 {
            size.height
        } else {
            own.height
        },
        duration: request.duration,
        model: template.name.clone(),
        template: template.id.clone(),
    })
}

/// Makes the clip of a request and saves it with the generated files.
/// `picture` stands for the file of the request when the picture is already
/// in memory, as it is for a step.
pub fn make(
    net: &Net,
    paths: &Paths,
    settings: &AiSettings,
    request: &VideoRequest,
    picture: Option<&Image>,
    cancel: &CancelToken,
    progress: &Progress<'_>,
) -> Result<Made> {
    cancel.check()?;
    if request.prompt.trim().is_empty() {
        return Err(Error::new("emptyPrompt"));
    }
    let loaded;
    let picture = match request.task {
        VideoTask::Image => {
            if let Some(image) = picture {
                Some(image)
            } else {
                let path = request.image.trim();
                if path.is_empty() {
                    return Err(Error::new("videoNeedsImage"));
                }
                let bytes =
                    fs::read(path).map_err(|_| Error::new("notFound").with("path", path))?;
                loaded = decode_image(&bytes).map_err(|error| error.with("path", path))?;
                Some(&loaded)
            }
        }
        VideoTask::Text | VideoTask::Clip => None,
    };
    match request.source {
        VideoSource::Builtin => engine::run(paths, settings, request, picture, cancel, progress),
        VideoSource::Comfy => comfy(net, paths, settings, request, picture, cancel, progress),
        VideoSource::Kling | VideoSource::Luma | VideoSource::Runway => {
            let clip = match request.task {
                VideoTask::Clip => Some(read_clip(&request.clip)?),
                VideoTask::Text | VideoTask::Image => None,
            };
            let seed = request.seed.unwrap_or_else(fresh_seed);
            let job = cloud::Job {
                request,
                picture,
                clip: clip.as_deref(),
                seed,
            };
            let url = cloud::run(net, settings, &job, cancel, progress)?;
            let extension = url
                .split(['?', '#'])
                .next()
                .and_then(clip_extension)
                .unwrap_or("mp4");
            // The address of the result is signed: it takes no key.
            let target = fetch(net, paths, &url, None, extension, cancel)?;
            Ok(Made {
                file: target,
                seed,
                width: 0,
                height: 0,
                duration: request.duration,
                model: request.source.name().to_owned(),
                template: String::new(),
            })
        }
    }
}

/// Writes a clip into the history of the studio. `origin` is the file the
/// clip was made from, when the request does not name it.
pub fn remember(
    paths: &Paths,
    request: &VideoRequest,
    made: &Made,
    origin: &str,
) -> Result<Record> {
    let source = match request.task {
        VideoTask::Text => "",
        VideoTask::Image if request.image.trim().is_empty() => origin,
        VideoTask::Image => request.image.trim(),
        VideoTask::Clip => request.clip.trim(),
    };
    history::record(
        paths,
        Record {
            prompt: request.prompt.trim().to_owned(),
            negative: request.negative.trim().to_owned(),
            final_prompt: request.prompt.trim().to_owned(),
            final_negative: request.negative.trim().to_owned(),
            provider: match request.source {
                VideoSource::Builtin => GenerationProvider::SdCpp,
                VideoSource::Comfy => GenerationProvider::Comfy,
                VideoSource::Kling | VideoSource::Luma | VideoSource::Runway => {
                    GenerationProvider::None
                }
            },
            model: made.model.clone(),
            width: made.width,
            height: made.height,
            source: source.to_owned(),
            kind: GeneratedKind::Video,
            pictures: vec![Picture {
                file: made
                    .file
                    .file_name()
                    .map_or_default(|name| name.to_string_lossy().into_owned()),
                seed: made.seed,
                favorite: false,
                width: made.width,
                height: made.height,
            }],
            template: made.template.clone(),
            task: request.task.id().to_owned(),
            service: request.source.id().to_owned(),
            duration: made.duration,
            aspect: request.aspect.trim().to_owned(),
            resolution: request.resolution.trim().to_owned(),
            ..Record::default()
        },
    )
}

/// Writes a part cut out of a clip into the history, with the request of
/// the clip it was cut from.
pub fn remember_part(paths: &Paths, origin: &str, file: &Path, seconds: u32) -> Result<Record> {
    let first = history::find(paths, origin).unwrap_or_default();
    let size = first.pictures.first().cloned().unwrap_or_default();
    history::record(
        paths,
        Record {
            id: String::new(),
            created: 0,
            source: origin.to_owned(),
            kind: GeneratedKind::Video,
            pictures: vec![Picture {
                file: file
                    .file_name()
                    .map_or_default(|name| name.to_string_lossy().into_owned()),
                favorite: false,
                ..size
            }],
            task: VideoTask::Clip.id().to_owned(),
            service: String::from(TRIM),
            duration: seconds,
            ..first
        },
    )
}

/// Keeps one frame of a clip as a PNG beside it and returns the file.
pub fn keep_frame(paths: &Paths, clip: &str, png: &[u8]) -> Result<PathBuf> {
    decode_image(png)?;
    let folder = paths.generated();
    fs::create_dir_all(&folder)?;
    let stem = Path::new(clip).file_stem().map_or_else(
        || String::from("clip"),
        |stem| stem.to_string_lossy().into_owned(),
    );
    let mut number = 1u32;
    let target = loop {
        let candidate = folder.join(format!("{stem}-frame-{number}.png"));
        if !candidate.exists() {
            break candidate;
        }
        number += 1;
    };
    fs::write(&target, png)?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_keeps_the_request_of_its_clip_and_a_frame_lies_beside_it() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let file = free_file(&paths, "mp4").unwrap();
        fs::write(&file, b"clip").unwrap();
        let request = VideoRequest {
            prompt: String::from("rain"),
            ..VideoRequest::default()
        };
        let made = Made {
            file: file.clone(),
            seed: 9,
            width: 1280,
            height: 704,
            duration: 5,
            model: String::from("Wan 2.2 Text to Video"),
            template: String::from("wan22-text"),
        };
        remember(&paths, &request, &made, "").unwrap();
        let part = free_file(&paths, "mp4").unwrap();
        fs::write(&part, b"part").unwrap();
        let origin = file.display().to_string();
        let entry = remember_part(&paths, &origin, &part, 2).unwrap();
        assert_eq!(entry.prompt, "rain");
        assert_eq!(entry.service, TRIM);
        assert_eq!(entry.task, "clip");
        assert_eq!(entry.duration, 2);
        assert_eq!(entry.source, origin);
        assert_eq!(entry.pictures[0].width, 1280);
        assert_eq!(history::list(&paths).len(), 2);

        let image =
            Image::new(2, 2, pixelit_core::Depth::Eight, pixelit_core::Color::WHITE).unwrap();
        let png = crate::generate::png(&image).unwrap();
        let frame = keep_frame(&paths, &origin, &png).unwrap();
        assert!(frame.is_file());
        assert_ne!(keep_frame(&paths, &origin, &png).unwrap(), frame);
        assert!(keep_frame(&paths, &origin, b"not a picture").is_err());
    }

    #[test]
    fn a_length_lands_on_the_step_of_the_model() {
        assert_eq!(frames(5, 24, 121), 121);
        assert_eq!(frames(3, 24, 121), 73);
        assert_eq!(frames(2, 16, 81), 33);
        // Five seconds at 25 frames are 125, and the step of eight is 129.
        assert_eq!(frames(5, 25, 97), 129);
        assert_eq!(frames(5, 16, 81), 81);
        assert_eq!(frames(2, 30, 60), 61);
        assert_eq!(seconds_of(121, 24), 5);
        assert_eq!(seconds_of(81, 16), 5);
        assert_eq!(seconds_of(33, 0), 1);
    }

    #[test]
    fn a_shape_keeps_the_area_of_the_template() {
        assert_eq!(size_for(16.0 / 9.0, 1280 * 704), (1264, 704));
        assert_eq!(size_for(1.0, 1280 * 704), (944, 944));
        let (width, height) = size_for(9.0 / 16.0, 1280 * 704);
        assert!(width < height);
        assert_eq!(width % 16, 0);
        assert_eq!(nearest(1.82, &COMFY_ASPECTS), "16:9");
        assert_eq!(nearest(0.7, &COMFY_ASPECTS), "3:4");
        assert_eq!(nearest(2.0, &[]), "");
        assert!(ratio_of("16:0").is_none());
        assert!(ratio_of("wide").is_none());
    }

    #[test]
    fn clips_are_told_by_their_extension() {
        assert_eq!(clip_extension("video/PixelIt_00001_.MP4"), Some("mp4"));
        assert_eq!(clip_extension("a.webm"), Some("webm"));
        assert_eq!(clip_extension("a.png"), None);
        assert_eq!(clip_mime("a.mov"), "video/quicktime");
        assert_eq!(clip_mime("a.mp4"), "video/mp4");
    }

    #[test]
    fn a_comfy_without_templates_still_offers_a_text_and_a_picture() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let settings = AiSettings::default();
        let choices = options(&paths, &settings);
        assert_eq!(choices.len(), VideoSource::ALL.len());
        let builtin = &choices[0];
        assert_eq!(builtin.source, VideoSource::Builtin);
        assert!(builtin
            .tasks
            .iter()
            .all(|choice| choice.missing == "engine"));
        let comfy = &choices[1];
        assert_eq!(comfy.source, VideoSource::Comfy);
        let tasks: Vec<VideoTask> = comfy.tasks.iter().map(|choice| choice.task).collect();
        assert_eq!(tasks, [VideoTask::Text, VideoTask::Image]);
        assert!(comfy.tasks.iter().all(|choice| choice.missing == "kit"));
        // Nothing is ready, so a step without a source has nowhere to go.
        assert_eq!(
            pick(&choices, VideoTask::Text, "").unwrap_err().code,
            "videoNoSource"
        );
        assert_eq!(
            pick(&choices, VideoTask::Text, "Luma").unwrap(),
            VideoSource::Luma
        );
    }

    #[test]
    fn a_kit_makes_comfy_ready_with_the_numbers_of_its_templates() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        for blueprint in crate::kits::templates_of("wan22") {
            templates::install(&paths, &blueprint).unwrap();
        }
        let choices = options(&paths, &AiSettings::default());
        let comfy = &choices[1];
        let text = comfy.task(VideoTask::Text).unwrap();
        assert!(text.missing.is_empty());
        assert_eq!(text.duration, 5);
        assert_eq!(text.aspect, "16:9");
        assert!(text.negative);
        assert_eq!(text.templates[0].id, "wan22-text");
        let image = comfy.task(VideoTask::Image).unwrap();
        assert!(image.aspects.is_empty());
        assert_eq!(image.templates[0].id, "wan22-image");
        assert_eq!(
            pick(&choices, VideoTask::Image, "").unwrap(),
            VideoSource::Comfy
        );
    }

    #[test]
    fn a_request_is_checked_before_anything_is_sent() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let net = Net::new();
        let settings = AiSettings::default();
        let cancel = CancelToken::new();
        let run = |request: &VideoRequest| {
            make(&net, &paths, &settings, request, None, &cancel, &quiet).unwrap_err()
        };
        assert_eq!(run(&VideoRequest::default()).code, "emptyPrompt");
        let mut request = VideoRequest {
            prompt: String::from("waves"),
            task: VideoTask::Image,
            ..VideoRequest::default()
        };
        assert_eq!(run(&request).code, "videoNeedsImage");
        request.task = VideoTask::Text;
        assert_eq!(run(&request).code, "videoNoTemplate");
        request.source = VideoSource::Luma;
        assert_eq!(run(&request).code, "cloudDisabled");
        request.task = VideoTask::Clip;
        assert_eq!(run(&request).code, "videoNeedsClip");
    }

    #[test]
    fn a_clip_is_written_into_the_history() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let file = free_file(&paths, "mp4").unwrap();
        fs::write(&file, b"clip").unwrap();
        let request = VideoRequest {
            task: VideoTask::Image,
            source: VideoSource::Runway,
            prompt: String::from(" slow zoom "),
            duration: 5,
            ..VideoRequest::default()
        };
        let made = Made {
            file: file.clone(),
            seed: 7,
            width: 0,
            height: 0,
            duration: 5,
            model: String::from("Runway Gen-4.5"),
            template: String::new(),
        };
        let entry = remember(&paths, &request, &made, "C:/photo.jpg").unwrap();
        assert_eq!(entry.kind, GeneratedKind::Video);
        assert_eq!(entry.task, "image");
        assert_eq!(entry.service, "runway");
        assert_eq!(entry.source, "C:/photo.jpg");
        assert_eq!(entry.prompt, "slow zoom");
        let listed = history::list(&paths);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].pictures[0].file, entry.pictures[0].file);
        assert_ne!(free_file(&paths, "mp4").unwrap(), file);
    }
}
