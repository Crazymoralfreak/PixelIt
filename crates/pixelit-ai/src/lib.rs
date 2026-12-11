//! PixelIt AI: downloadable components and models, local models through ONNX
//! Runtime, image generation providers and vision models.
//!
//! Everything optional lives here. Without a single component installed the
//! application works as an ordinary image tool; each AI step reports what is
//! missing instead of failing in an unclear way.

pub mod apps;
pub mod browse;
pub mod catalog;
pub mod checkpoints;
mod comfy_errors;
pub mod config;
pub mod discover;
mod edits;
pub mod faces;
pub mod generate;
pub mod hardware;
pub mod history;
pub mod ideogram;
pub mod install;
pub mod kits;
pub mod llm;
pub mod net;
pub mod onnx;
pub mod outpaint;
pub mod parameters;
mod program;
pub mod progress;
pub mod secrets;
pub mod sequence;
pub mod styles;
pub mod templates;
mod translate;
pub mod upscale;
pub mod video;
pub mod vision;
pub mod web;
pub mod worker;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{PoisonError, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

use pixelit_core::pipeline::{
    AiBackend, AiDetail, AiEdit, AiVideo, Mask, Op, ResizeFilter, Step, VideoFrom,
};
use pixelit_core::{ops, CancelToken, Error, Image, Result};
use pixelit_engine::Paths;

use crate::edits::{Edits, Print, Redraw};

pub use crate::apps::Host;
pub use crate::browse::{ModelHit, SearchSource};
pub use crate::catalog::{Entry, Kind};
pub use crate::checkpoints::{GenerationModel, ModelList, Options};
pub use crate::config::{AiSettings, DeviceChoice, Endpoint, Generation, GenerationProvider};
pub use crate::config::{AppKind, AppOrigin, LocalApps, ModelKind, ModelLibrary};
pub use crate::config::{HistoryView, Lora, Tuning};
pub use crate::discover::Found;
pub use crate::faces::Face;
pub use crate::generate::{GenerateRequest, Outcome, Source};
pub use crate::hardware::{Advice, Hardware};
pub use crate::history::{GeneratedKind, Picture, Record};
pub use crate::install::Status;
pub use crate::llm::{Message, Reply, Role, ToolCall, ToolSpec};
pub use crate::net::Net;
pub use crate::onnx::{Device, Onnx};
pub use crate::outpaint::Expand;
pub use crate::styles::Style;
pub use crate::video::{VideoRequest, VideoSource, VideoTask};
pub use crate::vision::VisionTask;
pub use crate::web::{WebImage, WebSource};

/// What the AI part can do right now, for the interface and the tool list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub runtime: bool,
    pub background: bool,
    pub upscale: bool,
    pub inpaint: bool,
    pub faces: bool,
    pub generation: bool,
    pub vision: bool,
    pub assistant: bool,
    pub pdf: bool,
}

pub struct Ai {
    paths: Paths,
    net: Net,
    hardware: Hardware,
    settings: RwLock<AiSettings>,
    onnx: Onnx,
    edits: Edits,
    /// ComfyUI and Forge processes this section started.
    pub apps_host: apps::Host,
}

/// How long a ComfyUI started for a request may take to answer. A first
/// start prepares its Python environment, which takes minutes.
const WAKE_TIMEOUT: Duration = Duration::from_secs(600);
/// How long ComfyUI is given to tell what is in its queue.
const QUEUE_TIMEOUT: Duration = Duration::from_secs(3);
/// How long an address is given to show that a program listens on it.
const ANSWER_TIMEOUT: Duration = Duration::from_millis(800);

fn remember_comfy_url(settings: &mut config::AiSettings) {
    let app = &settings.apps.comfy;
    if app.home.is_empty() || app.origin == config::AppOrigin::Missing {
        return;
    }
    settings.generation.comfy_url = format!("http://127.0.0.1:{}", app.port);
}

impl Ai {
    /// Loads the settings and looks at the hardware. Starts nothing and
    /// opens no connection.
    pub fn open(paths: Paths) -> Self {
        let settings = AiSettings::load(&paths);
        let hardware = hardware::detect();
        let ai = Self {
            onnx: Onnx::new(paths.clone()),
            edits: Edits::default(),
            net: Net::new(),
            settings: RwLock::new(settings),
            hardware,
            paths,
            apps_host: apps::Host::default(),
        };
        ai.apply_device();
        ai
    }

    fn apply_device(&self) {
        let settings = self.settings();
        let (gpu, gpu_index) = self.hardware.device(&settings);
        self.onnx.set_device(Device {
            gpu,
            gpu_index,
            threads: settings.threads,
        });
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn net(&self) -> &Net {
        &self.net
    }

    pub fn hardware(&self) -> &Hardware {
        &self.hardware
    }

    pub fn onnx(&self) -> &Onnx {
        &self.onnx
    }

    pub fn settings(&self) -> AiSettings {
        self.settings
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Stores new settings and returns them as saved.
    pub fn set_settings(&self, mut settings: AiSettings) -> Result<AiSettings> {
        settings.normalize();
        settings.save(&self.paths)?;
        *self
            .settings
            .write()
            .unwrap_or_else(PoisonError::into_inner) = settings.clone();
        self.apply_device();
        Ok(settings)
    }

    /// Every catalogue entry with its state.
    pub fn components(&self) -> Vec<Status> {
        install::list(&self.paths)
    }

    /// Downloads and installs a catalogue entry with what it needs.
    pub fn install(
        &self,
        id: &str,
        progress: &mut dyn FnMut(u64, u64),
        cancel: &CancelToken,
    ) -> Result<()> {
        install::install(&self.net, &self.paths, id, progress, cancel)
    }

    /// Removes a catalogue entry; the worker is stopped first so no file is
    /// in use.
    pub fn remove(&self, id: &str) -> Result<()> {
        self.onnx.stop();
        install::remove(&self.paths, id)
    }

    fn save_apps(&self, apps: config::LocalApps) -> Result<AiSettings> {
        let mut settings = self.settings();
        settings.apps = apps;
        self.set_settings(settings)
    }

    /// Points a card at a folder the user chose and reads the models already there.
    pub fn set_app_home(&self, kind: config::AppKind, home: String) -> Result<AiSettings> {
        let mut settings = self.settings();
        {
            let app = settings.apps.of_mut(kind);
            home.trim().clone_into(&mut app.home);
            app.origin = if app.home.is_empty() {
                config::AppOrigin::Missing
            } else {
                config::AppOrigin::Folder
            };
            app.release.clear();
            app.bytes = 0;
        }
        apps::link_folder(&mut settings.apps);
        remember_comfy_url(&mut settings);
        self.set_settings(settings)
    }

    /// Uses the Stability Matrix package for this program, when one was found.
    pub fn use_stability(&self, kind: config::AppKind) -> Result<AiSettings> {
        let offer = apps::detect_stability().ok_or_else(|| Error::new("notFound"))?;
        let home = match kind {
            config::AppKind::Comfy => offer.comfy,
            config::AppKind::Forge => offer.forge,
        };
        if home.is_empty() {
            return Err(Error::new("notFound"));
        }
        let mut settings = self.settings();
        {
            let app = settings.apps.of_mut(kind);
            app.home = home;
            app.origin = config::AppOrigin::StabilityMatrix;
            app.release.clear();
            app.bytes = 0;
        }
        apps::link_folder(&mut settings.apps);
        remember_comfy_url(&mut settings);
        self.set_settings(settings)
    }

    /// Reads model folders and the last port from a folder that was already chosen.
    pub fn link_saved_apps(&self) -> bool {
        let mut settings = self.settings();
        if !apps::link_folder(&mut settings.apps) {
            return false;
        }
        remember_comfy_url(&mut settings);
        self.set_settings(settings).is_ok()
    }

    /// Copies the model folders Stability Matrix already uses.
    pub fn fill_model_folders(&self) -> Result<AiSettings> {
        let offer = apps::detect_stability().ok_or_else(|| Error::new("notFound"))?;
        let mut apps = self.settings().apps;
        apps.models = offer.models;
        self.save_apps(apps)
    }

    /// Whether the ComfyUI at `base` works on a request or holds one in its
    /// queue. A ComfyUI that does not answer is not busy.
    fn comfy_busy(&self, base: &str) -> bool {
        let url = format!("{}/queue", base.trim_end_matches('/'));
        self.net
            .get_json(&url, None, Some(QUEUE_TIMEOUT))
            .is_ok_and(|queue| {
                ["queue_running", "queue_pending"].iter().any(|key| {
                    queue[*key]
                        .as_array()
                        .is_some_and(|waiting| !waiting.is_empty())
                })
            })
    }

    /// Whether the ComfyUI this program started reads a list of model
    /// folders that is no longer the one of the library, and is free to be
    /// started again.
    fn comfy_outdated(&self, settings: &AiSettings) -> bool {
        self.apps_host.owns(AppKind::Comfy)
            && apps::comfy_paths_stale(&self.paths, &settings.apps.models)
            && !self.comfy_busy(&settings.generation.comfy_url)
    }

    /// Starts the ComfyUI this program started again when the model folders
    /// changed since its start, so it reads the new ones. A ComfyUI that is
    /// busy with a request is left to finish it.
    pub fn refresh_comfy(&self) {
        let settings = self.settings();
        if self.comfy_outdated(&settings) && self.apps_host.stop(AppKind::Comfy).is_ok() {
            let _ = apps::start(
                &self.apps_host,
                &self.net,
                &self.paths,
                &settings.apps,
                AppKind::Comfy,
            );
        }
    }

    /// Makes the ComfyUI of this computer ready for a request. An installed
    /// one that does not run is started, one started here whose model
    /// folders changed is started again, and the answer is waited for. A
    /// ComfyUI on another computer, at another address or without a program
    /// here is left to the request itself.
    pub fn wake_comfy(&self, cancel: &CancelToken) -> Result<()> {
        let settings = self.settings();
        let base = settings.generation.comfy_url.as_str();
        let app = settings.apps.of(AppKind::Comfy);
        let managed = discover::local_port(base) == Some(app.port)
            && !app.home.is_empty()
            && app.origin != AppOrigin::Missing
            && apps::program_found(AppKind::Comfy, Path::new(&app.home));
        if !managed {
            return Ok(());
        }
        let answers = || self.net.get(base, None, Some(ANSWER_TIMEOUT)).is_ok();
        if self.comfy_outdated(&settings) {
            self.apps_host.stop(AppKind::Comfy)?;
        }
        if !self.apps_host.owns(AppKind::Comfy) {
            if answers() {
                // Started by the user: it serves the address as it is.
                return Ok(());
            }
            apps::start(
                &self.apps_host,
                &self.net,
                &self.paths,
                &settings.apps,
                AppKind::Comfy,
            )?;
        }
        let started = Instant::now();
        while !answers() {
            cancel.check()?;
            if !self.apps_host.owns(AppKind::Comfy) || started.elapsed() > WAKE_TIMEOUT {
                return Err(Error::new("appLaunchFailed"));
            }
            thread::sleep(Duration::from_secs(1));
        }
        Ok(())
    }

    /// Wakes the program a clip from this source is made by.
    fn wake(&self, source: VideoSource, cancel: &CancelToken) -> Result<()> {
        match source {
            VideoSource::Comfy => self.wake_comfy(cancel),
            VideoSource::Builtin | VideoSource::Kling | VideoSource::Luma | VideoSource::Runway => {
                Ok(())
            }
        }
    }

    /// Writes the folders a kit is about to be downloaded into into the
    /// library, when the user chose a folder for kits. Returns the settings
    /// the download works with.
    fn enlist_kit(&self, id: &str) -> Result<AiSettings> {
        let mut settings = self.settings();
        let folders = kits::unlisted(&self.paths, &settings.apps, id)?;
        if folders.is_empty() {
            return Ok(settings);
        }
        for (_, folder) in &folders {
            fs::create_dir_all(folder)?;
        }
        kits::enlist(&mut settings.apps, &folders);
        self.set_settings(settings)
    }

    /// Downloads the files of a kit that are missing and puts its templates
    /// into the library. A ComfyUI started here is started again when the
    /// kit brought it a new folder.
    pub fn kit_install(
        &self,
        id: &str,
        progress: &mut dyn FnMut(u64, u64, &str),
        cancel: &CancelToken,
    ) -> Result<kits::KitState> {
        let settings = self.enlist_kit(id)?;
        let installed =
            kits::install(&self.net, &self.paths, &settings.apps, id, progress, cancel)?;
        if !installed.engine {
            self.refresh_comfy();
        }
        Ok(installed)
    }

    /// Frees the memory of the loaded models.
    pub fn release(&self) {
        self.apps_host.stop_all();
        self.onnx.stop();
    }

    /// Folder of the installed PDFium, for the PDF decoder.
    pub fn pdfium_folder(&self) -> Option<PathBuf> {
        install::main_path(&self.paths, catalog::PDFIUM)
            .ok()
            .and_then(|library| library.parent().map(PathBuf::from))
    }

    pub fn capabilities(&self) -> Capabilities {
        let settings = self.settings();
        let runtime = install::is_installed(&self.paths, catalog::RUNTIME);
        let has = |kind: Kind| runtime && !install::installed_of(&self.paths, kind).is_empty();
        let generation = match settings.generation.provider {
            GenerationProvider::None => false,
            GenerationProvider::Comfy | GenerationProvider::Forge => true,
            GenerationProvider::SdCpp => {
                !install::installed_of(&self.paths, Kind::Generator).is_empty()
                    && !settings.generation.sdcpp_model.is_empty()
            }
            GenerationProvider::Cloud => settings.allow_cloud && settings.generation.cloud.is_set(),
            GenerationProvider::Ideogram => {
                settings.allow_cloud
                    && net::host_of(ideogram::base(&settings))
                        .is_some_and(|host| secrets::has(&host))
            }
        };
        Capabilities {
            runtime,
            background: has(Kind::Background),
            upscale: has(Kind::Upscale),
            inpaint: has(Kind::Inpaint),
            faces: has(Kind::Faces) && has(Kind::Detector),
            generation,
            vision: settings.vision.is_set(),
            assistant: settings.assistant.is_set(),
            pdf: install::is_installed(&self.paths, catalog::PDFIUM),
        }
    }

    /// The model a task uses: the requested one, the default of the settings
    /// or the first installed.
    pub fn model_for(&self, kind: Kind, requested: &str) -> Result<&'static Entry> {
        let settings = self.settings();
        let default = match kind {
            Kind::Background => settings.models.background.as_str(),
            Kind::Upscale => settings.models.upscale.as_str(),
            Kind::Inpaint => settings.models.inpaint.as_str(),
            Kind::Faces => settings.models.faces.as_str(),
            Kind::Runtime
            | Kind::Pdf
            | Kind::Generator
            | Kind::Detector
            | Kind::Translate
            | Kind::Media => "",
        };
        let installed = install::installed_of(&self.paths, kind);
        let requested = requested.trim();
        if !requested.is_empty() {
            return installed
                .iter()
                .find(|entry| entry.id == requested)
                .copied()
                .ok_or_else(|| Error::new("modelMissing").with("model", requested));
        }
        installed
            .iter()
            .find(|entry| entry.id == default)
            .or(installed.first())
            .copied()
            .ok_or_else(|| {
                Error::new("modelMissing").with("model", format!("{kind:?}").to_lowercase())
            })
    }

    /// Generates pictures with the provider of the settings.
    pub fn generate(
        &self,
        request: &GenerateRequest,
        source: Option<&Source<'_>>,
        cancel: &CancelToken,
        tick: &generate::Tick<'_>,
    ) -> Result<Outcome> {
        generate::generate(
            &self.net,
            &self.paths,
            &self.settings(),
            request,
            source,
            cancel,
            tick,
        )
    }

    /// Rewrites a prompt into a detailed English prompt with the assistant model.
    pub fn improve_prompt(&self, text: &str) -> Result<String> {
        let settings = self.settings();
        if !settings.assistant.is_set() {
            return Err(Error::new("providerNotSet"));
        }
        let reply = llm::chat(
            &self.net,
            &settings,
            &settings.assistant,
            &[
                Message::new(
                    Role::System,
                    "Rewrite the user's image prompt into one detailed English prompt. Keep the subject. Return only the prompt, with no quotes and no explanation.",
                ),
                Message::new(Role::User, text.trim()),
            ],
            &[],
        )?;
        let text = reply.content.trim();
        if text.is_empty() {
            return Err(Error::new("generationFailed").detail("empty reply"));
        }
        Ok(text.to_owned())
    }

    /// Translates a prompt into English. A local model does it on this computer;
    /// otherwise the assistant does, and returns only the translation.
    pub fn translate_prompt(&self, text: &str, local: bool) -> Result<String> {
        let trimmed = text.trim();
        if trimmed.is_empty() || translate::plain_english(trimmed) {
            return Ok(trimmed.to_owned());
        }
        if local {
            return self.onnx.translate(trimmed);
        }
        let settings = self.settings();
        if !settings.assistant.is_set() {
            return Err(Error::new("providerNotSet"));
        }
        let reply = llm::chat(
            &self.net,
            &settings,
            &settings.assistant,
            &[
                Message::new(
                    Role::System,
                    "Translate the user's text into English. Return only the translation, with no quotes and no explanation.",
                ),
                Message::new(Role::User, trimmed),
            ],
            &[],
        )?;
        let text = reply.content.trim();
        if text.is_empty() {
            return Err(Error::new("generationFailed").detail("empty reply"));
        }
        Ok(text.to_owned())
    }

    /// Whether any enabled step would ask a generator that is outside this computer.
    pub fn steps_leave_computer(&self, steps: &[Step]) -> bool {
        let settings = self.settings();
        // A step names its own generator or leaves it to the settings.
        let leaves = |provider: &str| {
            let provider = match GenerationProvider::parse(provider) {
                GenerationProvider::None => settings.generation.provider,
                other => other,
            };
            generate::leaves_with(&settings, provider)
        };
        steps
            .iter()
            .filter(|step| step.enabled)
            .any(|step| match &step.op {
                Op::AiEdit(spec) if !spec.prompt.trim().is_empty() => leaves(&spec.provider),
                Op::AiDetail(spec) => leaves(&spec.provider),
                Op::Inpaint(spec) if !spec.prompt.trim().is_empty() => {
                    generate::leaves_computer(&settings)
                }
                Op::AiEdit(_)
                | Op::Inpaint(_)
                | Op::Resize(_)
                | Op::Crop(_)
                | Op::Rotate(_)
                | Op::Flip(_)
                | Op::Adjust(_)
                | Op::Filter(_)
                | Op::Watermark(_)
                | Op::Annotate(_)
                | Op::RemoveBackground(_)
                | Op::Upscale(_)
                | Op::RestoreFaces(_)
                // A clip is asked about on its own, see `clips_leave_computer`.
                | Op::AiVideo(_) => false,
            })
    }

    /// The request a clip step stands for. The picture comes from the run.
    fn clip_request(&self, spec: &AiVideo) -> Result<VideoRequest> {
        let settings = self.settings();
        let task = match spec.task {
            VideoFrom::Image => VideoTask::Image,
            VideoFrom::Text => VideoTask::Text,
        };
        let source = video::pick(&video::options(&self.paths, &settings), task, &spec.source)?;
        Ok(VideoRequest {
            task,
            source,
            prompt: spec.prompt.trim().to_owned(),
            duration: spec.duration,
            aspect: spec.aspect.trim().to_owned(),
            resolution: spec.resolution.trim().to_owned(),
            template: spec.template.trim().to_owned(),
            ..VideoRequest::default()
        })
    }

    /// Whether a clip step of a real run would send its picture or its
    /// prompt off this computer. A step with nowhere to go sends nothing.
    pub fn clips_leave_computer(&self, steps: &[Step]) -> bool {
        let settings = self.settings();
        steps
            .iter()
            .filter(|step| step.enabled)
            .filter_map(|step| step.op.clip())
            .filter_map(|spec| self.clip_request(spec).ok())
            .any(|request| video::leaves(&settings, request.source))
    }

    /// The video sources with the tasks each one has.
    pub fn video_options(&self) -> Vec<video::SourceChoice> {
        video::options(&self.paths, &self.settings())
    }

    /// What local video still needs on this computer.
    pub fn video_setup(&self) -> video::setup::Setup {
        video::setup::plan(&self.paths, &self.settings(), self.hardware())
    }

    /// Installs the engine, FFmpeg and the lightest kit of models, whatever
    /// of them is missing.
    pub fn video_prepare(
        &self,
        progress: &mut dyn FnMut(u64, u64, &str),
        cancel: &CancelToken,
    ) -> Result<()> {
        let kit = self.video_setup().kit;
        let settings = if kit.is_empty() {
            self.settings()
        } else {
            self.enlist_kit(&kit)?
        };
        video::setup::run(
            &self.net,
            &self.paths,
            &settings,
            self.hardware(),
            progress,
            cancel,
        )
    }

    /// Whether a clip from this source is made off this computer.
    pub fn video_leaves_computer(&self, source: VideoSource) -> bool {
        video::leaves(&self.settings(), source)
    }

    /// Makes a clip, keeps it with the generated files and writes it into
    /// the history. `picture` stands for the file of the request when a
    /// step brings the picture itself; `origin` is the file it came from.
    pub fn video(
        &self,
        request: &VideoRequest,
        picture: Option<&Image>,
        origin: &str,
        cancel: &CancelToken,
        progress: &video::Progress<'_>,
    ) -> Result<Record> {
        self.wake(request.source, cancel)?;
        let made = video::make(
            &self.net,
            &self.paths,
            &self.settings(),
            request,
            picture,
            cancel,
            progress,
        )?;
        video::remember(&self.paths, request, &made, origin)
    }

    /// Takes the frame a continuation of a clip starts from.
    pub fn video_continuation(
        &self,
        file: &str,
        cancel: &CancelToken,
    ) -> Result<sequence::Continuation> {
        sequence::continuation(&self.paths, file, cancel)
    }

    /// Makes the next piece of the clip `continues` and joins the pieces
    /// into a new clip. The result is the joined clip.
    pub fn video_extend(
        &self,
        request: &VideoRequest,
        continues: &str,
        cancel: &CancelToken,
        progress: &video::Progress<'_>,
    ) -> Result<Record> {
        self.wake(request.source, cancel)?;
        sequence::extend(
            &self.net,
            &self.paths,
            &self.settings(),
            request,
            continues,
            cancel,
            progress,
        )
    }

    /// Makes a piece of a storyboard again.
    pub fn sequence_regenerate(
        &self,
        remake: &sequence::Remake,
        cancel: &CancelToken,
        progress: &video::Progress<'_>,
    ) -> Result<sequence::Sequence> {
        if let Ok(source) = sequence::source_of(&self.paths, remake) {
            self.wake(source, cancel)?;
        }
        sequence::regenerate(
            &self.net,
            &self.paths,
            &self.settings(),
            remake,
            cancel,
            progress,
        )
    }

    /// What is in place for making clips better.
    pub fn enhance_choice(&self) -> video::enhance::EnhanceChoice {
        video::enhance::choice(&self.paths, &self.settings())
    }

    /// Whether making this clip better sends it off this computer.
    pub fn enhance_leaves_computer(&self, request: &video::enhance::EnhanceRequest) -> bool {
        video::enhance::leaves(&self.settings(), request)
    }

    /// Makes a clip sharper, smoother or both and writes the new clip into
    /// the history.
    pub fn video_enhance(
        &self,
        request: &video::enhance::EnhanceRequest,
        cancel: &CancelToken,
        progress: &video::Progress<'_>,
    ) -> Result<Record> {
        if request.way == video::enhance::Way::Comfy {
            self.wake_comfy(cancel)?;
        }
        video::enhance::run(
            &self.onnx,
            &self.net,
            &self.paths,
            &self.settings(),
            request,
            cancel,
            progress,
        )
    }

    /// Asks the vision model about a picture.
    pub fn vision(&self, image: &Image, task: VisionTask, language: &str) -> Result<String> {
        vision::ask(&self.net, &self.settings(), image, task, language)
    }

    /// Sends a conversation to the assistant model.
    pub fn chat(&self, messages: &[Message], tools: &[ToolSpec]) -> Result<Reply> {
        let settings = self.settings();
        llm::chat(&self.net, &settings, &settings.assistant, messages, tools)
    }

    /// Looks for AI servers on this computer.
    pub fn discover(&self) -> Vec<Found> {
        discover::local_servers(&self.net, &self.settings())
    }

    /// Enlarges with the upscaler from the settings, and paints detail when
    /// that is switched on and a local generator can do it.
    pub fn enlarge(
        &self,
        image: &Image,
        factor: u32,
        notes: &upscale::Notes,
        index: u32,
        count: u32,
        cancel: &CancelToken,
        tick: &generate::Tick<'_>,
    ) -> Result<upscale::Enlarged> {
        let settings = self.settings();
        upscale::enlarge(
            &self.onnx,
            &self.net,
            &self.paths,
            &settings,
            image,
            factor,
            notes,
            index,
            count,
            cancel,
            tick,
        )
    }

    /// Paints detail into a picture at its own size with the generator of the
    /// settings.
    pub fn refine(
        &self,
        image: &Image,
        notes: &upscale::Notes,
        cancel: &CancelToken,
        tick: &generate::Tick<'_>,
    ) -> Result<Image> {
        upscale::refine(
            &self.net,
            &self.paths,
            &self.settings(),
            image,
            notes,
            cancel,
            tick,
        )
    }

    /// Finds the faces of a picture.
    pub fn detect_faces(&self, image: &Image, cancel: &CancelToken) -> Result<Vec<Face>> {
        if !install::is_installed(&self.paths, catalog::DETECTOR) {
            return Err(Error::new("modelMissing").with("model", catalog::DETECTOR));
        }
        self.onnx.detect_faces(image, &[], cancel)
    }

    /// Whether repainting with a prompt would send the picture off this computer.
    pub fn generation_leaves_computer(&self) -> bool {
        generate::leaves_computer(&self.settings())
    }

    /// Whether this picture and this step are already in the editor cache,
    /// so applying the step again does not call the generator.
    fn is_cached(&self, image: &Image, step: Redraw<'_>) -> bool {
        Print::of(image, step)
            .ok()
            .and_then(|print| self.edits.find(&print))
            .is_some_and(|generated| serves(step, &generated, image))
    }

    /// Whether every enabled step that would ask a generator already has its
    /// picture cached. `inputs` are the pictures those steps would receive,
    /// in the same order. A prompted inpaint is never cached.
    pub fn generator_steps_cached(&self, inputs: &[&Image], steps: &[Step]) -> bool {
        let needing: Vec<&Step> = steps
            .iter()
            .filter(|step| step.enabled && step.op.uses_generator())
            .collect();
        if needing.len() != inputs.len() {
            return false;
        }
        needing
            .iter()
            .zip(inputs)
            .all(|(step, image)| match &step.op {
                Op::AiEdit(spec) => self.is_cached(image, Redraw::Edit(spec)),
                Op::AiDetail(spec) => self.is_cached(image, Redraw::Detail(spec)),
                Op::Inpaint(_)
                | Op::Resize(_)
                | Op::Crop(_)
                | Op::Rotate(_)
                | Op::Flip(_)
                | Op::Adjust(_)
                | Op::Filter(_)
                | Op::Watermark(_)
                | Op::Annotate(_)
                | Op::RemoveBackground(_)
                | Op::Upscale(_)
                | Op::RestoreFaces(_)
                | Op::AiVideo(_) => false,
            })
    }

    /// Asks the generator to change a picture: inside the mask, or all of
    /// it without one.
    fn redraw(
        &self,
        image: &Image,
        mask: Option<&Mask>,
        request: &GenerateRequest,
        cancel: &CancelToken,
    ) -> Result<Image> {
        let source = Source { image, mask };
        self.generate(request, Some(&source), cancel, &generate::quiet)?
            .images
            .into_iter()
            .next()
            .ok_or_else(|| Error::new("generationFailed"))
    }

    /// Repaints the masked area following a prompt, keeping everything
    /// outside the mask untouched.
    fn repaint(
        &self,
        image: &Image,
        mask: &Mask,
        prompt: &str,
        cancel: &CancelToken,
    ) -> Result<Image> {
        let request = GenerateRequest {
            prompt: prompt.to_owned(),
            strength: 0.85,
            ..GenerateRequest::default()
        };
        let generated = self.redraw(image, Some(mask), &request, cancel)?;
        place(image, &generated, Some(mask))
    }

    /// Runs an "AI edit" or an "AI detail" step: inside the mask, or over
    /// the whole picture without one.
    fn redrawn(
        &self,
        image: &Image,
        mask: Option<&Mask>,
        step: Redraw<'_>,
        preview: bool,
        cancel: &CancelToken,
    ) -> Result<Image> {
        // The real run repeats what the editor has shown: a generator gives
        // another picture every time it is asked.
        let print = Print::of(image, step)?;
        if let Some(generated) = self
            .edits
            .find(&print)
            .filter(|generated| serves(step, generated, image))
        {
            return place(image, &generated, mask);
        }
        let side = image.width().max(image.height());
        if matches!(step, Redraw::Detail(_)) && side > upscale::REFINE_SIDE {
            return Err(Error::new("refineTooLarge")
                .with("side", side)
                .with("limit", upscale::REFINE_SIDE));
        }
        let generated = self.redraw(image, mask, &request_of(step), cancel)?;
        let result = place(image, &generated, mask)?;
        if preview {
            self.edits.remember(print, generated);
        }
        Ok(result)
    }
}

/// What a detail pass sends when the step names nothing. A generator reads a
/// prompt as a description of the picture, so these words ask for detail
/// rather than giving an order. The editor shows the same words.
const DETAIL_PROMPT: &str = "highly detailed, sharp focus, intricate details";

/// What a step asks the generator for. What an edit leaves empty is taken
/// from the settings. An empty detail prompt takes `DETAIL_PROMPT`.
fn request_of(step: Redraw<'_>) -> GenerateRequest {
    let strength = |strength: f32| (strength / 100.0).clamp(0.05, 1.0);
    match step {
        Redraw::Edit(spec) => GenerateRequest {
            prompt: spec.prompt.trim().to_owned(),
            strength: strength(spec.strength),
            seed: Some(u64::from(spec.variant)),
            provider: GenerationProvider::parse(&spec.provider),
            model: spec.model.clone(),
            template: spec.template.trim().to_owned(),
            references: spec.references.clone(),
            ..GenerateRequest::default()
        },
        Redraw::Detail(spec) => GenerateRequest {
            prompt: {
                let prompt = spec.prompt.trim();
                if prompt.is_empty() {
                    DETAIL_PROMPT
                } else {
                    prompt
                }
                .to_owned()
            },
            negative: spec.negative.trim().to_owned(),
            steps: spec.steps,
            cfg: spec.cfg,
            tuning: spec.tuning.clone(),
            strength: strength(spec.strength),
            seed: Some(u64::from(spec.variant)),
            provider: GenerationProvider::parse(&spec.provider),
            model: spec.model.clone(),
            template: spec.template.trim().to_owned(),
            references: spec.references.clone(),
            ..GenerateRequest::default()
        },
    }
}

/// Whether a picture the generator drew for the editor may stand for the
/// same step on `image`. Both an edit and a detail pass are stretched over
/// the full file, so saving writes what the editor has shown. A generator
/// gives another picture every time it is asked, and that second picture was
/// leaving the original file on disk.
fn serves(step: Redraw<'_>, _generated: &Image, _image: &Image) -> bool {
    match step {
        Redraw::Edit(_) | Redraw::Detail(_) => true,
    }
}

/// The mask at `width` by `height`. A mask that already has that size is copied.
fn fit_mask(mask: Option<&Mask>, width: u32, height: u32) -> Option<Mask> {
    let mask = mask?;
    if mask.width == width && mask.height == height {
        return Some(mask.clone());
    }
    let mut data = vec![0u8; (width as usize).saturating_mul(height as usize)];
    let covers = mask.width as usize * mask.height as usize;
    if mask.width == 0 || mask.height == 0 || width == 0 || height == 0 || mask.data.len() < covers
    {
        return Some(Mask {
            width,
            height,
            data,
        });
    }
    for y in 0..height {
        let src_y = (u64::from(y) * u64::from(mask.height) / u64::from(height)) as usize;
        let src_row = src_y * mask.width as usize;
        let dst_row = y as usize * width as usize;
        for x in 0..width {
            let src_x = (u64::from(x) * u64::from(mask.width) / u64::from(width)) as usize;
            data[dst_row + x as usize] = mask.data[src_row + src_x];
        }
    }
    Some(Mask {
        width,
        height,
        data,
    })
}

/// Puts a generated picture over the original: inside the mask, or over all
/// of it without one. The size, the transparency and the depth stay those of
/// the original.
pub fn place(image: &Image, generated: &Image, mask: Option<&Mask>) -> Result<Image> {
    let generated = ops::resize::resize_to(
        generated,
        image.width(),
        image.height(),
        ResizeFilter::Lanczos3,
        false,
        None,
    )?
    .to_rgba8();
    let mut rgba = image.to_rgba8();
    match mask {
        Some(mask) => {
            for ((pixel, new), cover) in rgba
                .chunks_exact_mut(4)
                .zip(generated.chunks_exact(4))
                .zip(&mask.data)
            {
                let cover = u32::from(*cover);
                for channel in 0..3 {
                    pixel[channel] = ((u32::from(pixel[channel]) * (255 - cover)
                        + u32::from(new[channel]) * cover
                        + 127)
                        / 255) as u8;
                }
            }
        }
        None => {
            for (pixel, new) in rgba.chunks_exact_mut(4).zip(generated.chunks_exact(4)) {
                pixel[..3].copy_from_slice(&new[..3]);
            }
        }
    }
    let mut result = Image::from_rgba8(image.width(), image.height(), rgba)?;
    result.set_has_alpha(image.has_alpha());
    Ok(result.into_depth(image.depth()))
}

impl AiBackend for Ai {
    fn remove_background(&self, image: &Image, model: &str, cancel: &CancelToken) -> Result<Image> {
        let entry = self.model_for(Kind::Background, model)?;
        self.onnx.remove_background(image, entry, cancel)
    }

    fn upscale(
        &self,
        image: &Image,
        model: &str,
        factor: u32,
        cancel: &CancelToken,
    ) -> Result<Image> {
        let entry = self.model_for(Kind::Upscale, model)?;
        self.onnx.upscale(image, entry, factor.clamp(2, 4), cancel)
    }

    fn restore_faces(
        &self,
        image: &Image,
        model: &str,
        strength: f32,
        cancel: &CancelToken,
    ) -> Result<Image> {
        let entry = self.model_for(Kind::Faces, model)?;
        if !install::is_installed(&self.paths, catalog::DETECTOR) {
            return Err(Error::new("modelMissing").with("model", catalog::DETECTOR));
        }
        self.onnx.restore_faces(image, entry, strength, cancel)
    }

    fn inpaint(
        &self,
        image: &Image,
        mask: &Mask,
        model: &str,
        prompt: &str,
        cancel: &CancelToken,
    ) -> Result<Image> {
        if prompt.trim().is_empty() {
            let entry = self.model_for(Kind::Inpaint, model)?;
            self.onnx.inpaint(image, mask, entry, cancel)
        } else {
            self.repaint(image, mask, prompt.trim(), cancel)
        }
    }

    fn edit(
        &self,
        image: &Image,
        mask: Option<&Mask>,
        spec: &AiEdit,
        preview: bool,
        cancel: &CancelToken,
    ) -> Result<Image> {
        self.redrawn(image, mask, Redraw::Edit(spec), preview, cancel)
    }

    fn detail(
        &self,
        image: &Image,
        mask: Option<&Mask>,
        spec: &AiDetail,
        preview: bool,
        cancel: &CancelToken,
    ) -> Result<Image> {
        if spec.enlarge_factor() == 0 {
            return self.redrawn(image, mask, Redraw::Detail(spec), preview, cancel);
        }
        self.detail_scaled(image, mask, spec, preview, cancel)
    }

    fn video(
        &self,
        image: &Image,
        source: &Path,
        spec: &AiVideo,
        cancel: &CancelToken,
    ) -> Result<()> {
        let request = self.clip_request(spec)?;
        let picture = (request.task == VideoTask::Image).then_some(image);
        let origin = source.display().to_string();
        Ai::video(self, &request, picture, &origin, cancel, &video::quiet)?;
        Ok(())
    }
}

impl Ai {
    /// Runs the step's upscaler, then the generator when the step asks for it.
    /// ×1 keeps the size. A picture the editor has already shown is fitted to
    /// the result size and the generator is not asked again.
    fn detail_scaled(
        &self,
        image: &Image,
        mask: Option<&Mask>,
        spec: &AiDetail,
        preview: bool,
        cancel: &CancelToken,
    ) -> Result<Image> {
        let factor = spec.enlarge_factor();
        let step = Redraw::Detail(spec);
        let print = Print::of(image, step)?;
        let width = image.width().saturating_mul(factor);
        let height = image.height().saturating_mul(factor);
        if let Some(generated) = self
            .edits
            .find(&print)
            .filter(|generated| serves(step, generated, image))
        {
            return place_at(image, &generated, mask, width, height);
        }
        let upscaler = spec.upscaler.trim();
        let result = if spec.refine {
            let side = image.width().max(image.height());
            if side > upscale::REFINE_SIDE {
                return Err(Error::new("refineTooLarge")
                    .with("side", side)
                    .with("limit", upscale::REFINE_SIDE));
            }
            // A generator pass at four times the size is too large, so ×4 is
            // painted at ×2 and enlarged once more. A picture that cannot grow
            // and still be painted is detailed first, then enlarged.
            if factor == 1 {
                let improved = self.enlarge_by(image, upscaler, 1, cancel)?;
                self.paint_detail(&improved, mask, spec, cancel)?
            } else if side.saturating_mul(2) <= upscale::REFINE_SIDE {
                let enlarged = self.enlarge_by(image, upscaler, 2, cancel)?;
                let painted = self.paint_detail(&enlarged, mask, spec, cancel)?;
                if factor == 4 {
                    self.enlarge_by(&painted, upscaler, 2, cancel)?
                } else {
                    painted
                }
            } else {
                let painted = self.paint_detail(image, mask, spec, cancel)?;
                self.enlarge_by(&painted, upscaler, factor, cancel)?
            }
        } else {
            // The size limit belongs to the generator. The model can run on a
            // larger picture and fit it back.
            self.enlarge_by(image, upscaler, factor, cancel)?
        };
        if preview {
            self.edits.remember(print, result.clone());
        }
        Ok(result)
    }

    /// One enlargement by the named upscaler. An empty name is Real-ESRGAN.
    fn enlarge_by(
        &self,
        image: &Image,
        upscaler: &str,
        factor: u32,
        cancel: &CancelToken,
    ) -> Result<Image> {
        upscale::scale(
            &self.onnx,
            &self.net,
            &self.settings(),
            image,
            upscaler,
            factor,
            cancel,
        )
    }

    /// The detail pass on `image`. `mask` may still have the size of the
    /// picture from before an enlargement.
    fn paint_detail(
        &self,
        image: &Image,
        mask: Option<&Mask>,
        spec: &AiDetail,
        cancel: &CancelToken,
    ) -> Result<Image> {
        let fitted = fit_mask(mask, image.width(), image.height());
        let generated = self.redraw(
            image,
            fitted.as_ref(),
            &request_of(Redraw::Detail(spec)),
            cancel,
        )?;
        place(image, &generated, fitted.as_ref())
    }
}

/// Puts `generated` over `image` resized to `width` by `height`.
fn place_at(
    image: &Image,
    generated: &Image,
    mask: Option<&Mask>,
    width: u32,
    height: u32,
) -> Result<Image> {
    let base = if image.width() == width && image.height() == height {
        image.clone()
    } else {
        ops::resize::resize_to(image, width, height, ResizeFilter::Lanczos3, false, None)?
    };
    let fitted = fit_mask(mask, width, height);
    place(&base, generated, fitted.as_ref())
}

#[cfg(test)]
mod tests {
    use pixelit_core::{Color, Depth};

    use super::*;

    fn ai() -> (tempfile::TempDir, Ai) {
        let folder = tempfile::tempdir().unwrap();
        let ai = Ai::open(Paths::at(folder.path()));
        (folder, ai)
    }

    #[test]
    fn nothing_is_available_at_first() {
        let (_folder, ai) = ai();
        assert_eq!(ai.capabilities(), Capabilities::default());
        assert!(ai.components().iter().all(|status| !status.installed));
        assert!(ai.pdfium_folder().is_none());
        assert!(!ai.generation_leaves_computer());
    }

    #[test]
    fn steps_report_the_missing_model() {
        let (_folder, ai) = ai();
        let image = Image::new(16, 16, Depth::Eight, Color::WHITE).unwrap();
        let cancel = CancelToken::new();
        let error = ai.remove_background(&image, "", &cancel).unwrap_err();
        assert_eq!(error.code, "modelMissing");
        assert_eq!(error.params["model"], "background");
        let named = ai
            .upscale(&image, "realesrgan-x4plus", 2, &cancel)
            .unwrap_err();
        assert_eq!(named.params["model"], "realesrgan-x4plus");
        let mask = Mask {
            width: 16,
            height: 16,
            data: vec![255; 256],
        };
        let repaint = ai.inpaint(&image, &mask, "", "a cat", &cancel).unwrap_err();
        assert_eq!(repaint.code, "providerNotSet");
        let spec = AiEdit {
            prompt: String::from("make it night"),
            ..AiEdit::default()
        };
        let edit = ai.edit(&image, None, &spec, true, &cancel).unwrap_err();
        assert_eq!(edit.code, "providerNotSet");
        let pass = AiDetail {
            prompt: String::from("a night street"),
            ..AiDetail::default()
        };
        let detail = ai.detail(&image, None, &pass, true, &cancel).unwrap_err();
        assert_eq!(detail.code, "providerNotSet");
    }

    #[test]
    fn a_detail_pass_carries_its_settings_and_refuses_a_huge_picture() {
        let mut pass = AiDetail {
            prompt: String::from(" a night street "),
            negative: String::from(" blur "),
            steps: 30,
            cfg: 5.5,
            variant: 3,
            provider: String::from("forge"),
            ..AiDetail::default()
        };
        pass.tuning.sampler = String::from("dpmpp_2m");
        let request = request_of(Redraw::Detail(&pass));
        assert_eq!(request.prompt, "a night street");
        assert_eq!(request.negative, "blur");
        assert_eq!((request.steps, request.cfg), (30, 5.5));
        assert_eq!(request.tuning.sampler, "dpmpp_2m");
        assert_eq!(request.seed, Some(3));
        assert_eq!(request.provider, GenerationProvider::Forge);
        assert!((request.strength - 0.35).abs() < 1e-6);

        // Nothing written still asks for detail, in the words the editor shows.
        let bare = AiDetail::default();
        assert_eq!(request_of(Redraw::Detail(&bare)).prompt, DETAIL_PROMPT);
        let spaces = AiDetail {
            prompt: String::from("   "),
            ..AiDetail::default()
        };
        assert_eq!(request_of(Redraw::Detail(&spaces)).prompt, DETAIL_PROMPT);

        // An edit leaves all of that to the settings.
        let edit = AiEdit {
            prompt: String::from("make it night"),
            ..AiEdit::default()
        };
        let request = request_of(Redraw::Edit(&edit));
        assert_eq!((request.steps, request.cfg), (0, 0.0));
        assert_eq!(request.negative, "");
        assert_eq!(request.tuning, Tuning::default());

        let (_folder, ai) = ai();
        let cancel = CancelToken::new();
        let huge = Image::new(upscale::REFINE_SIDE + 1, 8, Depth::Eight, Color::WHITE).unwrap();
        let error = ai.detail(&huge, None, &pass, false, &cancel).unwrap_err();
        assert_eq!(error.code, "refineTooLarge");
    }

    #[test]
    fn generated_pictures_are_placed_over_the_original() {
        let image = Image::new(4, 2, Depth::Eight, Color::WHITE).unwrap();
        let generated = Image::new(8, 4, Depth::Eight, Color::rgb(10, 20, 30)).unwrap();
        let whole = place(&image, &generated, None).unwrap();
        assert_eq!((whole.width(), whole.height()), (4, 2));
        assert_eq!(whole.pixel8(3, 1), [10, 20, 30, 255]);

        let mut mask = Mask {
            width: 4,
            height: 2,
            data: vec![0; 8],
        };
        mask.data[0] = 255;
        let part = place(&image, &generated, Some(&mask)).unwrap();
        assert_eq!(part.pixel8(0, 0), [10, 20, 30, 255]);
        assert_eq!(part.pixel8(1, 0), [255, 255, 255, 255]);
    }

    #[test]
    fn a_shown_edit_is_reused_without_the_generator() {
        let (_folder, ai) = ai();
        let image = Image::new(32, 24, Depth::Eight, Color::rgb(40, 80, 120)).unwrap();
        let spec = AiEdit {
            prompt: String::from("make it night"),
            ..AiEdit::default()
        };
        let print = Print::of(&image, Redraw::Edit(&spec)).unwrap();
        let shown = Image::new(32, 24, Depth::Eight, Color::rgb(1, 2, 3)).unwrap();
        ai.edits.remember(print, shown);
        let step = Step::new("edit", Op::AiEdit(spec));
        assert!(ai.generator_steps_cached(&[&image], std::slice::from_ref(&step)));

        let other = Image::new(32, 24, Depth::Eight, Color::rgb(200, 10, 10)).unwrap();
        assert!(!ai.generator_steps_cached(&[&other], &[step]));

        // A change shown on a reduced copy is used for the full file, and so
        // is a detail pass: saving stretches what the editor has shown.
        let full = Image::new(320, 240, Depth::Eight, Color::rgb(40, 80, 120)).unwrap();
        let near = Image::new(33, 25, Depth::Eight, Color::rgb(40, 80, 120)).unwrap();
        let change = AiEdit {
            prompt: String::from("make it night"),
            ..AiEdit::default()
        };
        assert!(ai.is_cached(&full, Redraw::Edit(&change)));
        let detail = AiDetail {
            prompt: String::from("a night street"),
            ..AiDetail::default()
        };
        let pass = Redraw::Detail(&detail);
        assert!(!ai.is_cached(&image, pass));
        let painted = Image::new(16, 12, Depth::Eight, Color::rgb(9, 8, 7)).unwrap();
        ai.edits.remember(Print::of(&image, pass).unwrap(), painted);
        assert!(ai.is_cached(&image, pass));
        assert!(ai.is_cached(&near, pass));
        assert!(ai.is_cached(&full, pass));
        let step = Step::new("detail", Op::AiDetail(detail.clone()));
        assert!(ai.generator_steps_cached(&[&near], std::slice::from_ref(&step)));
        assert!(ai.generator_steps_cached(&[&full], &[step]));

        let cancel = CancelToken::new();
        let saved = ai.detail(&full, None, &detail, false, &cancel).unwrap();
        assert_eq!(saved.pixel8(10, 10), [9, 8, 7, 255]);
        assert_eq!(
            (saved.width(), saved.height()),
            (full.width(), full.height())
        );

        // A chosen upscaler changes the size. The remembered picture is fitted
        // to it, so this does not ask for the upscaler model.
        let mut growing = detail.clone();
        growing.upscaler = String::from("builtin");
        growing.factor = 2;
        let grown = Redraw::Detail(&growing);
        let tile = Image::new(8, 6, Depth::Eight, Color::rgb(4, 5, 6)).unwrap();
        ai.edits.remember(Print::of(&image, grown).unwrap(), tile);
        let larger = ai.detail(&full, None, &growing, false, &cancel).unwrap();
        assert_eq!(
            (larger.width(), larger.height()),
            (full.width() * 2, full.height() * 2)
        );
        assert_eq!(larger.pixel8(10, 10), [4, 5, 6, 255]);

        // ×1 fits the remembered picture back onto the original size and does
        // not ask for the model.
        let mut same = growing.clone();
        same.factor = 1;
        same.refine = false;
        let quiet = Image::new(8, 6, Depth::Eight, Color::rgb(7, 8, 9)).unwrap();
        ai.edits
            .remember(Print::of(&image, Redraw::Detail(&same)).unwrap(), quiet);
        let kept = ai.detail(&full, None, &same, false, &cancel).unwrap();
        assert_eq!((kept.width(), kept.height()), (full.width(), full.height()));
        assert_eq!(kept.pixel8(10, 10), [7, 8, 9, 255]);
        let edited = ai.edit(&full, None, &change, false, &cancel).unwrap();
        assert_eq!(edited.pixel8(10, 10), [1, 2, 3, 255]);

        let prompted = Step::new(
            "fill",
            Op::Inpaint(pixelit_core::pipeline::Inpaint {
                prompt: String::from("a cat"),
                ..pixelit_core::pipeline::Inpaint::default()
            }),
        );
        assert!(!ai.generator_steps_cached(&[&image], &[prompted]));
        assert!(ai.generator_steps_cached(&[], &[]));
    }

    #[test]
    fn settings_are_saved_normalized() {
        let (_folder, ai) = ai();
        let mut settings = ai.settings();
        settings.generation.steps = 1000;
        settings.device = DeviceChoice::Cpu;
        let saved = ai.set_settings(settings).unwrap();
        assert_eq!(saved.generation.steps, 150);
        assert_eq!(AiSettings::load(ai.paths()).device, DeviceChoice::Cpu);
    }
}
