//! The studio: generation, styles and the pictures already made.
//!
//! A request leaves this computer only when the chosen generator is outside
//! it and the user has agreed. The pictures and the request that made them
//! stay in the application's data.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::Emitter;

use pixelit_ai::generate::{self, save_generated, GenerateRequest, Outcome, Source};
use pixelit_ai::parameters::{self, Parameters};
use pixelit_ai::templates::{self, Draft, Slot, Template};
use pixelit_ai::video::setup::Setup;
use pixelit_ai::video::{self, SourceChoice};
use pixelit_ai::{
    history, styles, AppKind, Expand, GenerationProvider, Style, VideoRequest, VideoSource,
};
use pixelit_core::ops::annotate::stroke_mask;
use pixelit_core::pipeline::{Mask, Stroke};
use pixelit_core::{Error, Image, Result};
use pixelit_engine::{JobContext, Lane};

use super::neural::confirm_cloud;
use super::{display, CoreState};
use crate::app::Core;
use crate::shell::text::text;

pub(super) fn changed(core: &Core) {
    let _ = core.app().emit("generated:changed", ());
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_default(|name| name.to_string_lossy().into_owned())
}

fn union(mut base: Mask, extra: &Mask) -> Mask {
    for (pixel, cover) in base.data.iter_mut().zip(&extra.data) {
        if *cover > *pixel {
            *pixel = *cover;
        }
    }
    base
}

/// The picture to send, grown when asked, and the area the generator may change.
fn prepare_source(
    image: Image,
    strokes: &[Stroke],
    expand: Expand,
) -> Result<(Image, Option<Mask>)> {
    let (image, grown) = if expand.is_empty() {
        (image, None)
    } else {
        let (canvas, mask) = pixelit_ai::outpaint::prepare(&image, expand)?;
        (canvas, Some(mask))
    };
    if strokes.is_empty() {
        return Ok((image, grown));
    }
    let painted = stroke_mask(image.width(), image.height(), strokes);
    let mask = Some(match grown {
        Some(grown) => union(grown, &painted),
        None => painted,
    });
    Ok((image, mask))
}

fn note_of(outcome: &Outcome, image: &Image, seed: u64, embed: bool) -> Option<String> {
    if !embed {
        return None;
    }
    Some(parameters::write(&Parameters {
        prompt: outcome.prompt.clone(),
        negative: outcome.negative.clone(),
        steps: outcome.steps,
        cfg: outcome.cfg,
        seed,
        width: image.width(),
        height: image.height(),
        model: outcome.model.clone(),
        sampler: outcome.tuning.sampler.clone(),
    }))
}

fn remember(
    core: &Core,
    outcome: &Outcome,
    files: &[PathBuf],
    images: &[Image],
    start: &GenerateStart,
) -> Result<history::Record> {
    let pictures = files
        .iter()
        .zip(images)
        .enumerate()
        .map(|(index, (path, image))| history::Picture {
            file: file_name(path),
            seed: outcome.seeds.get(index).copied().unwrap_or(0),
            favorite: false,
            width: image.width(),
            height: image.height(),
        })
        .collect();
    let kind = if !start.expand.is_empty() {
        history::GeneratedKind::Outpaint
    } else if start.source.is_some() {
        history::GeneratedKind::Edit
    } else {
        history::GeneratedKind::Create
    };
    let entry = history::record(
        core.paths(),
        history::Record {
            prompt: start.request.prompt.clone(),
            negative: start.request.negative.clone(),
            styles: start.request.styles.clone(),
            final_prompt: outcome.prompt.clone(),
            final_negative: outcome.negative.clone(),
            provider: outcome.provider,
            model: outcome.model.clone(),
            width: outcome.width,
            height: outcome.height,
            steps: outcome.steps,
            cfg: outcome.cfg,
            strength: start.request.strength,
            source: start.source.clone().unwrap_or_default(),
            kind,
            pictures,
            tuning: outcome.tuning.clone(),
            template: outcome.template.clone(),
            references: start
                .request
                .references
                .iter()
                .map(|file| file.trim().to_owned())
                .filter(|file| !file.is_empty())
                .take(generate::MAX_REFERENCES)
                .collect(),
            ..history::Record::default()
        },
    )?;
    changed(core);
    Ok(entry)
}

// ---------------------------------------------------------------- generation

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GenerateStart {
    pub request: GenerateRequest,
    /// Picture to start from. Empty creates a new picture.
    pub source: Option<String>,
    /// Area to change. Empty changes the whole picture.
    pub strokes: Vec<Stroke>,
    pub expand: Expand,
    /// The user agreed to send the picture and the prompt off this computer.
    pub confirmed: bool,
    /// 1 keeps the size and runs the upscaler. 2 or 4 enlarges. 0 leaves the
    /// generated size.
    pub upscale: u32,
}

/// The scale a request asks for: 0, 1, 2 or 4.
fn enlargement(asked: u32) -> u32 {
    pixelit_ai::upscale::output_scale(asked)
}

/// Generates pictures as a job. The result is the history entry, including
/// the paths of the saved files.
#[tauri::command(async)]
pub fn generate_start(core: CoreState<'_>, start: GenerateStart) -> Result<u64> {
    core.ensure_not_updating()?;
    if start.request.prompt.trim().is_empty() {
        return Err(Error::new("emptyPrompt"));
    }
    let settings = core.ai.settings();
    let provider = match start.request.provider {
        GenerationProvider::None => settings.generation.provider,
        chosen => chosen,
    };
    confirm_cloud(
        &core,
        generate::leaves_with(&settings, provider),
        start.confirmed,
    )?;
    let enlarge = enlargement(start.upscale);
    // Asked before the generation, so a long run does not end without its picture.
    if enlarge > 0
        && pixelit_ai::upscale::uses_builtin(&settings)
        && !core.ai.capabilities().upscale
    {
        return Err(Error::new("modelMissing").with("model", "upscale"));
    }
    let title: String = start.request.prompt.chars().take(60).collect();
    let core = Arc::clone(core.inner());
    Ok(core.engine.jobs.spawn("generate", &title, Lane::Gpu, {
        let core = Arc::clone(&core);
        move |job: &JobContext| {
            let loaded = match &start.source {
                Some(path) => Some(
                    core.engine
                        .runner()
                        .load(Path::new(path), 0, &job.cancel)?
                        .media
                        .into_first()
                        .ok_or_else(|| Error::new("emptyImage").with("path", path))?,
                ),
                None => None,
            };
            let (picture, mask) = match loaded {
                Some(image) => {
                    let (image, mask) = prepare_source(image, &start.strokes, start.expand)?;
                    (Some(image), mask)
                }
                None => (None, None),
            };
            let source = picture.as_ref().map(|image| Source {
                image,
                mask: mask.as_ref(),
            });
            let app = core.app().clone();
            let tick = |index: u32, count: u32, step: u32, steps: u32, preview: Option<&[u8]>| {
                emit_preview(&app, index, count, step, steps, preview);
            };
            let outcome = core
                .ai
                .generate(&start.request, source.as_ref(), &job.cancel, &tick)?;
            let placed: Vec<Image> = match &picture {
                Some(picture) => outcome
                    .images
                    .iter()
                    .map(|image| pixelit_ai::place(picture, image, mask.as_ref()))
                    .collect::<Result<Vec<_>>>()?,
                None => outcome.images.clone(),
            };
            let embed = core.ai.settings().generation.embed_parameters;
            let notes: Vec<String> = placed
                .iter()
                .enumerate()
                .map(|(index, image)| {
                    note_of(
                        &outcome,
                        image,
                        outcome.seeds.get(index).copied().unwrap_or(0),
                        embed,
                    )
                    .unwrap_or_default()
                })
                .collect();
            // The note keeps the size that was generated, so a repeat asks for it again.
            let mut notice = outcome.notice;
            let kept = if enlarge > 0 {
                let total = placed.len() as u64;
                let label = format!("×{enlarge}");
                let mut enlarged = Vec::with_capacity(placed.len());
                for (index, image) in placed.iter().enumerate() {
                    job.progress(index as u64, total, &label);
                    match core.ai.enlarge(
                        image,
                        enlarge,
                        &pixelit_ai::upscale::Notes::from_outcome(&outcome, index),
                        index as u32,
                        placed.len() as u32,
                        &job.cancel,
                        &tick,
                    ) {
                        Ok(done) => {
                            if notice.is_empty() {
                                notice = done.notice;
                            }
                            enlarged.push(done.image);
                        }
                        // The picture is already drawn. A silent upscaler must
                        // not throw that away.
                        Err(error) if error.is_cancelled() => return Err(error),
                        Err(_) => {
                            if notice.is_empty() {
                                notice = "upscaleFailed";
                            }
                            enlarged.push(image.clone());
                        }
                    }
                }
                enlarged
            } else {
                placed
            };
            let files = save_generated(core.paths(), &kept, Some(&notes))?;
            let mut entry = remember(&core, &outcome, &files, &kept, &start)?;
            let folder = core.paths().generated();
            for picture in &mut entry.pictures {
                picture.file = display(&folder.join(&picture.file));
            }
            with_notice(&entry, notice)
        }
    }))
}

#[tauri::command(async)]
pub fn generation_models(core: CoreState<'_>, provider: String) -> Result<pixelit_ai::ModelList> {
    pixelit_ai::checkpoints::list(
        core.ai.net(),
        core.paths(),
        &core.ai.settings(),
        GenerationProvider::parse(&provider),
    )
}

/// The samplers, schedules, VAE and LoRA files of a generator. A generator
/// that is not running gives an error, and the form keeps what it has.
#[tauri::command(async)]
pub fn generation_options(core: CoreState<'_>, provider: String) -> Result<pixelit_ai::Options> {
    pixelit_ai::checkpoints::options(
        core.ai.net(),
        &core.ai.settings(),
        GenerationProvider::parse(&provider),
    )
}

/// Whether the generator of the studio answers, and whether it can be
/// started or stopped from here.
#[tauri::command(async)]
pub fn generator_status(core: CoreState<'_>, provider: String) -> pixelit_ai::apps::Service {
    let settings = core.ai.settings();
    let provider = match GenerationProvider::parse(&provider) {
        GenerationProvider::None => settings.generation.provider,
        chosen => chosen,
    };
    let (kind, url) = match provider {
        GenerationProvider::Comfy => (AppKind::Comfy, &settings.generation.comfy_url),
        GenerationProvider::Forge => (AppKind::Forge, &settings.generation.forge_url),
        GenerationProvider::None
        | GenerationProvider::SdCpp
        | GenerationProvider::Cloud
        | GenerationProvider::Ideogram => {
            return pixelit_ai::apps::Service::remote();
        }
    };
    core.ai
        .apps_host
        .service(core.ai.net(), &settings.apps, kind, url)
}

#[tauri::command(async)]
pub fn prompt_improve(core: CoreState<'_>, text: String, confirmed: bool) -> Result<String> {
    let settings = core.ai.settings();
    if !settings.assistant.is_set() {
        return Err(Error::new("providerNotSet"));
    }
    let remote = !pixelit_ai::net::is_local(&settings.assistant.url);
    confirm_cloud(&core, remote, confirmed)?;
    core.ai.improve_prompt(&text)
}

/// Translates a prompt into English, with the local model or the assistant.
#[tauri::command(async)]
pub fn prompt_translate(
    core: CoreState<'_>,
    text: String,
    with: String,
    confirmed: bool,
) -> Result<String> {
    let local = with != "assistant";
    if !local {
        let settings = core.ai.settings();
        if !settings.assistant.is_set() {
            return Err(Error::new("providerNotSet"));
        }
        let remote = !pixelit_ai::net::is_local(&settings.assistant.url);
        confirm_cloud(&core, remote, confirmed)?;
    }
    core.ai.translate_prompt(&text, local)
}

/// The generation settings stored in a PNG, when it has them.
#[tauri::command(async)]
pub fn picture_parameters(path: String) -> Result<Option<ParametersOut>> {
    let bytes = std::fs::read(&path)?;
    let Some(text) = pixelit_codecs::png_text(&bytes, "parameters") else {
        return Ok(None);
    };
    Ok(parameters::read(&text).map(ParametersOut::from))
}

// ------------------------------------------------------------------- history

#[tauri::command(async)]
pub fn generated_list(core: CoreState<'_>) -> Vec<history::Record> {
    let mut records = history::list(core.paths());
    let folder = core.paths().generated();
    for record in &mut records {
        for picture in &mut record.pictures {
            picture.file = display(&folder.join(&picture.file));
        }
    }
    records
}

#[tauri::command(async)]
pub fn generated_delete(core: CoreState<'_>, files: Vec<String>) -> Result<u32> {
    let removed = history::forget(core.paths(), &files)?;
    changed(&core);
    Ok(removed)
}

#[tauri::command(async)]
pub fn generated_favorite(core: CoreState<'_>, file: String, on: bool) -> Result<bool> {
    let on = history::favorite(core.paths(), &file, on)?;
    changed(&core);
    Ok(on)
}

#[tauri::command(async)]
pub fn generated_export(
    core: CoreState<'_>,
    files: Vec<String>,
    folder: String,
) -> Result<Vec<String>> {
    let written = history::export(core.paths(), &files, Path::new(&folder))?;
    Ok(written.iter().map(|path| display(path)).collect())
}

/// Enlarges one generated picture with the chosen upscaler and keeps the result.
#[tauri::command(async)]
pub fn generated_upscale(core: CoreState<'_>, file: String, factor: u32) -> Result<u64> {
    core.ensure_not_updating()?;
    let settings = core.ai.settings();
    if pixelit_ai::upscale::uses_builtin(&settings) && !core.ai.capabilities().upscale {
        return Err(Error::new("modelMissing").with("model", "upscale"));
    }
    let factor = match pixelit_ai::upscale::output_scale(factor) {
        1 => 1,
        4 => 4,
        _ => 2,
    };
    let title = file_name(Path::new(&file));
    let core = Arc::clone(core.inner());
    Ok(core.engine.jobs.spawn("upscale", &title, Lane::Gpu, {
        let core = Arc::clone(&core);
        move |job: &JobContext| {
            let image = core
                .engine
                .runner()
                .load(Path::new(&file), 0, &job.cancel)?
                .media
                .into_first()
                .ok_or_else(|| Error::new("emptyImage").with("path", &file))?;
            let notes = pixelit_ai::upscale::notes_of_file(core.paths(), Path::new(&file));
            let app = core.app().clone();
            let tick = |index: u32, count: u32, step: u32, steps: u32, preview: Option<&[u8]>| {
                emit_preview(&app, index, count, step, steps, preview);
            };
            let done = core
                .ai
                .enlarge(&image, factor, &notes, 0, 1, &job.cancel, &tick)?;
            let entry = keep_remade(
                &core,
                notes,
                &file,
                done.image,
                history::GeneratedKind::Upscale,
            )?;
            with_notice(&entry, done.notice)
        }
    }))
}

/// Paints detail into one generated picture at its own size and keeps the
/// result next to it.
#[tauri::command(async)]
pub fn generated_refine(core: CoreState<'_>, file: String, confirmed: bool) -> Result<u64> {
    core.ensure_not_updating()?;
    let settings = core.ai.settings();
    confirm_cloud(&core, generate::leaves_computer(&settings), confirmed)?;
    let title = file_name(Path::new(&file));
    let core = Arc::clone(core.inner());
    Ok(core.engine.jobs.spawn("refine", &title, Lane::Gpu, {
        let core = Arc::clone(&core);
        move |job: &JobContext| {
            let notes = pixelit_ai::upscale::notes_of_file(core.paths(), Path::new(&file));
            let image = core
                .engine
                .runner()
                .load(Path::new(&file), 0, &job.cancel)?
                .media
                .into_first()
                .ok_or_else(|| Error::new("emptyImage").with("path", &file))?;
            let app = core.app().clone();
            let tick = |index: u32, count: u32, step: u32, steps: u32, preview: Option<&[u8]>| {
                emit_preview(&app, index, count, step, steps, preview);
            };
            let painted = core.ai.refine(&image, &notes, &job.cancel, &tick)?;
            let entry = keep_remade(&core, notes, &file, painted, history::GeneratedKind::Refine)?;
            with_notice(&entry, "")
        }
    }))
}

fn emit_preview(
    app: &tauri::AppHandle,
    index: u32,
    count: u32,
    step: u32,
    steps: u32,
    preview: Option<&[u8]>,
) {
    let image = preview
        .filter(|bytes| bytes.len() <= 1_500_000)
        .map(|bytes| STANDARD.encode(bytes));
    let _ = app.emit(
        "generate:preview",
        json!({ "index": index, "count": count, "step": step, "steps": steps, "image": image }),
    );
}

/// Saves a picture made from the generated `source` and writes it into the
/// history with the request of that picture.
fn keep_remade(
    core: &Core,
    notes: pixelit_ai::upscale::Notes,
    source: &str,
    image: Image,
    kind: history::GeneratedKind,
) -> Result<history::Record> {
    let width = image.width();
    let height = image.height();
    let written = pixelit_ai::upscale::parameters_of(&notes, &image);
    let files = save_generated(core.paths(), &[image], Some(&[written]))?;
    let mut entry = history::record(
        core.paths(),
        history::Record {
            prompt: notes.prompt.clone(),
            negative: notes.negative,
            final_prompt: notes.prompt,
            provider: notes.provider,
            model: notes.model,
            steps: notes.steps,
            cfg: notes.cfg,
            source: source.to_owned(),
            kind,
            width,
            height,
            pictures: files
                .iter()
                .map(|path| history::Picture {
                    file: file_name(path),
                    seed: notes.seed,
                    width,
                    height,
                    ..history::Picture::default()
                })
                .collect(),
            tuning: notes.tuning,
            ..history::Record::default()
        },
    )?;
    let folder = core.paths().generated();
    for picture in &mut entry.pictures {
        picture.file = display(&folder.join(&picture.file));
    }
    changed(core);
    Ok(entry)
}

/// The upscalers the studio can offer right now.
#[tauri::command(async)]
pub fn upscalers_list(core: CoreState<'_>) -> Vec<pixelit_ai::upscale::Upscaler> {
    pixelit_ai::upscale::list(core.ai.net(), core.paths(), &core.ai.settings())
}

pub(super) fn with_notice(entry: &history::Record, notice: &str) -> Result<serde_json::Value> {
    let mut value =
        serde_json::to_value(entry).map_err(|error| Error::new("internal").detail(error))?;
    if !notice.is_empty() {
        value["notice"] = json!(notice);
    }
    Ok(value)
}

// ---------------------------------------------------------------------- video

/// A record with the full paths of its files, as the interface takes it.
pub(super) fn shown(core: &Core, mut entry: history::Record) -> history::Record {
    let folder = core.paths().generated();
    for picture in &mut entry.pictures {
        picture.file = display(&folder.join(&picture.file));
    }
    entry
}

/// The video sources with the tasks, lengths and shapes each one takes.
#[tauri::command(async)]
pub fn video_options(core: CoreState<'_>) -> Vec<SourceChoice> {
    core.ai.video_options()
}

/// What local video still needs: the engine, FFmpeg, a kit of models and
/// the size of their downloads.
#[tauri::command(async)]
pub fn video_setup(core: CoreState<'_>) -> Setup {
    core.ai.video_setup()
}

/// Installs what local video still needs as one job.
#[tauri::command(async)]
pub fn video_prepare(core: CoreState<'_>) -> Result<u64> {
    core.ensure_not_updating()?;
    let title = text(&core.lang(), "native.job.videoSetup", &[]);
    let core = Arc::clone(core.inner());
    Ok(core.engine.jobs.spawn_once("install", &title, Lane::Io, {
        let core = Arc::clone(&core);
        move |job: &JobContext| {
            let mut progress = |done: u64, total: u64, file: &str| job.progress(done, total, file);
            let prepared = core.ai.video_prepare(&mut progress, &job.cancel);
            // A part that arrived before a failure is already in its place.
            let _ = core.app().emit("ai:changed", ());
            prepared?;
            Ok(json!({ "prepared": true }))
        }
    }))
}

/// The lane a clip from this source is made in. A service works on its own
/// computers, so the video card stays free.
pub(super) fn lane(source: VideoSource) -> Lane {
    match source {
        VideoSource::Builtin | VideoSource::Comfy => Lane::Gpu,
        VideoSource::Kling | VideoSource::Luma | VideoSource::Runway => Lane::Io,
    }
}

/// Makes a clip as a job. The result is the history entry with the path of
/// the saved file. With `continues` the clip is the next piece of that one:
/// the pieces are joined, and the result is the joined clip.
#[tauri::command(async)]
pub fn video_start(
    core: CoreState<'_>,
    request: VideoRequest,
    confirmed: bool,
    continues: Option<String>,
) -> Result<u64> {
    core.ensure_not_updating()?;
    if request.prompt.trim().is_empty() {
        return Err(Error::new("emptyPrompt"));
    }
    confirm_cloud(
        &core,
        core.ai.video_leaves_computer(request.source),
        confirmed,
    )?;
    let continues = continues.filter(|file| !file.trim().is_empty());
    let title: String = request.prompt.chars().take(60).collect();
    let core = Arc::clone(core.inner());
    Ok(core
        .engine
        .jobs
        .spawn("video", &title, lane(request.source), {
            let core = Arc::clone(&core);
            move |job: &JobContext| {
                let progress =
                    |done: u32, whole: u32| job.progress(u64::from(done), u64::from(whole), "");
                let entry = match &continues {
                    Some(file) => {
                        let joined = core.ai.video_extend(&request, file, &job.cancel, &progress);
                        // The piece is in the history even when the join failed.
                        let _ = core.app().emit("sequences:changed", ());
                        changed(&core);
                        joined?
                    }
                    None => core.ai.video(&request, None, "", &job.cancel, &progress)?,
                };
                changed(&core);
                with_notice(&shown(&core, entry), "")
            }
        }))
}

/// Cuts the part between two moments out of a clip and keeps it as a new
/// one. An end of zero keeps everything after the start.
#[tauri::command(async)]
pub fn video_trim(
    core: CoreState<'_>,
    file: String,
    start_ms: u64,
    end_ms: u64,
) -> Result<history::Record> {
    core.ensure_not_updating()?;
    let source = Path::new(&file);
    if !source.is_file() {
        return Err(Error::new("notFound").with("path", &file));
    }
    if video::clip_extension(&file).is_none() {
        return Err(Error::new("unsupportedFormat").with("path", &file));
    }
    let target = video::free_file(core.paths(), "mp4")?;
    crate::trim::trim(source, &target, start_ms, end_ms)?;
    let seconds = end_ms.saturating_sub(start_ms).div_ceil(1000) as u32;
    let entry = video::remember_part(core.paths(), &file, &target, seconds)?;
    changed(&core);
    Ok(shown(&core, entry))
}

/// Keeps the frame of a clip the player shows, sent as a PNG in Base64, and
/// returns the file for the editor.
#[tauri::command(async)]
pub fn video_frame(core: CoreState<'_>, file: String, data: String) -> Result<String> {
    let bytes = STANDARD
        .decode(data.trim())
        .map_err(|_| Error::new("badImage"))?;
    let path = video::keep_frame(core.paths(), &file, &bytes)?;
    changed(&core);
    Ok(display(&path))
}

/// Copies one generated file to the place the user chose.
#[tauri::command(async)]
pub fn generated_save_as(core: CoreState<'_>, file: String, target: String) -> Result<()> {
    history::copy_to(core.paths(), &file, Path::new(&target))
}

// ------------------------------------------------------------------ templates

fn templates_changed(core: &Core) {
    let _ = core.app().emit("templates:changed", ());
}

/// The ComfyUI templates of the library, and the file of the old setting.
#[tauri::command(async)]
pub fn templates_list(core: CoreState<'_>) -> Vec<Template> {
    templates::list(core.paths(), &core.ai.settings())
}

/// What a file would be added as, for the user to confirm.
#[tauri::command(async)]
pub fn template_inspect(path: String) -> Result<Draft> {
    templates::inspect(Path::new(&path))
}

#[tauri::command(async)]
pub fn template_import(
    core: CoreState<'_>,
    path: String,
    name: String,
    slots: Vec<Slot>,
) -> Result<Template> {
    let template = templates::import(core.paths(), Path::new(&path), &name, slots)?;
    templates_changed(&core);
    Ok(template)
}

#[tauri::command(async)]
pub fn template_remove(core: CoreState<'_>, id: String) -> Result<bool> {
    let removed = templates::remove(core.paths(), &id)?;
    templates_changed(&core);
    Ok(removed)
}

// --------------------------------------------------------------------- styles

#[tauri::command(async)]
pub fn styles_list(core: CoreState<'_>) -> Vec<Style> {
    styles::list(core.paths())
}

#[tauri::command(async)]
pub fn style_save(core: CoreState<'_>, style: Style) -> Result<Style> {
    styles::save(core.paths(), style)
}

#[tauri::command(async)]
pub fn style_remove(core: CoreState<'_>, id: String) -> Result<bool> {
    styles::remove(core.paths(), &id)
}

#[tauri::command(async)]
pub fn styles_import(core: CoreState<'_>, path: String) -> Result<Vec<Style>> {
    styles::import_file(core.paths(), Path::new(&path))
}

#[tauri::command(async)]
pub fn styles_export(core: CoreState<'_>, path: String, ids: Vec<String>) -> Result<()> {
    styles::export_file(core.paths(), &ids, Path::new(&path))
}

// The wire form of a `parameters` block. The core type stays free of serde.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParametersOut {
    prompt: String,
    negative: String,
    steps: u32,
    cfg: f32,
    seed: u64,
    width: u32,
    height: u32,
    model: String,
}

impl From<Parameters> for ParametersOut {
    fn from(value: Parameters) -> Self {
        Self {
            prompt: value.prompt,
            negative: value.negative,
            steps: value.steps,
            cfg: value.cfg,
            seed: value.seed,
            width: value.width,
            height: value.height,
            model: value.model,
        }
    }
}
