//! ComfyUI and Forge: where they live, how they are started, and how a copy
//! this section installed is updated. A folder the user pointed at is replaced
//! only when they install into it or delete it. A Stability Matrix package is
//! left in place until they do.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use pixelit_core::{CancelToken, Error, Result};
use pixelit_engine::clock::LocalTime;
use pixelit_engine::{environment, Paths};

use crate::browse::{self, ModelHit, SearchPage, SearchQuery, SearchSource};
use crate::config::{
    native_path, AppKind, AppOrigin, LocalApp, LocalApps, ModelKind, ModelLibrary,
};
use crate::net::{self, Net};

/// Largest archive this section will unpack: 16 GiB.
const MAX_UNPACKED: u64 = 16 * 1024 * 1024 * 1024;

const COMFY_REPO: &str = "https://api.github.com/repos/Comfy-Org/ComfyUI/releases/latest";
const FORGE_REPO: &str =
    "https://api.github.com/repos/lllyasviel/stable-diffusion-webui-forge/releases/latest";
/// The Mac program is this catalog's `mac-mps` archive, not the desktop disk image.
const STANDALONE_CATALOG: &str =
    "https://desktop-assets.comfy.org/standalone-environments/latest.json";
const STANDALONE_BASE: &str = "https://desktop-assets.comfy.org/standalone-environments";

struct Pinned {
    release: &'static str,
    url: &'static str,
    bytes: u64,
    sha256: &'static str,
    /// `7z` is unpacked. `tar.gz` is the Mac standalone environment. `dmg` is a disk image.
    extension: &'static str,
    nvidia: bool,
}

const COMFY_WINDOWS: Pinned = Pinned {
    release: "v0.46.0",
    url: "https://github.com/Comfy-Org/ComfyUI/releases/download/v0.46.0/ComfyUI_windows_portable_nvidia.7z",
    bytes: 2_085_169_944,
    sha256: "6a5255c7ec01fdc54bdbd8e4507073cf6acda2fbeea74ae1829a50681af5fac6",
    extension: "7z",
    nvidia: true,
};

// The published disk image is Comfy Desktop: an Electron shell with a bootstrap
// Python and no ComfyUI. The server is the standalone environment, which ships
// `ComfyUI/main.py` beside `standalone-env/bin/python3`. Hash of the file at
// desktop-assets.comfy.org on 2026-11-29.
const COMFY_MAC: Pinned = Pinned {
    release: "v0.42.1-env1",
    url: "https://desktop-assets.comfy.org/standalone-environments/mac-mps/v0.42.1-env1/comfyui-standalone-mac-mps-v0.42.1-env1.tar.gz",
    bytes: 810_109_512,
    sha256: "38c6647f558d739083d4a400ab261b7fbaf548b869f9820acb026b0899cb7ecb",
    extension: "tar.gz",
    nvidia: false,
};

const FORGE_WINDOWS: Pinned = Pinned {
    release: "latest",
    url: "https://github.com/lllyasviel/stable-diffusion-webui-forge/releases/download/latest/webui_forge_cu124_torch24.7z",
    bytes: 1_891_112_892,
    sha256: "04e8ad25f86abbb57b2def57a1f8da7d87284b298e45959e195276ab28a00cb0",
    extension: "7z",
    nvidia: true,
};

/// The archive for this operating system, when one is pinned.
pub fn pinned(kind: AppKind) -> Option<&'static str> {
    archive(kind).map(|pinned| pinned.release)
}

fn archive(kind: AppKind) -> Option<&'static Pinned> {
    let pinned = match (kind, std::env::consts::OS, std::env::consts::ARCH) {
        (AppKind::Comfy, "windows", _) => Some(&COMFY_WINDOWS),
        (AppKind::Comfy, "macos", "aarch64") => Some(&COMFY_MAC),
        (AppKind::Forge, "windows", _) => Some(&FORGE_WINDOWS),
        (AppKind::Comfy | AppKind::Forge, _, _) => None,
    }?;
    (pinned.sha256.len() == 64).then_some(pinned)
}

/// Whether `latest` is a newer dotted release than `installed`.
pub fn release_is_newer(installed: &str, latest: &str) -> bool {
    let installed = numbers(installed);
    let latest = numbers(latest);
    !installed.is_empty() && !latest.is_empty() && latest > installed
}

fn numbers(tag: &str) -> Vec<u64> {
    tag.split(|symbol: char| !symbol.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect()
}

/// A ComfyUI `extra_model_paths` file. Absolute folders are listed as they are.
pub fn comfy_paths_yaml(models: &ModelLibrary) -> String {
    let mut text = String::from("pixelit:\n    base_path: .\n");
    for (key, folders) in [
        ("checkpoints", models.of(ModelKind::Checkpoints)),
        ("loras", models.of(ModelKind::Loras)),
        ("vae", models.of(ModelKind::Vaes)),
        ("embeddings", models.of(ModelKind::Embeddings)),
        ("controlnet", models.of(ModelKind::ControlNet)),
        ("upscale_models", models.of(ModelKind::Upscale)),
        ("text_encoders", models.of(ModelKind::Clips)),
        ("diffusion_models", models.of(ModelKind::Diffusion)),
        ("clip_vision", models.of(ModelKind::ClipVision)),
        ("frame_interpolation", models.of(ModelKind::Interpolation)),
    ] {
        let folders: Vec<&str> = folders
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|folder| !folder.is_empty())
            .collect();
        if folders.is_empty() {
            continue;
        }
        text.push_str("    ");
        text.push_str(key);
        text.push_str(": |\n");
        for folder in folders {
            text.push_str("      ");
            text.push_str(folder);
            text.push('\n');
        }
    }
    text
}

/// The file a ComfyUI started here reads its model folders from.
fn comfy_paths_file(paths: &Paths) -> PathBuf {
    paths.components().join("comfy-paths.yaml")
}

/// Whether the model folders changed since ComfyUI was last started here.
/// It reads them once, at its start.
pub fn comfy_paths_stale(paths: &Paths, models: &ModelLibrary) -> bool {
    fs::read_to_string(comfy_paths_file(paths)).is_ok_and(|text| text != comfy_paths_yaml(models))
}

/// One folder Forge can be given. Several folders become links in `root`.
pub fn forge_folder(root: &Path, kind: ModelKind, folders: &[String]) -> PathBuf {
    let existing: Vec<&Path> = folders
        .iter()
        .map(Path::new)
        .filter(|folder| folder.is_dir())
        .collect();
    match existing.as_slice() {
        [] => PathBuf::new(),
        [only] => only.to_path_buf(),
        many => {
            let gathered = root.join(kind.name());
            if fs::remove_dir_all(&gathered).is_err() && gathered.exists() {
                return many[0].to_path_buf();
            }
            if fs::create_dir_all(&gathered).is_err() {
                return many[0].to_path_buf();
            }
            let mut failed = false;
            for (index, folder) in many.iter().enumerate() {
                let name = folder.file_name().unwrap_or_default().to_string_lossy();
                let link = gathered.join(format!("{index}-{name}"));
                if !link_dir(&link, folder) {
                    failed = true;
                    break;
                }
            }
            if failed {
                many[0].to_path_buf()
            } else {
                gathered
            }
        }
    }
}

fn link_dir(link: &Path, target: &Path) -> bool {
    #[cfg(windows)]
    {
        Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .status()
            .is_ok_and(|status| status.success())
    }
    #[cfg(not(windows))]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
}

/// Arguments after the Forge program: the API, the port and one folder per kind.
pub fn forge_arguments(port: u16, root: &Path, models: &ModelLibrary) -> Vec<String> {
    let mut args = vec![
        String::from("--api"),
        String::from("--port"),
        port.to_string(),
    ];
    for (flag, kind) in [
        ("--ckpt-dir", ModelKind::Checkpoints),
        ("--lora-dir", ModelKind::Loras),
        ("--vae-dir", ModelKind::Vaes),
        ("--embeddings-dir", ModelKind::Embeddings),
        ("--controlnet-dir", ModelKind::ControlNet),
        ("--esrgan-models-path", ModelKind::Upscale),
    ] {
        let folder = forge_folder(root, kind, models.of(kind));
        if folder.as_os_str().is_empty() {
            continue;
        }
        args.push(String::from(flag));
        args.push(folder.display().to_string());
    }
    args
}

/// What Stability Matrix already has, when its library file can be read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StabilityOffer {
    pub library: String,
    pub comfy: String,
    pub forge: String,
    pub models: ModelLibrary,
}

impl StabilityOffer {
    pub fn found(&self) -> bool {
        !self.library.is_empty()
    }
}

fn field(value: &Value, names: &[&str]) -> String {
    for name in names {
        if let Some(text) = value.get(*name).and_then(Value::as_str) {
            let text = text.trim();
            if !text.is_empty() {
                return text.to_owned();
            }
        }
    }
    String::new()
}

/// The library folder named by Stability Matrix's `library.json`.
pub fn library_path(json: &str) -> Option<String> {
    let value: Value = serde_json::from_str(json).ok()?;
    let path = field(&value, &["libraryPath", "LibraryPath"]);
    (!path.is_empty()).then_some(path)
}

fn package_kind(name: &str) -> Option<AppKind> {
    let name = name.to_ascii_lowercase();
    if name.contains("comfy") {
        Some(AppKind::Comfy)
    } else if name.contains("forge") || name.contains("automatic") {
        Some(AppKind::Forge)
    } else {
        None
    }
}

fn push_dir(list: &mut Vec<String>, path: PathBuf) {
    if path.is_dir() {
        let text = native_path(&path);
        if !list.iter().any(|known| known == &text) {
            list.push(text);
        }
    }
}

/// Reads an installed-package list and the model folders under `library`.
pub fn offer_at(library: &Path, settings: &Value) -> StabilityOffer {
    let mut offer = StabilityOffer {
        library: library.display().to_string(),
        ..StabilityOffer::default()
    };
    let packages = settings
        .get("installedPackages")
        .or_else(|| settings.get("InstalledPackages"))
        .and_then(Value::as_array);
    for package in packages.into_iter().flatten() {
        let name = field(
            package,
            &["packageName", "PackageName", "displayName", "DisplayName"],
        );
        let Some(kind) = package_kind(&name) else {
            continue;
        };
        let relative = field(package, &["libraryPath", "LibraryPath"]);
        if relative.is_empty() {
            continue;
        }
        let full = library.join(&relative);
        if !full.is_dir() {
            continue;
        }
        let slot = match kind {
            AppKind::Comfy if offer.comfy.is_empty() => &mut offer.comfy,
            AppKind::Forge if offer.forge.is_empty() => &mut offer.forge,
            AppKind::Comfy | AppKind::Forge => continue,
        };
        *slot = full.display().to_string();
    }
    let override_dir = field(
        settings,
        &["modelDirectoryOverride", "ModelDirectoryOverride"],
    );
    let models = if override_dir.is_empty() {
        library.join("Models")
    } else {
        PathBuf::from(override_dir)
    };
    push_dir(
        &mut offer.models.checkpoints,
        models.join("StableDiffusion"),
    );
    push_dir(&mut offer.models.loras, models.join("Lora"));
    push_dir(&mut offer.models.loras, models.join("LyCORIS"));
    push_dir(&mut offer.models.vaes, models.join("VAE"));
    push_dir(&mut offer.models.embeddings, models.join("Embeddings"));
    push_dir(&mut offer.models.control_net, models.join("ControlNet"));
    push_dir(&mut offer.models.upscale, models.join("ESRGAN"));
    push_dir(&mut offer.models.upscale, models.join("RealESRGAN"));
    push_dir(&mut offer.models.upscale, models.join("SwinIR"));
    offer
}

fn stability_homes() -> Vec<PathBuf> {
    let mut homes = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        homes.push(PathBuf::from(appdata).join("StabilityMatrix"));
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        homes.push(
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("StabilityMatrix"),
        );
    }
    homes
}

/// Looks for Stability Matrix. Nothing is written.
pub fn detect_stability() -> Option<StabilityOffer> {
    for home in stability_homes() {
        let Some(path) = fs::read_to_string(home.join("library.json"))
            .ok()
            .as_deref()
            .and_then(library_path)
        else {
            continue;
        };
        let library = PathBuf::from(&path);
        if !library.is_dir() {
            continue;
        }
        let settings = fs::read_to_string(library.join("settings.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
        return Some(offer_at(&library, &settings));
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AppState {
    Missing,
    Stopped,
    Running,
    /// The port answers, and this section did not start the process.
    Foreign,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppCard {
    pub kind: AppKind,
    pub home: String,
    pub origin: AppOrigin,
    pub port: u16,
    pub release: String,
    pub bytes: u64,
    pub state: AppState,
    pub nvidia: bool,
    pub can_install: bool,
    /// Folder offered when the card has none yet.
    pub suggested: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppsStatus {
    pub comfy: AppCard,
    pub forge: AppCard,
    pub models: ModelLibrary,
    pub show_nsfw: bool,
    pub stability: bool,
    pub stability_comfy: String,
    pub stability_forge: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    /// False when the copy was not installed by this section.
    pub owned: bool,
    pub newer: bool,
    pub release: String,
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
}

/// What the studio shows about the generator it is about to ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ServiceState {
    /// The address answers.
    Ready,
    /// Started here, and the address does not answer yet.
    Starting,
    /// Installed, not running: it can be started from the studio.
    Stopped,
    /// Nothing answers, and no program is known that could be started.
    Missing,
    /// Not a program of this computer: another machine, a cloud service,
    /// stable-diffusion.cpp. Nothing is shown.
    Remote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    pub state: ServiceState,
    /// Started by this program, so it can be stopped here.
    pub ours: bool,
    /// `comfy` or `forge`; empty when there is nothing to start.
    pub app: &'static str,
}

impl Service {
    pub fn remote() -> Self {
        Self {
            state: ServiceState::Remote,
            ours: false,
            app: "",
        }
    }
}

/// The state of a generator on this computer.
pub fn service_state(answers: bool, ours: bool, installed: bool) -> ServiceState {
    if answers {
        ServiceState::Ready
    } else if ours {
        ServiceState::Starting
    } else if installed {
        ServiceState::Stopped
    } else {
        ServiceState::Missing
    }
}

struct Running {
    kind: AppKind,
    child: Child,
}

/// The processes this section started.
#[derive(Default)]
pub struct Host {
    running: Mutex<Vec<Running>>,
}

impl Host {
    pub fn status(&self, net: &Net, paths: &Paths, apps: &LocalApps) -> AppsStatus {
        let stability = detect_stability();
        AppsStatus {
            comfy: self.card(net, paths, apps, AppKind::Comfy),
            forge: self.card(net, paths, apps, AppKind::Forge),
            models: apps.models.clone(),
            show_nsfw: apps.show_nsfw,
            stability: stability.as_ref().is_some_and(StabilityOffer::found),
            stability_comfy: stability
                .as_ref()
                .map_or(String::new(), |offer| offer.comfy.clone()),
            stability_forge: stability
                .as_ref()
                .map_or(String::new(), |offer| offer.forge.clone()),
        }
    }

    fn card(&self, net: &Net, paths: &Paths, apps: &LocalApps, kind: AppKind) -> AppCard {
        let app = apps.of(kind);
        let state = self.state(net, kind, app);
        let pinned = archive(kind);
        AppCard {
            kind,
            home: app.home.clone(),
            origin: app.origin,
            port: app.port,
            release: if app.release.is_empty() {
                noted_release(kind, Path::new(&app.home))
            } else {
                app.release.clone()
            },
            bytes: app.bytes,
            state,
            nvidia: app.origin == AppOrigin::Ours && pinned.is_some_and(|pinned| pinned.nvidia),
            can_install: pinned.is_some(),
            suggested: install_folder(paths, kind).display().to_string(),
        }
    }

    fn state(&self, net: &Net, kind: AppKind, app: &LocalApp) -> AppState {
        if app.home.is_empty() || app.origin == AppOrigin::Missing {
            return AppState::Missing;
        }
        if !program_found(kind, Path::new(&app.home)) {
            return AppState::Missing;
        }
        let ours = self.owns(kind);
        let url = format!("http://127.0.0.1:{}/", app.port);
        let answers = net
            .get(&url, None, Some(Duration::from_millis(800)))
            .is_ok();
        if ours {
            AppState::Running
        } else if answers {
            AppState::Foreign
        } else {
            AppState::Stopped
        }
    }

    /// Whether this section started the program and it still runs.
    pub fn owns(&self, kind: AppKind) -> bool {
        let mut running = self
            .running
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        running.retain_mut(|item| matches!(item.child.try_wait(), Ok(None)));
        running.iter().any(|item| item.kind == kind)
    }

    /// How the generator at `url` stands for the studio, when `kind` is the
    /// program that serves it.
    pub fn service(&self, net: &Net, apps: &LocalApps, kind: AppKind, url: &str) -> Service {
        if !net::is_local(url) {
            return Service::remote();
        }
        let ours = self.owns(kind);
        let answers = net.get(url, None, Some(Duration::from_millis(800))).is_ok();
        let app = apps.of(kind);
        let installed = !answers
            && !ours
            && !app.home.is_empty()
            && app.origin != AppOrigin::Missing
            && program_found(kind, Path::new(&app.home));
        Service {
            state: service_state(answers, ours, installed),
            ours,
            app: kind.name(),
        }
    }

    /// Stops a process this section started. A process it did not start is left alone.
    pub fn stop(&self, kind: AppKind) -> Result<()> {
        let mut running = self
            .running
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(index) = running.iter().position(|item| item.kind == kind) else {
            return Err(Error::new("appNotOurs"));
        };
        let mut item = running.remove(index);
        stop_child(&mut item.child);
        Ok(())
    }

    pub fn stop_all(&self) {
        let mut running = self
            .running
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for mut item in running.drain(..) {
            stop_child(&mut item.child);
        }
    }
}

fn stop_child(child: &mut Child) {
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill")
            .args(["-KILL", &format!("-{}", child.id())])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.wait();
}

fn log_path(paths: &Paths, kind: AppKind) -> PathBuf {
    paths.logs().join(format!("{}.log", kind.name()))
}

/// The end of a log that is read for the page: 128 KiB and 1500 lines.
const LOG_BYTES: u64 = 128 * 1024;
const LOG_LINES: usize = 1500;

/// What one program wrote since its last start.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppLog {
    pub text: String,
    /// The file, so it can be shown in its folder. Empty until a first start.
    pub path: String,
    pub bytes: u64,
    /// True when `text` is only the end of the file.
    pub cut: bool,
}

pub fn read_log(paths: &Paths, kind: AppKind) -> AppLog {
    log_at(&log_path(paths, kind))
}

fn log_at(path: &Path) -> AppLog {
    let Ok(mut file) = fs::File::open(path) else {
        return AppLog::default();
    };
    let bytes = file.metadata().map_or(0, |meta| meta.len());
    let from = bytes.saturating_sub(LOG_BYTES);
    let mut raw = Vec::new();
    if file.seek(SeekFrom::Start(from)).is_err() || file.read_to_end(&mut raw).is_err() {
        return AppLog::default();
    }
    let mut text = String::from_utf8_lossy(&raw).into_owned();
    let mut cut = from > 0;
    if cut {
        // The first line was cut in the middle.
        if let Some(end) = text.find('\n') {
            text.drain(..=end);
        }
    }
    let mut lines = tidy_log(&text);
    if lines.len() > LOG_LINES {
        lines.drain(..lines.len() - LOG_LINES);
        cut = true;
    }
    AppLog {
        text: lines.join("\n"),
        path: path.display().to_string(),
        bytes,
        cut,
    }
}

/// Lines as a terminal would leave them: colour codes are dropped, and a
/// progress bar that redraws itself keeps only its last state.
fn tidy_log(text: &str) -> Vec<String> {
    let mut plain = String::with_capacity(text.len());
    let mut symbols = text.chars();
    while let Some(symbol) = symbols.next() {
        if symbol != '\u{1b}' {
            plain.push(symbol);
            continue;
        }
        if symbols.next() == Some('[') {
            for code in symbols.by_ref() {
                if ('@'..='~').contains(&code) {
                    break;
                }
            }
        }
    }
    let mut lines: Vec<String> = plain
        .split('\n')
        .map(|line| {
            line.rsplit('\r')
                .find(|part| !part.is_empty())
                .unwrap_or("")
                .trim_end()
                .to_owned()
        })
        .collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

/// Empties the log. The program may still be writing; it goes on from the start.
pub fn clear_log(paths: &Paths, kind: AppKind) -> Result<()> {
    let path = log_path(paths, kind);
    if !path.is_file() {
        return Ok(());
    }
    OpenOptions::new().write(true).open(&path)?.set_len(0)?;
    Ok(())
}

/// A start begins a new log. The one before it stays beside it as `.prev.log`.
fn keep_previous_log(log: &Path) {
    if fs::metadata(log).map_or(0, |meta| meta.len()) == 0 {
        return;
    }
    let previous = log.with_extension("prev.log");
    if fs::rename(log, &previous).is_err() {
        let _ = OpenOptions::new()
            .write(true)
            .open(log)
            .and_then(|file| file.set_len(0));
    }
}

fn launch_header(command: &Command) -> String {
    let now = LocalTime::now();
    let mut line = command.get_program().to_string_lossy().into_owned();
    for argument in command.get_args() {
        line.push(' ');
        let argument = argument.to_string_lossy();
        if argument.contains(' ') {
            line.push('"');
            line.push_str(&argument);
            line.push('"');
        } else {
            line.push_str(&argument);
        }
    }
    format!(
        "==== {} {} ====\n> {line}\n",
        now.date,
        now.time.replace('-', ":")
    )
}

/// Installs the pinned archive for this system into `folder`.
pub fn install_pinned(
    net: &Net,
    paths: &Paths,
    kind: AppKind,
    folder: &Path,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &CancelToken,
) -> Result<LocalApp> {
    let pinned = archive(kind).ok_or_else(|| Error::new("noArchive").with("id", kind.name()))?;
    let folder = chosen_folder(paths, kind, folder)?;
    if folder.exists() {
        fs::remove_dir_all(&folder)?;
    }
    fs::create_dir_all(&folder)?;
    let archive_path = paths.temp().join(format!(
        "{}-{}.{}",
        kind.name(),
        pinned.release,
        pinned.extension
    ));
    let mut report = |have: u64| progress(have, pinned.bytes);
    net.download_sha256(
        pinned.url,
        &archive_path,
        Some(pinned.bytes),
        Some(pinned.sha256),
        &mut report,
        cancel,
    )?;
    unpack_archive(&archive_path, &folder, pinned.extension, cancel)?;
    let _ = fs::remove_file(&archive_path);
    let ready = match kind {
        AppKind::Comfy => {
            comfy_main(&folder).is_some() || folder.join("ComfyDesktop.dmg").is_file()
        }
        AppKind::Forge => launch_of(kind, &folder).is_some(),
    };
    if !ready {
        return Err(Error::new("badArchive").detail("the program was not in the archive"));
    }
    if kind == AppKind::Comfy {
        prepare_standalone(&folder)?;
    }
    let mut app = LocalApp {
        home: folder.display().to_string(),
        origin: AppOrigin::Ours,
        release: pinned.release.to_owned(),
        bytes: pinned.bytes,
        port: default_port(kind),
    };
    if kind == AppKind::Forge {
        app.port = 7860;
    }
    Ok(app)
}

fn default_port(kind: AppKind) -> u16 {
    match kind {
        AppKind::Comfy => 8188,
        AppKind::Forge => 7860,
    }
}

pub fn install_folder(paths: &Paths, kind: AppKind) -> PathBuf {
    paths.components().join(match kind {
        AppKind::Comfy => "comfyui",
        AppKind::Forge => "forge",
    })
}

/// The folder an install will use. An empty path means the usual service folder.
/// A drive root, the user folder, or PixelIt's own data folder is refused.
pub fn chosen_folder(paths: &Paths, kind: AppKind, folder: &Path) -> Result<PathBuf> {
    let folder = if folder.as_os_str().is_empty() {
        install_folder(paths, kind)
    } else {
        folder.to_path_buf()
    };
    if can_replace(paths, &folder) {
        Ok(folder)
    } else {
        Err(Error::new("badArguments"))
    }
}

/// True when the folder exists and holds at least one file or directory.
pub fn folder_occupied(path: &Path) -> bool {
    fs::read_dir(path)
        .ok()
        .and_then(|mut entries| entries.next())
        .is_some()
}

fn can_replace(paths: &Paths, path: &Path) -> bool {
    path.is_absolute()
        && path.components().count() >= 3
        && user_home().is_none_or(|home| !same_path(path, &home))
        && !reserved(paths, path)
        && !holds_our_data(paths, path)
}

fn user_home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
}

fn same_path(left: &Path, right: &Path) -> bool {
    let left = left.canonicalize().unwrap_or_else(|_| left.to_path_buf());
    let right = right.canonicalize().unwrap_or_else(|_| right.to_path_buf());
    if cfg!(windows) {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    } else {
        left == right
    }
}

fn reserved(paths: &Paths, path: &Path) -> bool {
    [
        paths.root.clone(),
        paths.components(),
        paths.logs(),
        paths.temp(),
    ]
    .iter()
    .any(|item| same_path(path, item))
}

fn holds_our_data(paths: &Paths, path: &Path) -> bool {
    let root = paths
        .root
        .canonicalize()
        .unwrap_or_else(|_| paths.root.clone());
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    root.starts_with(&path) && !same_path(&root, &path)
}

/// Deletes the program folder and the logs of its starts.
pub fn remove_copy(paths: &Paths, kind: AppKind, home: &Path) -> Result<()> {
    if !can_replace(paths, home) {
        return Err(Error::new("badArguments"));
    }
    if home.exists() {
        fs::remove_dir_all(home)?;
    }
    let log = log_path(paths, kind);
    if log.is_file() {
        fs::remove_file(&log)?;
    }
    let previous = log.with_extension("prev.log");
    if previous.is_file() {
        let _ = fs::remove_file(previous);
    }
    Ok(())
}

/// Drops model folders that lived inside a program folder that was just deleted.
pub fn drop_models_inside(models: &mut ModelLibrary, home: &Path) {
    for kind in ModelKind::ALL {
        models
            .of_mut(kind)
            .retain(|folder| !path_inside(Path::new(folder), home));
    }
}

fn path_inside(path: &Path, home: &Path) -> bool {
    let path = loose(path);
    let home = loose(home);
    path == home || path.starts_with(&format!("{home}/"))
}

fn loose(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

fn missing_comfy(home: &Path) -> Error {
    let main = if let Some(main) = comfy_main(home) {
        Some(main)
    } else if is_comfy_data(home) {
        comfy_desktop_main()
    } else {
        None
    };
    if main.as_ref().is_some_and(|path| inside_app(path))
        || main
            .as_ref()
            .is_some_and(|path| standalone_env_present(home, path))
    {
        Error::new("appPythonMissing")
    } else if contains_app(home) {
        Error::new("desktopShell")
    } else {
        Error::new("appMissing")
    }
}

fn unpack_archive(
    archive: &Path,
    folder: &Path,
    extension: &str,
    cancel: &CancelToken,
) -> Result<()> {
    cancel.check()?;
    match extension {
        "7z" => {
            let limits = sevenz_rust2::ExtractLimits::new().max_total_size(MAX_UNPACKED);
            sevenz_rust2::decompress_file_with_limits(archive, folder, limits)
                .map_err(|error| Error::new("badArchive").detail(error))?;
        }
        "tar.gz" => unpack_tar_gz(archive, folder, cancel)?,
        "dmg" => install_dmg(archive, folder)?,
        _ => return Err(Error::new("badArchive").detail(extension)),
    }
    Ok(())
}

/// Unpacks a `.tar.gz`. Paths that leave `folder` are refused. A symlink is
/// recreated when the system allows it, and otherwise the target file is copied,
/// so `bin/python3` still runs where symlinks cannot be created. The executable
/// bit is kept: the interpreter is shipped as mode `0755`.
fn unpack_tar_gz(archive: &Path, folder: &Path, cancel: &CancelToken) -> Result<()> {
    let file = File::open(archive).map_err(|error| Error::new("badArchive").detail(error))?;
    let decoder = flate2::read::GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|error| Error::new("badArchive").detail(error))?;
    let mut total = 0u64;
    let mut links = Vec::new();
    for entry in entries {
        cancel.check()?;
        let entry = entry.map_err(|error| Error::new("badArchive").detail(error))?;
        let relative = entry
            .path()
            .map_err(|error| Error::new("badArchive").detail(error))?
            .to_path_buf();
        let Some(dest) = safe_join(folder, &relative) else {
            return Err(
                Error::new("badArchive").detail("the archive contains a path outside its folder")
            );
        };
        if relative.as_os_str().is_empty() {
            continue;
        }
        match entry.header().entry_type() {
            tar::EntryType::Directory => {
                fs::create_dir_all(&dest)
                    .map_err(|error| Error::new("badArchive").detail(error))?;
            }
            tar::EntryType::Regular | tar::EntryType::Continuous => {
                let size = entry.size();
                total = total.saturating_add(size);
                if total > MAX_UNPACKED {
                    return Err(
                        Error::new("badArchive").detail("the archive is larger than expected")
                    );
                }
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|error| Error::new("badArchive").detail(error))?;
                }
                let mode = entry.header().mode().unwrap_or(0o644) & 0o777;
                let mut out =
                    File::create(&dest).map_err(|error| Error::new("badArchive").detail(error))?;
                let copied = io::copy(&mut entry.take(size), &mut out)
                    .map_err(|error| Error::new("badArchive").detail(error))?;
                if copied != size {
                    return Err(Error::new("badArchive").detail("the archive ended early"));
                }
                apply_mode(&dest, mode)?;
            }
            tar::EntryType::Symlink => {
                let link = entry
                    .link_name()
                    .map_err(|error| Error::new("badArchive").detail(error))?
                    .ok_or_else(|| {
                        Error::new("badArchive").detail("a link in the archive has no target")
                    })?
                    .to_path_buf();
                let Some(source) = link_inside(folder, &dest, &link) else {
                    return Err(Error::new("badArchive")
                        .detail("a link in the archive points outside its folder"));
                };
                links.push((dest, link, source));
            }
            other => {
                return Err(Error::new("badArchive").detail(format!(
                    "the archive contains an unexpected entry: {other:?}"
                )));
            }
        }
    }
    for (dest, link, source) in links {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|error| Error::new("badArchive").detail(error))?;
        }
        if place_link(&dest, &link).is_ok() {
            continue;
        }
        if source.is_file() {
            fs::copy(&source, &dest).map_err(|error| Error::new("badArchive").detail(error))?;
            continue;
        }
        return Err(Error::new("badArchive").detail("a link in the archive points nowhere"));
    }
    Ok(())
}

/// `relative` stays inside `root`. Absolute paths and `..` are refused.
fn safe_join(root: &Path, relative: &Path) -> Option<PathBuf> {
    if relative.is_absolute() {
        return None;
    }
    let mut out = root.to_path_buf();
    for component in relative.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

/// The file a symlink names, when that file stays inside `folder`.
fn link_inside(folder: &Path, dest: &Path, link: &Path) -> Option<PathBuf> {
    if link.is_absolute() {
        return None;
    }
    let mut out = dest.parent()?.to_path_buf();
    for component in link.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                if out.as_path() == folder || !out.starts_with(folder) || !out.pop() {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    out.starts_with(folder).then_some(out)
}

fn apply_mode(path: &Path, mode: u32) -> Result<()> {
    #[cfg(unix)]
    if mode != 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .map_err(|error| Error::new("badArchive").detail(error))?;
    }
    // Windows has no executable bit to preserve. Rewriting the current
    // metadata is fallible, so a missing file still fails the unpack.
    #[cfg(not(unix))]
    {
        let _ = mode;
        let meta = fs::metadata(path).map_err(|error| Error::new("badArchive").detail(error))?;
        fs::set_permissions(path, meta.permissions())
            .map_err(|error| Error::new("badArchive").detail(error))?;
    }
    Ok(())
}

fn place_link(dest: &Path, target: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, dest)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, dest)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (dest, target);
        Err(io::Error::new(io::ErrorKind::Unsupported, "symlink"))
    }
}

fn install_dmg(archive: &Path, folder: &Path) -> Result<()> {
    let kept = folder.join("ComfyDesktop.dmg");
    if archive != kept.as_path() {
        fs::rename(archive, &kept).or_else(|_| fs::copy(archive, &kept).map(|_| ()))?;
    }
    extract_desktop_image(&kept, folder)
}

/// Copies `ComfyUI.app` out of a disk image and deletes the image. A folder
/// that already contains the program only drops the image, so Start cannot
/// open it. A computer that cannot mount the image leaves the file and reports
/// that the program is missing.
fn extract_desktop_image(image: &Path, folder: &Path) -> Result<()> {
    if !image.is_file() {
        return Ok(());
    }
    if comfy_main(folder).is_some() {
        let _ = fs::remove_file(image);
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        mount_and_copy(image, folder)?;
        let _ = fs::remove_file(image);
        if comfy_main(folder).is_none() {
            // The image mounted and an application was copied. The current
            // Comfy Desktop disk image is that application alone: it has no
            // ComfyUI, so the archive is not damaged.
            return Err(Error::new("desktopShell"));
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = folder;
        Err(Error::new("appMissing"))
    }
}

#[cfg(target_os = "macos")]
fn mount_and_copy(image: &Path, folder: &Path) -> Result<()> {
    let volume = attach_image(image)?;
    let copied = copy_app_bundle(&volume, folder);
    detach_image(&volume);
    copied
}

#[cfg(target_os = "macos")]
fn attach_image(image: &Path) -> Result<PathBuf> {
    let output = Command::new("hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-plist"])
        .arg(image)
        .output()
        .map_err(|error| Error::new("badArchive").detail(error))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(Error::new("badArchive").detail(detail.trim()));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    mount_point_from_plist(&text)
        .ok_or_else(|| Error::new("badArchive").detail("the disk image did not mount"))
}

#[cfg(any(test, target_os = "macos"))]
fn mount_point_from_plist(text: &str) -> Option<PathBuf> {
    let marker = "<key>mount-point</key>";
    let after = text.split(marker).nth(1)?;
    let open = "<string>";
    let start = after.find(open)? + open.len();
    let end = after[start..].find("</string>")? + start;
    let path = after[start..end].trim();
    if path.is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    }
}

#[cfg(target_os = "macos")]
fn detach_image(volume: &Path) {
    let _ = Command::new("hdiutil")
        .args(["detach", "-quiet"])
        .arg(volume)
        .status();
}

#[cfg(target_os = "macos")]
fn copy_app_bundle(volume: &Path, folder: &Path) -> Result<()> {
    let app = find_app_bundle(volume)
        .ok_or_else(|| Error::new("badArchive").detail("no application in the disk image"))?;
    let name = app
        .file_name()
        .ok_or_else(|| Error::new("badArchive").detail("no application in the disk image"))?;
    let dest = folder.join(name);
    if dest.exists() {
        fs::remove_dir_all(&dest)?;
    }
    let status = Command::new("ditto")
        .arg(&app)
        .arg(&dest)
        .status()
        .map_err(|error| Error::new("badArchive").detail(error))?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::new("badArchive").detail("the application could not be copied"))
    }
}

#[cfg(target_os = "macos")]
fn find_app_bundle(folder: &Path) -> Option<PathBuf> {
    fn walk(folder: &Path, depth: usize) -> Option<PathBuf> {
        if depth == 0 || !folder.is_dir() {
            return None;
        }
        let mut nested = Vec::new();
        for entry in fs::read_dir(folder).ok()?.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("app") && path.is_dir() {
                return Some(path);
            }
            if path.is_dir() {
                nested.push(path);
            }
        }
        if depth == 1 {
            return None;
        }
        nested.into_iter().find_map(|path| walk(&path, depth - 1))
    }
    walk(folder, 2)
}

struct ComfyLaunch {
    main: PathBuf,
    python: PathBuf,
    /// Set when `main.py` lives outside the folder the user chose.
    base: Option<PathBuf>,
    /// The interface ComfyUI Desktop ships beside the program. Without it a
    /// Desktop copy stops at once: its Python has no front end package.
    front_end: Option<PathBuf>,
}

fn shipped_front_end(main: &Path) -> Option<PathBuf> {
    let folder = main
        .parent()?
        .join("web_custom_versions")
        .join("desktop_app");
    folder.join("index.html").is_file().then_some(folder)
}

/// True when the folder can be started: a ComfyUI or Forge tree, a kept disk
/// image, or a ComfyUI Desktop data folder whose program is installed.
pub fn program_found(kind: AppKind, home: &Path) -> bool {
    match kind {
        AppKind::Comfy => home.join("ComfyDesktop.dmg").is_file() || resolve_comfy(home).is_some(),
        AppKind::Forge => launch_of(kind, home).is_some(),
    }
}

/// The `main.py` that sits next to `folder_paths.py`. A `main.py` inside a
/// virtualenv is not the program.
fn comfy_main(root: &Path) -> Option<PathBuf> {
    fn walk(folder: &Path, depth: usize) -> Option<PathBuf> {
        if depth == 0 || !folder.is_dir() {
            return None;
        }
        let main = folder.join("main.py");
        if main.is_file() && folder.join("folder_paths.py").is_file() {
            return Some(main);
        }
        for entry in fs::read_dir(folder).ok()?.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if matches!(
                name.as_ref(),
                ".venv"
                    | "venv"
                    | "site-packages"
                    | "models"
                    | "custom_nodes"
                    | "node_modules"
                    | "input"
                    | "output"
                    | "temp"
                    | "user"
                    | ".git"
            ) {
                continue;
            }
            if let Some(found) = walk(&path, depth - 1) {
                return Some(found);
            }
        }
        None
    }
    walk(root, 5)
}

fn is_comfy_data(home: &Path) -> bool {
    home.join("models").is_dir()
        && (home.join("user").is_dir() || home.join(".venv").is_dir() || home.join("venv").is_dir())
}

/// ComfyUI Desktop keeps the program next to its installer and the models in
/// another folder. The program is recognized by `resources/ComfyUI/main.py`.
fn comfy_desktop_main() -> Option<PathBuf> {
    let mut folders = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        folders.push(PathBuf::from(local).join("Programs"));
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        folders.push(PathBuf::from(home).join("Applications"));
    }
    folders.push(PathBuf::from("/Applications"));
    folders
        .into_iter()
        .find_map(|folder| desktop_main_under(&folder))
}

fn desktop_main_under(folder: &Path) -> Option<PathBuf> {
    if let Some(found) = comfy_app_main(folder) {
        return Some(found);
    }
    for entry in fs::read_dir(folder).ok()?.flatten() {
        if let Some(found) = comfy_app_main(&entry.path()) {
            return Some(found);
        }
    }
    None
}

fn comfy_app_main(folder: &Path) -> Option<PathBuf> {
    [
        folder.join("resources").join("ComfyUI").join("main.py"),
        folder
            .join("Contents")
            .join("Resources")
            .join("ComfyUI")
            .join("main.py"),
    ]
    .into_iter()
    .find(|path| {
        path.is_file()
            && path
                .parent()
                .is_some_and(|dir| dir.join("folder_paths.py").is_file())
    })
}

/// Python of a standalone environment: `standalone-env/bin/python3`, or the
/// versioned binary when the usual name is only a link that could not be made.
/// A `python3` inside `lib/` is the standard library, not the interpreter.
fn standalone_python(home: &Path) -> Option<PathBuf> {
    let env = home.join("standalone-env");
    if !env.is_dir() {
        return None;
    }
    python_binary(&env.join("bin")).or_else(|| python_binary(&env))
}

fn python_binary(folder: &Path) -> Option<PathBuf> {
    for name in ["python3", "python", "python.exe"] {
        let path = folder.join(name);
        if path.is_file() {
            return Some(path);
        }
    }
    let mut versioned = None;
    for entry in fs::read_dir(folder).ok()?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("python3.") && !name.contains('-') && entry.path().is_file() {
            versioned = Some(entry.path());
        }
    }
    versioned
}

fn standalone_env_present(home: &Path, main: &Path) -> bool {
    let beside = main
        .parent()
        .and_then(|dir| dir.parent())
        .is_some_and(|dir| dir.join("standalone-env").is_dir());
    beside || home.join("standalone-env").is_dir()
}

fn contains_app(folder: &Path) -> bool {
    fn walk(folder: &Path, depth: usize) -> bool {
        if depth == 0 || !folder.is_dir() {
            return false;
        }
        let Ok(entries) = fs::read_dir(folder) else {
            return false;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
            {
                return true;
            }
            if depth > 1 && walk(&path, depth - 1) {
                return true;
            }
        }
        false
    }
    walk(folder, 3)
}

fn venv_python(home: &Path) -> Option<PathBuf> {
    [
        home.join(".venv").join("Scripts").join("python.exe"),
        home.join(".venv").join("bin").join("python"),
        home.join(".venv").join("bin").join("python3"),
        home.join("venv").join("Scripts").join("python.exe"),
        home.join("venv").join("bin").join("python"),
        home.join("venv").join("bin").join("python3"),
        home.join("python_embeded").join("python.exe"),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

fn inside_app(path: &Path) -> bool {
    path.components().any(|component| {
        component.as_os_str().to_str().is_some_and(|name| {
            Path::new(name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        })
    })
}

/// Python shipped inside a `.app`, preferring a virtualenv over a loose binary.
fn bundled_python(main: &Path) -> Option<PathBuf> {
    let root = main
        .ancestors()
        .find(|path| path.extension().and_then(|ext| ext.to_str()) == Some("app"))?;
    let mut best: Option<(u8, usize, PathBuf)> = None;
    collect_python(root, 0, &mut best);
    best.map(|(_, _, path)| path)
}

fn collect_python(folder: &Path, depth: usize, best: &mut Option<(u8, usize, PathBuf)>) {
    if depth > 8 || !folder.is_dir() {
        return;
    }
    let skipped = folder
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            matches!(
                name,
                "site-packages"
                    | "node_modules"
                    | "models"
                    | "custom_nodes"
                    | "__pycache__"
                    | "input"
                    | "output"
                    | "temp"
                    | "user"
                    | ".git"
            )
        });
    if skipped {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_python(&path, depth + 1, best);
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !matches!(name.as_ref(), "python" | "python3" | "python.exe") {
            continue;
        }
        let text = path.to_string_lossy().to_ascii_lowercase();
        let rank = if text.contains(".venv") || text.contains("/venv/") || text.contains("\\venv\\")
        {
            0
        } else if text.contains("python") {
            1
        } else {
            2
        };
        let len = text.len();
        let replace = match best {
            None => true,
            Some((old_rank, old_len, _)) => {
                rank < *old_rank || (rank == *old_rank && len < *old_len)
            }
        };
        if replace {
            *best = Some((rank, len, path));
        }
    }
}

fn resolve_comfy(home: &Path) -> Option<ComfyLaunch> {
    resolve_comfy_at(home, comfy_desktop_main())
}

fn resolve_comfy_at(home: &Path, desktop: Option<PathBuf>) -> Option<ComfyLaunch> {
    let (main, base) = if let Some(main) = comfy_main(home) {
        (main, None)
    } else if is_comfy_data(home) {
        let main = desktop?;
        if !main.is_file() {
            return None;
        }
        (main, Some(home.to_path_buf()))
    } else {
        return None;
    };
    let python = main
        .parent()
        .and_then(venv_python)
        .or_else(|| {
            main.parent()
                .and_then(|dir| dir.parent())
                .and_then(standalone_python)
        })
        .or_else(|| standalone_python(home))
        .or_else(|| bundled_python(&main))
        .or_else(|| venv_python(home))
        .or_else(|| python_near(&main));
    let python = match python {
        Some(path) => path,
        None if inside_app(&main) || standalone_env_present(home, &main) => return None,
        None => PathBuf::from(if cfg!(windows) {
            "python.exe"
        } else {
            "python"
        }),
    };
    let front_end = shipped_front_end(&main);
    Some(ComfyLaunch {
        main,
        python,
        base,
        front_end,
    })
}

/// Port written into `user/comfyui_<port>.log` by a copy that already ran.
fn remembered_port(home: &Path) -> Option<u16> {
    let mut newest: Option<(std::time::SystemTime, u16)> = None;
    for entry in fs::read_dir(home.join("user")).ok()?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(rest) = name.strip_prefix("comfyui_") else {
            continue;
        };
        let Some(port_text) = rest.strip_suffix(".log") else {
            continue;
        };
        let Ok(port) = port_text.parse::<u16>() else {
            continue;
        };
        if port == 0 {
            continue;
        }
        let Ok(modified) = entry.metadata().and_then(|meta| meta.modified()) else {
            continue;
        };
        if newest.as_ref().is_none_or(|item| modified > item.0) {
            newest = Some((modified, port));
        }
    }
    newest.map(|item| item.1)
}

fn noted_release(kind: AppKind, home: &Path) -> String {
    if kind != AppKind::Comfy {
        return String::new();
    }
    let Ok(text) = fs::read_to_string(
        home.join("user")
            .join("default")
            .join("comfy.settings.json"),
    ) else {
        return String::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return String::new();
    };
    value
        .get("Comfy.Release.Version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

/// The folder ComfyUI keeps models of a kind in, inside its own install. It
/// reads that folder without being told, so a kind the library has no folder
/// for yet still has a place.
pub fn comfy_folder(home: &Path, kind: ModelKind) -> Option<PathBuf> {
    let base = comfy_main(home)?.parent()?.to_path_buf();
    model_dirs(AppKind::Comfy)
        .iter()
        .find(|(_, known)| *known == kind)
        .map(|(relative, _)| base.join(relative))
}

/// The name ComfyUI gives the folder of a kind: `vae`, `text_encoders`.
pub fn comfy_folder_name(kind: ModelKind) -> &'static str {
    model_dirs(AppKind::Comfy)
        .iter()
        .find(|(_, known)| *known == kind)
        .map_or("", |(relative, _)| relative.trim_start_matches("models/"))
}

/// Points every empty model list at the folder inside this install, creating
/// the folder when the archive did not. A list that already names a place is
/// left unchanged.
pub fn fill_empty_model_folders(kind: AppKind, home: &Path, models: &mut ModelLibrary) {
    let base = match kind {
        AppKind::Comfy => comfy_main(home)
            .and_then(|main| main.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| home.to_path_buf()),
        AppKind::Forge => launch_of(kind, home)
            .and_then(|script| script.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| home.to_path_buf()),
    };
    for (relative, model_kind) in model_dirs(kind) {
        let list = models.of_mut(*model_kind);
        if list.iter().any(|item| !item.trim().is_empty()) {
            continue;
        }
        let folder = base.join(relative);
        if fs::create_dir_all(&folder).is_err() {
            continue;
        }
        list.clear();
        list.push(native_path(&folder));
    }
}

fn model_dirs(kind: AppKind) -> &'static [(&'static str, ModelKind)] {
    match kind {
        AppKind::Comfy => &[
            ("models/checkpoints", ModelKind::Checkpoints),
            ("models/loras", ModelKind::Loras),
            ("models/vae", ModelKind::Vaes),
            ("models/embeddings", ModelKind::Embeddings),
            ("models/controlnet", ModelKind::ControlNet),
            ("models/upscale_models", ModelKind::Upscale),
            ("models/text_encoders", ModelKind::Clips),
            ("models/diffusion_models", ModelKind::Diffusion),
            ("models/clip_vision", ModelKind::ClipVision),
            ("models/frame_interpolation", ModelKind::Interpolation),
        ],
        AppKind::Forge => &[
            ("models/Stable-diffusion", ModelKind::Checkpoints),
            ("models/Lora", ModelKind::Loras),
            ("models/VAE", ModelKind::Vaes),
            ("embeddings", ModelKind::Embeddings),
            ("models/ControlNet", ModelKind::ControlNet),
            ("models/ESRGAN", ModelKind::Upscale),
        ],
    }
}

/// Adds the model folders that already live inside an install. A folder that
/// is already listed is left where it is.
pub fn adopt_models(kind: AppKind, home: &Path, models: &mut ModelLibrary) {
    for (relative, model_kind) in model_dirs(kind) {
        let folder = home.join(relative);
        if !folder.is_dir() {
            continue;
        }
        let text = native_path(&folder);
        let list = models.of_mut(*model_kind);
        if !list.iter().any(|item| item == &text) {
            list.push(text);
        }
    }
}

/// Fills model folders and, for a ComfyUI data folder, the port it last used.
/// Nothing is written when the folder is not a program we can start.
pub fn link_folder(apps: &mut LocalApps) -> bool {
    let mut changed = false;
    for kind in [AppKind::Comfy, AppKind::Forge] {
        let app = apps.of(kind).clone();
        if app.home.is_empty() || app.origin == AppOrigin::Missing || app.origin == AppOrigin::Ours
        {
            continue;
        }
        let home = PathBuf::from(&app.home);
        if !program_found(kind, &home) {
            continue;
        }
        let mut models = apps.models.clone();
        adopt_models(kind, &home, &mut models);
        if models != apps.models {
            apps.models = models;
            changed = true;
        }
        if kind == AppKind::Comfy && app.port == default_port(kind) {
            if let Some(port) = remembered_port(&home) {
                if port != app.port {
                    apps.of_mut(kind).port = port;
                    changed = true;
                }
            }
        }
    }
    changed
}

fn launch_of(kind: AppKind, home: &Path) -> Option<PathBuf> {
    match kind {
        AppKind::Comfy => find_named(home, &["main.py"], 5),
        AppKind::Forge => {
            // A Mac must not pick a Windows `.bat` that happens to sit in the folder.
            let names: &[&str] = if cfg!(windows) {
                &[
                    "webui.bat",
                    "webui-user.bat",
                    "webui.sh",
                    "webui-user.sh",
                    "launch.py",
                ]
            } else {
                &["webui.sh", "webui-user.sh", "launch.py"]
            };
            find_named(home, names, 4)
        }
    }
}

fn find_named(root: &Path, names: &[&str], depth: usize) -> Option<PathBuf> {
    if depth == 0 || !root.is_dir() {
        return None;
    }
    for name in names {
        let direct = root.join(name);
        if direct.is_file() {
            return Some(direct);
        }
    }
    for entry in fs::read_dir(root).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_named(&path, names, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

fn python_near(main: &Path) -> Option<PathBuf> {
    let home = main.ancestors().nth(3).unwrap_or(main);
    find_named(home, &["python.exe", "python3", "python"], 4).or_else(|| {
        for name in ["python.exe", "python3", "python"] {
            if let Some(found) = find_named(main.parent()?, &[name], 5) {
                return Some(found);
            }
        }
        None
    })
}

/// The standalone archive is a base Python, not a finished install. ComfyUI
/// Desktop then clears the download quarantine, signs the binaries, and copies
/// the packages into `ComfyUI/.venv`. Without that, `main.py` dies on a Mac
/// while the first native library loads, and the log stops mid-startup.
fn prepare_standalone(home: &Path) -> Result<()> {
    if !home.join("standalone-env").is_dir() {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    prepare_mac_standalone(home)?;
    if let Some(source) = comfy_main(home).and_then(|main| main.parent().map(Path::to_path_buf)) {
        let note = source.join(".comfy_environment");
        if fs::read_to_string(&note).ok().as_deref() != Some("local-desktop2-standalone\n") {
            fs::write(&note, "local-desktop2-standalone\n")?;
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn prepare_mac_standalone(home: &Path) -> Result<()> {
    let stamp = home.join(".pixelit-standalone");
    if stamp.is_file() && venv_has_torch(home) {
        return Ok(());
    }
    let _ = Command::new("xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    sign_tree(&home.join("standalone-env"));
    ensure_venv(home)?;
    if let Some(dir) = venv_dir(home) {
        sign_tree(&dir);
    }
    fs::write(&stamp, b"ok\n")?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn venv_dir(home: &Path) -> Option<PathBuf> {
    comfy_main(home).and_then(|main| main.parent().map(|dir| dir.join(".venv")))
}

#[cfg(target_os = "macos")]
fn venv_has_torch(home: &Path) -> bool {
    venv_dir(home)
        .and_then(|dir| site_packages(&dir))
        .is_some_and(|site| site.join("torch").is_dir())
}

#[cfg(target_os = "macos")]
fn ensure_venv(home: &Path) -> Result<()> {
    if venv_has_torch(home) {
        return Ok(());
    }
    let Some(dir) = venv_dir(home) else {
        return Ok(());
    };
    let uv = home.join("standalone-env").join("bin").join("uv");
    let master = home.join("standalone-env").join("bin").join("python3");
    if !uv.is_file() || !master.is_file() {
        return Err(Error::new("appPythonMissing").detail("the standalone environment has no uv"));
    }
    make_executable(&uv);
    make_executable(&master);
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    let created = Command::new(&uv)
        .args(["venv", "--python"])
        .arg(&master)
        .arg(&dir)
        .env("UV_NO_CONFIG", "1")
        .output()
        .map_err(|error| Error::new("appLaunchFailed").detail(error))?;
    if !created.status.success() {
        let detail = String::from_utf8_lossy(&created.stderr);
        return Err(Error::new("appLaunchFailed").detail(detail.trim()));
    }
    let from = site_packages(&home.join("standalone-env")).ok_or_else(|| {
        Error::new("appPythonMissing").detail("the standalone environment has no packages")
    })?;
    let to = site_packages(&dir).ok_or_else(|| {
        Error::new("appLaunchFailed").detail("the new environment has no site-packages")
    })?;
    copy_tree(&from, &to)?;
    strip_bulky(&from);
    Ok(())
}

#[cfg(target_os = "macos")]
fn site_packages(env_root: &Path) -> Option<PathBuf> {
    let lib = env_root.join("lib");
    let entries = fs::read_dir(lib).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("python") && entry.path().is_dir() {
            let site = entry.path().join("site-packages");
            if site.is_dir() {
                return Some(site);
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn strip_bulky(site: &Path) {
    let Ok(entries) = fs::read_dir(site) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy().to_ascii_lowercase();
        if ["torch", "nvidia", "triton", "cuda"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
        {
            let _ = fs::remove_dir_all(entry.path());
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(target_os = "macos")]
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from).map_err(|error| Error::new("io").detail(error))? {
        let entry = entry.map_err(|error| Error::new("io").detail(error))?;
        let src = entry.path();
        let dest = to.join(entry.file_name());
        let kind = entry
            .file_type()
            .map_err(|error| Error::new("io").detail(error))?;
        if kind.is_symlink() {
            let target = fs::read_link(&src).map_err(|error| Error::new("io").detail(error))?;
            let resolved = if target.is_absolute() {
                target
            } else {
                src.parent().unwrap_or(from).join(target)
            };
            if resolved.is_dir() {
                copy_tree(&resolved, &dest)?;
            } else {
                fs::copy(&resolved, &dest).map_err(|error| Error::new("io").detail(error))?;
            }
        } else if kind.is_dir() {
            copy_tree(&src, &dest)?;
        } else {
            fs::copy(&src, &dest).map_err(|error| Error::new("io").detail(error))?;
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn make_executable(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        let mut permissions = meta.permissions();
        permissions.set_mode(permissions.mode() | 0o755);
        let _ = fs::set_permissions(path, permissions);
    }
}

#[cfg(target_os = "macos")]
fn sign_tree(root: &Path) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let kind = entry.file_type().ok();
            if kind.is_some_and(|kind| kind.is_dir()) {
                stack.push(path);
                continue;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.ends_with(".dylib") || name.ends_with(".so") || is_macho(&path) {
                let _ = Command::new("codesign")
                    .args(["--force", "--sign", "-", "--"])
                    .arg(&path)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn is_macho(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    if let Some(ext) = name.rsplit_once('.').map(|(_, ext)| ext) {
        const SKIP: &[&str] = &[
            "py",
            "pyc",
            "pyo",
            "pyi",
            "txt",
            "md",
            "rst",
            "json",
            "yaml",
            "yml",
            "toml",
            "cfg",
            "ini",
            "csv",
            "html",
            "htm",
            "css",
            "js",
            "ts",
            "xml",
            "svg",
            "h",
            "c",
            "cpp",
            "hpp",
            "pxd",
            "pyx",
            "sh",
            "png",
            "jpg",
            "jpeg",
            "gif",
            "ico",
            "typed",
            "pth",
            "safetensors",
        ];
        if SKIP.iter().any(|item| ext.eq_ignore_ascii_case(item)) {
            return false;
        }
    }
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    if file.read_exact(&mut magic).is_err() {
        return false;
    }
    matches!(
        u32::from_be_bytes(magic),
        0xfeed_face | 0xcefa_edfe | 0xfeed_facf | 0xcffa_edfe | 0xcafe_babe | 0xbeba_feca
    )
}

/// Starts the program. Refuses when the port already answers.
pub fn start(host: &Host, net: &Net, paths: &Paths, apps: &LocalApps, kind: AppKind) -> Result<()> {
    let app = apps.of(kind);
    if app.home.is_empty() {
        return Err(Error::new("appMissing"));
    }
    let url = format!("http://127.0.0.1:{}/", app.port);
    if net
        .get(&url, None, Some(Duration::from_millis(800)))
        .is_ok()
        && !host.owns(kind)
    {
        return Err(Error::new("appAlreadyRunning"));
    }
    if host.owns(kind) {
        return Ok(());
    }
    let home = PathBuf::from(&app.home);
    let log = log_path(paths, kind);
    if let Some(parent) = log.parent() {
        fs::create_dir_all(parent)?;
    }
    keep_previous_log(&log);
    if home.join("standalone-env").is_dir() && !home.join(".pixelit-standalone").is_file() {
        let mut note = OpenOptions::new().create(true).append(true).open(&log)?;
        let _ = writeln!(note, "===== preparing the Python environment =====");
        prepare_standalone(&home).map_err(|error| {
            let _ = writeln!(note, "{error}");
            error
        })?;
    }
    let mut command = launch_command(kind, &home, app.port, paths, &apps.models)?;
    // A Mac started from Finder does not know where Python and git are.
    environment::with_search_path(&mut command);
    let mut file = OpenOptions::new().create(true).append(true).open(&log)?;
    file.write_all(launch_header(&command).as_bytes())?;
    let errors = file.try_clone()?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::from(file))
        .stderr(Stdio::from(errors))
        .env("PYTHONUNBUFFERED", "1");
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        command.process_group(0);
    }
    let child = command
        .spawn()
        .map_err(|error| Error::new("appLaunchFailed").detail(error))?;
    host.running
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(Running { kind, child });
    Ok(())
}

fn launch_command(
    kind: AppKind,
    home: &Path,
    port: u16,
    paths: &Paths,
    models: &ModelLibrary,
) -> Result<Command> {
    match kind {
        AppKind::Comfy => {
            extract_desktop_image(&home.join("ComfyDesktop.dmg"), home)?;
            let launch = resolve_comfy(home).ok_or_else(|| missing_comfy(home))?;
            let yaml = comfy_paths_file(paths);
            if let Some(parent) = yaml.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&yaml, comfy_paths_yaml(models))?;
            let mut command = Command::new(&launch.python);
            command
                .arg(&launch.main)
                .arg("--listen")
                .arg("127.0.0.1")
                .arg("--port")
                .arg(port.to_string())
                .arg("--disable-auto-launch");
            if let Some(base) = &launch.base {
                command.arg("--base-directory").arg(base);
            }
            if let Some(front_end) = &launch.front_end {
                command.arg("--front-end-root").arg(front_end);
            }
            command.arg("--extra-model-paths-config").arg(&yaml);
            if let Some(directory) = launch.main.parent() {
                command.current_dir(directory);
            }
            Ok(command)
        }
        AppKind::Forge => {
            let script = launch_of(kind, home).ok_or_else(|| Error::new("appMissing"))?;
            let args = forge_arguments(port, &paths.components().join("forge-models"), models);
            let mut command = if cfg!(windows) && script.extension().is_some_and(|ext| ext == "bat")
            {
                let mut command = Command::new("cmd");
                command.arg("/C").arg(&script);
                command
            } else if script.extension().is_some_and(|ext| ext == "py") {
                let python = python_near(&script).unwrap_or_else(|| PathBuf::from("python"));
                let mut command = Command::new(python);
                command.arg(&script);
                command
            } else {
                Command::new(&script)
            };
            command.args(&args);
            if let Some(directory) = script.parent() {
                command.current_dir(directory);
            }
            Ok(command)
        }
    }
}

/// A newer release of a copy this section installed.
pub fn check_update(net: &Net, app: &LocalApp, kind: AppKind) -> Result<UpdateInfo> {
    if app.origin != AppOrigin::Ours {
        return Ok(UpdateInfo {
            owned: false,
            newer: false,
            release: String::new(),
            url: String::new(),
            bytes: 0,
            sha256: String::new(),
        });
    }
    let (repo, marker) = match kind {
        AppKind::Comfy if cfg!(windows) => (COMFY_REPO, "windows_portable_nvidia.7z"),
        AppKind::Comfy if std::env::consts::ARCH == "aarch64" => {
            return check_standalone(net, app);
        }
        AppKind::Comfy => return Ok(no_update(true)),
        AppKind::Forge => (FORGE_REPO, "webui_forge_cu124_torch24.7z"),
    };
    let value = net.get_json(repo, None, Some(Duration::from_secs(20)))?;
    let release = field(&value, &["tag_name"]);
    let asset = github_asset(&value, marker);
    let (url, bytes, sha256) = asset.unwrap_or((String::new(), 0, String::new()));
    let newer = release_is_newer(&app.release, &release)
        || (app.bytes > 0 && bytes > 0 && bytes != app.bytes);
    Ok(UpdateInfo {
        owned: true,
        newer,
        release,
        url,
        bytes,
        sha256,
    })
}

fn no_update(owned: bool) -> UpdateInfo {
    UpdateInfo {
        owned,
        newer: false,
        release: String::new(),
        url: String::new(),
        bytes: 0,
        sha256: String::new(),
    }
}

/// A newer `mac-mps` environment from the standalone catalog. The desktop
/// application's disk image is not an update: it does not contain ComfyUI.
fn check_standalone(net: &Net, app: &LocalApp) -> Result<UpdateInfo> {
    let value = net.get_json(STANDALONE_CATALOG, None, Some(Duration::from_secs(20)))?;
    let Some(offer) = standalone_offer(&value, "mac-mps") else {
        return Ok(no_update(true));
    };
    let sha256 = if offer.url == COMFY_MAC.url {
        COMFY_MAC.sha256.to_owned()
    } else {
        String::new()
    };
    let newer = release_is_newer(&app.release, &offer.tag)
        || (app.bytes > 0
            && offer.bytes > 0
            && offer.bytes != app.bytes
            && app.release != offer.tag);
    Ok(UpdateInfo {
        owned: true,
        newer,
        release: offer.tag,
        url: offer.url,
        bytes: offer.bytes,
        sha256,
    })
}

struct StandaloneOffer {
    tag: String,
    url: String,
    bytes: u64,
}

/// One catalog entry, or nothing when the names are not a single safe path segment.
fn standalone_offer(value: &Value, variant: &str) -> Option<StandaloneOffer> {
    let item = value.get(variant)?;
    let tag = item.get("tag")?.as_str()?;
    let file = item.get("file")?.as_str()?;
    let bytes = item.get("size")?.as_u64()?;
    let url = standalone_url(variant, tag, file)?;
    Some(StandaloneOffer {
        tag: tag.to_owned(),
        url,
        bytes,
    })
}

fn standalone_url(variant: &str, tag: &str, file: &str) -> Option<String> {
    if !path_segment(variant) || !path_segment(tag) || !path_segment(file) {
        return None;
    }
    if !ends_ignore(file, ".tar.gz") && !ends_ignore(file, ".7z") {
        return None;
    }
    Some(format!("{STANDALONE_BASE}/{variant}/{tag}/{file}"))
}

fn path_segment(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|symbol| {
            symbol.is_ascii_alphanumeric() || symbol == '.' || symbol == '-' || symbol == '_'
        })
}

fn ends_ignore(text: &str, suffix: &str) -> bool {
    text.len() >= suffix.len() && text[text.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

fn archive_kind(url: &str) -> Result<&'static str> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    if ends_ignore(path, ".tar.gz") {
        Ok("tar.gz")
    } else if ends_ignore(path, ".7z") {
        Ok("7z")
    } else if ends_ignore(path, ".dmg") {
        Ok("dmg")
    } else {
        Err(Error::new("badArchive").detail(path))
    }
}

fn github_asset(value: &Value, marker: &str) -> Option<(String, u64, String)> {
    let asset = value
        .get("assets")?
        .as_array()?
        .iter()
        .find(|asset| field(asset, &["name"]).contains(marker))?;
    let url = field(asset, &["browser_download_url"]);
    if url.is_empty() {
        return None;
    }
    let digest = field(asset, &["digest"]);
    let sha = digest.strip_prefix("sha256:").unwrap_or("").to_owned();
    Some((
        url,
        asset.get("size").and_then(Value::as_u64).unwrap_or(0),
        sha,
    ))
}

/// Downloads the release `check_update` found into the same folder as an install.
pub fn install_update(
    net: &Net,
    paths: &Paths,
    kind: AppKind,
    info: &UpdateInfo,
    home: &str,
    port: u16,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &CancelToken,
) -> Result<LocalApp> {
    if !info.owned || info.url.is_empty() {
        return Err(Error::new("noArchive").with("id", kind.name()));
    }
    let folder = chosen_folder(paths, kind, Path::new(home))?;
    if folder.exists() {
        fs::remove_dir_all(&folder)?;
    }
    fs::create_dir_all(&folder)?;
    let extension = archive_kind(&info.url)?;
    let archive_path = paths
        .temp()
        .join(format!("{}-update.{extension}", kind.name()));
    let total = info.bytes.max(1);
    let mut report = |have: u64| progress(have, total);
    let bytes = (info.bytes > 0).then_some(info.bytes);
    let sha = (!info.sha256.is_empty()).then_some(info.sha256.as_str());
    net.download_sha256(&info.url, &archive_path, bytes, sha, &mut report, cancel)?;
    let stored = fs::metadata(&archive_path).map_or(info.bytes, |meta| meta.len());
    unpack_archive(&archive_path, &folder, extension, cancel)?;
    let _ = fs::remove_file(&archive_path);
    let ready = match kind {
        AppKind::Comfy => comfy_main(&folder).is_some(),
        AppKind::Forge => launch_of(kind, &folder).is_some(),
    };
    if !ready {
        return Err(Error::new("badArchive").detail("the program was not in the archive"));
    }
    if kind == AppKind::Comfy {
        prepare_standalone(&folder)?;
    }
    Ok(LocalApp {
        home: folder.display().to_string(),
        origin: AppOrigin::Ours,
        release: info.release.clone(),
        bytes: stored,
        port,
    })
}

/// Files of one kind already in the shared folders, by file name.
pub fn installed_names(models: &ModelLibrary, kind: ModelKind) -> Vec<String> {
    let mut names = Vec::new();
    for folder in models.of(kind) {
        let Ok(entries) = fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                names.push(name.to_ascii_lowercase());
            }
        }
    }
    names
}

pub fn search_models(
    net: &Net,
    apps: &LocalApps,
    source: SearchSource,
    text: &str,
    kind: ModelKind,
    sort: &str,
    period: &str,
    base_model: &str,
    hide_installed: bool,
    cursor: &str,
) -> Result<SearchPage> {
    let mut page = browse::search(
        net,
        &SearchQuery {
            source,
            text: text.to_owned(),
            kind,
            sort: sort.to_owned(),
            period: period.to_owned(),
            base_model: base_model.to_owned(),
            show_nsfw: apps.show_nsfw,
            cursor: cursor.to_owned(),
        },
    )?;
    for hit in &mut page.hits {
        hit.installed = installed_path(&apps.models, kind, hit);
    }
    if hide_installed {
        page.hits.retain(|hit| hit.installed.is_empty());
    }
    Ok(page)
}

/// The file of this result that is already in a shared folder, if there is one.
fn installed_path(models: &ModelLibrary, kind: ModelKind, hit: &ModelHit) -> String {
    let mut names = vec![hit.file_name.as_str()];
    for file in &hit.files {
        if !names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&file.file_name))
        {
            names.push(file.file_name.as_str());
        }
    }
    for folder in models.of(kind) {
        for name in &names {
            if name.is_empty() {
                continue;
            }
            let path = Path::new(folder).join(name);
            if path.is_file() {
                return native_path(&path);
            }
        }
    }
    String::new()
}

/// Downloads one search result into the first folder of its kind.
pub fn download_model(
    net: &Net,
    apps: &LocalApps,
    mut hit: ModelHit,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &CancelToken,
) -> Result<PathBuf> {
    if hit.url.contains("huggingface.co/api/models/") {
        let value = net.get_json(&hit.url, None, None)?;
        let kind = hit.kind;
        hit = browse::huggingface_file(&value).ok_or_else(|| Error::new("badResponse"))?;
        hit.kind = kind;
    }
    let folders = apps.models.of(hit.kind);
    let folder = folders
        .first()
        .map(PathBuf::from)
        .ok_or_else(|| Error::new("noModelFolder"))?;
    fs::create_dir_all(&folder)?;
    let target = folder.join(&hit.file_name);
    if !hit.sha256.is_empty()
        && target.is_file()
        && net::verify_sha256(&target, &hit.sha256, cancel)?
    {
        return Ok(target);
    }
    let total = hit.bytes.max(1);
    let mut report = |have: u64| progress(have, total);
    let bytes = (hit.bytes > 0).then_some(hit.bytes);
    let sha = (!hit.sha256.is_empty()).then_some(hit.sha256.as_str());
    // A stored CivitAI key is sent only on that host. Errors keep the address
    // without the key, so a failure cannot show it.
    let url = civitai_download_url(&hit.url);
    net.download_sha256(&url, &target, bytes, sha, &mut report, cancel)
        .map_err(|error| hide_download_key(error, &url, &hit.url))?;
    Ok(target)
}

/// A failed download must not show the key that was added to the address.
fn hide_download_key(mut error: Error, fetched: &str, shown: &str) -> Error {
    let token = fetched
        .split_once("token=")
        .map_or("", |(_, rest)| rest.split(['&', '#']).next().unwrap_or(""));
    for value in error.params.values_mut() {
        if fetched != shown {
            *value = value.replace(fetched, shown);
        }
        if !token.is_empty() {
            *value = value.replace(token, "token");
        }
    }
    error
}

/// Adds the stored CivitAI key to a download on that site. Other addresses
/// are returned unchanged.
fn civitai_download_url(url: &str) -> String {
    let Ok(mut parsed) = url::Url::parse(url) else {
        return url.to_owned();
    };
    let Some(host) = parsed.host_str() else {
        return url.to_owned();
    };
    if host != "civitai.com" && !host.ends_with(".civitai.com") {
        return url.to_owned();
    }
    if parsed.query_pairs().any(|(name, _)| name == "token") {
        return url.to_owned();
    }
    let Some(token) = crate::secrets::get("civitai.com") else {
        return url.to_owned();
    };
    if token.is_empty() {
        return url.to_owned();
    }
    parsed.query_pairs_mut().append_pair("token", &token);
    parsed.to_string()
}

/// Model files in the shared checkpoint folders and beside the chosen file.
pub fn checkpoint_files(models: &ModelLibrary, chosen: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut folders: Vec<PathBuf> = models
        .checkpoints
        .iter()
        .map(PathBuf::from)
        .filter(|folder| folder.is_dir())
        .collect();
    if let Some(parent) = Path::new(chosen).parent() {
        if parent.is_dir() {
            folders.push(parent.to_path_buf());
        }
    }
    for folder in folders {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let extension = path
                .extension()
                .and_then(|extension| extension.to_str())
                .map_or_default(str::to_ascii_lowercase);
            if matches!(extension.as_str(), "safetensors" | "gguf" | "ckpt" | "pth")
                && path.is_file()
            {
                files.push(path);
            }
        }
    }
    files.sort();
    files.dedup();
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_outside_civitai_keeps_its_address() {
        let url = "https://huggingface.co/org/model/resolve/main/file.onnx";
        assert_eq!(civitai_download_url(url), url);
    }

    #[test]
    fn a_failed_download_does_not_show_the_key() {
        let fetched = "https://civitai.com/api/download/models/1?token=secret-key";
        let error = Error::new("network")
            .with("url", fetched)
            .detail(format!("failed {fetched}"));
        let clean = hide_download_key(error, fetched, "https://civitai.com/api/download/models/1");
        let text = format!("{clean:?}");
        assert!(!text.contains("secret-key"));
        assert!(text.contains("https://civitai.com/api/download/models/1"));
    }

    #[test]
    fn an_installed_file_is_found_by_any_of_its_names() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("sharp.onnx"), b"model").unwrap();
        let models = ModelLibrary {
            upscale: vec![folder.path().display().to_string()],
            ..ModelLibrary::default()
        };
        let hit = ModelHit {
            source: SearchSource::OpenModelDb,
            name: String::from("Sharp"),
            kind: ModelKind::Upscale,
            file_name: String::from("sharp.pth"),
            url: String::new(),
            bytes: 0,
            sha256: String::new(),
            base_model: String::new(),
            previews: Vec::new(),
            page: String::new(),
            files: vec![crate::browse::ModelFile {
                file_name: String::from("sharp.onnx"),
                url: String::new(),
                bytes: 0,
                sha256: String::new(),
                format: String::from("onnx"),
            }],
            installed: String::new(),
        };
        let path = installed_path(&models, ModelKind::Upscale, &hit);
        assert!(path.ends_with("sharp.onnx"));
        let missing = ModelHit {
            file_name: String::from("other.pth"),
            files: Vec::new(),
            ..hit
        };
        assert!(installed_path(&models, ModelKind::Upscale, &missing).is_empty());
    }

    #[test]
    fn a_later_release_is_newer_and_a_word_is_not() {
        assert!(release_is_newer("v0.45.0", "v0.46.0"));
        assert!(!release_is_newer("v0.46.0", "v0.46.0"));
        assert!(!release_is_newer("v0.46.0", "latest"));
        assert!(!release_is_newer("", "v0.1.0"));
    }

    #[test]
    fn the_comfy_file_lists_every_folder() {
        let models = ModelLibrary {
            checkpoints: vec![String::from("D:/checkpoints"), String::from("E:/more")],
            loras: vec![String::from("D:/lora")],
            ..ModelLibrary::default()
        };
        let yaml = comfy_paths_yaml(&models);
        assert!(yaml.contains("checkpoints: |"));
        assert!(yaml.contains("D:/checkpoints"));
        assert!(yaml.contains("E:/more"));
        assert!(yaml.contains("loras: |"));
        assert!(!yaml.contains("vae:"));
    }

    #[test]
    fn a_new_model_folder_makes_the_list_of_a_running_comfyui_stale() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let mut models = ModelLibrary {
            vaes: vec![String::from("D:/vae")],
            ..ModelLibrary::default()
        };
        // ComfyUI was never started here: there is nothing to compare with.
        assert!(!comfy_paths_stale(&paths, &models));
        let file = comfy_paths_file(&paths);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, comfy_paths_yaml(&models)).unwrap();
        assert!(!comfy_paths_stale(&paths, &models));
        models.vaes.push(String::from("E:/kits/vae"));
        assert!(comfy_paths_stale(&paths, &models));
        assert_eq!(comfy_folder_name(ModelKind::Clips), "text_encoders");
        assert_eq!(
            comfy_folder_name(ModelKind::Interpolation),
            "frame_interpolation"
        );
    }

    #[test]
    fn one_forge_folder_is_passed_through() {
        let folder = tempfile::tempdir().unwrap();
        let models = ModelLibrary {
            checkpoints: vec![folder.path().display().to_string()],
            ..ModelLibrary::default()
        };
        let args = forge_arguments(7860, Path::new("unused"), &models);
        assert_eq!(args[0], "--api");
        assert!(args.iter().any(|arg| arg == "--ckpt-dir"));
        assert!(args
            .iter()
            .any(|arg| arg == &folder.path().display().to_string()));
        assert!(!args.iter().any(|arg| arg == "--lora-dir"));
    }

    #[test]
    fn the_library_file_names_the_folder() {
        assert_eq!(
            library_path(r#"{"libraryPath":"D:/Matrix"}"#).as_deref(),
            Some("D:/Matrix")
        );
        assert_eq!(library_path("{}"), None);
    }

    #[test]
    fn a_stability_package_and_its_models_are_offered() {
        let library = tempfile::tempdir().unwrap();
        fs::create_dir_all(library.path().join("Models").join("StableDiffusion")).unwrap();
        fs::create_dir_all(library.path().join("Models").join("Lora")).unwrap();
        fs::create_dir_all(library.path().join("Packages").join("ComfyUI")).unwrap();
        let settings = serde_json::json!({
            "installedPackages": [{
                "packageName": "ComfyUI",
                "libraryPath": "Packages/ComfyUI"
            }]
        });
        let offer = offer_at(library.path(), &settings);
        assert!(offer.comfy.ends_with("ComfyUI"));
        assert!(offer.forge.is_empty());
        assert_eq!(offer.models.checkpoints.len(), 1);
        assert_eq!(offer.models.loras.len(), 1);
    }

    #[test]
    fn the_studio_is_told_how_its_generator_stands() {
        assert_eq!(service_state(true, false, true), ServiceState::Ready);
        assert_eq!(service_state(true, true, false), ServiceState::Ready);
        assert_eq!(service_state(false, true, false), ServiceState::Starting);
        assert_eq!(service_state(false, false, true), ServiceState::Stopped);
        assert_eq!(service_state(false, false, false), ServiceState::Missing);
        let host = Host::default();
        let apps = LocalApps::default();
        let far = host.service(
            &Net::new(),
            &apps,
            AppKind::Comfy,
            "http://192.168.1.20:8188",
        );
        assert_eq!(far, Service::remote());
    }

    #[test]
    fn stopping_a_program_we_did_not_start_is_refused() {
        let host = Host::default();
        let error = host.stop(AppKind::Comfy).unwrap_err();
        assert_eq!(error.code, "appNotOurs");
    }

    #[test]
    fn the_windows_comfy_archive_is_pinned() {
        assert_eq!(COMFY_WINDOWS.sha256.len(), 64);
        assert_ne!(COMFY_WINDOWS.bytes, 0);
    }

    #[test]
    fn the_mac_archive_is_the_standalone_environment() {
        assert_eq!(COMFY_MAC.bytes, 810_109_512);
        assert_eq!(
            COMFY_MAC.sha256,
            "38c6647f558d739083d4a400ab261b7fbaf548b869f9820acb026b0899cb7ecb"
        );
        assert_eq!(COMFY_MAC.extension, "tar.gz");
        assert_eq!(COMFY_MAC.release, "v0.42.1-env1");
        assert!(COMFY_MAC
            .url
            .ends_with("/mac-mps/v0.42.1-env1/comfyui-standalone-mac-mps-v0.42.1-env1.tar.gz"));
        assert!(release_is_newer("v0.42.1-env1", "v0.42.1-env2"));
        assert!(!release_is_newer("v0.42.1-env1", "v0.42.1"));
    }

    #[test]
    fn the_standalone_catalog_url_stays_inside_the_catalog() {
        let value = serde_json::json!({
            "mac-mps": {
                "tag": "v0.42.1-env1",
                "file": "comfyui-standalone-mac-mps-v0.42.1-env1.tar.gz",
                "size": 810_109_512_u64
            }
        });
        let offer = standalone_offer(&value, "mac-mps").unwrap();
        assert_eq!(offer.url, COMFY_MAC.url);
        assert_eq!(offer.bytes, COMFY_MAC.bytes);
        assert!(standalone_offer(&value, "mac-intel").is_none());
        let escaped = serde_json::json!({
            "mac-mps": { "tag": "../x", "file": "a.tar.gz", "size": 1 }
        });
        assert!(standalone_offer(&escaped, "mac-mps").is_none());
        let shell = serde_json::json!({
            "mac-mps": { "tag": "v1", "file": "ComfyDesktop.dmg", "size": 1 }
        });
        assert!(standalone_offer(&shell, "mac-mps").is_none());
        assert_eq!(archive_kind(COMFY_MAC.url).unwrap(), "tar.gz");
        assert_eq!(
            archive_kind("https://example.com/program.7z?download=1").unwrap(),
            "7z"
        );
        assert!(archive_kind("https://example.com/program.zip").is_err());
    }

    #[test]
    fn a_data_folder_uses_the_desktop_program_and_keeps_its_models() {
        let data = tempfile::tempdir().unwrap();
        let code = tempfile::tempdir().unwrap();
        fs::create_dir_all(data.path().join("models").join("checkpoints")).unwrap();
        fs::create_dir_all(data.path().join("models").join("loras")).unwrap();
        fs::create_dir_all(data.path().join("user")).unwrap();
        fs::write(data.path().join("user").join("comfyui_8000.log"), "port").unwrap();
        fs::write(code.path().join("main.py"), "#").unwrap();
        fs::write(code.path().join("folder_paths.py"), "#").unwrap();
        let launch = resolve_comfy_at(data.path(), Some(code.path().join("main.py"))).unwrap();
        assert_eq!(launch.main, code.path().join("main.py"));
        assert_eq!(launch.base.as_deref(), Some(data.path()));
        assert_eq!(remembered_port(data.path()), Some(8000));
        let mut models = ModelLibrary::default();
        adopt_models(AppKind::Comfy, data.path(), &mut models);
        assert_eq!(models.checkpoints.len(), 1);
        assert_eq!(models.loras.len(), 1);
        assert!(models.vaes.is_empty());
    }

    #[test]
    fn the_desktop_interface_is_passed_when_it_is_shipped() {
        let code = tempfile::tempdir().unwrap();
        let main = code.path().join("main.py");
        fs::write(&main, "#").unwrap();
        assert_eq!(shipped_front_end(&main), None);
        let front = code.path().join("web_custom_versions").join("desktop_app");
        fs::create_dir_all(&front).unwrap();
        fs::write(front.join("index.html"), "<html>").unwrap();
        assert_eq!(shipped_front_end(&main), Some(front));
    }

    #[test]
    fn a_log_reads_as_a_terminal_left_it() {
        let lines = tidy_log(
            "\u{1b}[32mStarting\u{1b}[0m server\r\n 10%|#\r 50%|###\r100%|#####\nlast  \n\n",
        );
        assert_eq!(lines, ["Starting server", "100%|#####", "last"]);
    }

    #[test]
    fn a_long_log_shows_its_end_and_says_so() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("comfy.log");
        let mut text = (0..20_000)
            .map(|index| format!("line {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        text.push('\n');
        fs::write(&path, &text).unwrap();
        let log = log_at(&path);
        assert!(log.cut);
        assert_eq!(log.bytes, text.len() as u64);
        assert!(log.text.ends_with("line 19999"));
        assert!(log.text.lines().count() <= LOG_LINES);
        assert!(log.text.starts_with("line "));
        assert!(!log_at(&folder.path().join("none.log")).cut);
    }

    #[test]
    fn a_start_keeps_the_log_before_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("comfy.log");
        fs::write(&path, "first run\n").unwrap();
        keep_previous_log(&path);
        assert!(!path.exists());
        assert_eq!(
            fs::read_to_string(folder.path().join("comfy.prev.log")).unwrap(),
            "first run\n"
        );
        fs::write(&path, "second run\n").unwrap();
        keep_previous_log(&path);
        assert_eq!(
            fs::read_to_string(folder.path().join("comfy.prev.log")).unwrap(),
            "second run\n"
        );
    }

    #[test]
    fn the_start_line_names_the_program_and_quotes_a_path_with_a_space() {
        let mut command = Command::new("python.exe");
        command.arg("main.py").arg("C:/My Files/models");
        let header = launch_header(&command);
        assert!(header.starts_with("==== "));
        assert!(header.contains("> python.exe main.py \"C:/My Files/models\"\n"));
    }

    #[test]
    fn a_nested_main_py_is_not_the_program() {
        let root = tempfile::tempdir().unwrap();
        let nested = root
            .path()
            .join(".venv")
            .join("Lib")
            .join("site-packages")
            .join("dotenv");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("main.py"), "#").unwrap();
        fs::create_dir_all(root.path().join("models")).unwrap();
        fs::create_dir_all(root.path().join("user")).unwrap();
        assert!(comfy_main(root.path()).is_none());
        assert!(is_comfy_data(root.path()));
    }

    #[test]
    fn the_comfy_program_is_the_folder_with_its_paths() {
        let root = tempfile::tempdir().unwrap();
        let comfy = root.path().join("ComfyUI");
        fs::create_dir_all(&comfy).unwrap();
        fs::write(comfy.join("main.py"), "#").unwrap();
        fs::write(comfy.join("folder_paths.py"), "#").unwrap();
        assert_eq!(comfy_main(root.path()), Some(comfy.join("main.py")));
    }

    fn desktop_tree(home: &Path, python: bool) -> PathBuf {
        let code = home
            .join("ComfyUI.app")
            .join("Contents")
            .join("Resources")
            .join("ComfyUI");
        fs::create_dir_all(&code).unwrap();
        fs::write(code.join("main.py"), b"#").unwrap();
        fs::write(code.join("folder_paths.py"), b"#").unwrap();
        let name = if cfg!(windows) {
            "python.exe"
        } else {
            "python3"
        };
        let binary = code.parent().unwrap().join("python").join("bin").join(name);
        if python {
            fs::create_dir_all(binary.parent().unwrap()).unwrap();
            fs::write(&binary, b"").unwrap();
        }
        binary
    }

    #[test]
    fn a_desktop_bundle_starts_as_a_service() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("apps").join("comfy");
        let python = desktop_tree(&home, true);
        fs::write(home.join("ComfyDesktop.dmg"), b"left over").unwrap();
        let paths = Paths::at(root.path());
        let command = launch_command(
            AppKind::Comfy,
            &home,
            8188,
            &paths,
            &ModelLibrary::default(),
        )
        .unwrap();
        assert_eq!(command.get_program(), python.as_os_str());
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(args.iter().any(|arg| arg.ends_with("main.py")));
        assert!(args.contains(&String::from("--listen")));
        assert!(args.contains(&String::from("127.0.0.1")));
        assert!(args.contains(&String::from("--port")));
        assert!(args.contains(&String::from("8188")));
        assert_ne!(command.get_program(), "open");
        assert!(!home.join("ComfyDesktop.dmg").exists());
    }

    #[test]
    fn a_bundle_without_its_python_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("apps").join("comfy");
        let _ = desktop_tree(&home, false);
        let paths = Paths::at(root.path());
        let error = launch_command(
            AppKind::Comfy,
            &home,
            8188,
            &paths,
            &ModelLibrary::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, "appPythonMissing");
    }

    #[test]
    fn a_disk_image_alone_is_not_started_as_a_service() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("apps").join("comfy");
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("ComfyDesktop.dmg"), b"not an image").unwrap();
        assert!(program_found(AppKind::Comfy, &home));
        let paths = Paths::at(root.path());
        let error = launch_command(
            AppKind::Comfy,
            &home,
            8188,
            &paths,
            &ModelLibrary::default(),
        )
        .unwrap_err();
        assert!(error.code == "appMissing" || error.code == "badArchive");
    }

    fn standalone_tree(home: &Path, python: bool) -> PathBuf {
        let code = home.join("ComfyUI");
        fs::create_dir_all(&code).unwrap();
        fs::write(code.join("main.py"), b"# server").unwrap();
        fs::write(code.join("folder_paths.py"), b"#").unwrap();
        let decoy = home
            .join("standalone-env")
            .join("lib")
            .join("python3.13")
            .join("_pyrepl");
        fs::create_dir_all(&decoy).unwrap();
        fs::write(decoy.join("main.py"), b"# stdlib").unwrap();
        let binary = home.join("standalone-env").join("bin").join("python3");
        if python {
            fs::create_dir_all(binary.parent().unwrap()).unwrap();
            fs::write(&binary, b"").unwrap();
        }
        binary
    }

    fn launched(root: &Path, home: &Path) -> Command {
        launch_command(
            AppKind::Comfy,
            home,
            8188,
            &Paths::at(root),
            &ModelLibrary::default(),
        )
        .unwrap()
    }

    #[test]
    fn a_standalone_environment_starts_its_own_python() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("apps").join("comfy");
        let python = standalone_tree(&home, true);
        let command = launched(root.path(), &home);
        assert_eq!(command.get_program(), python.as_os_str());
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(args
            .iter()
            .any(|arg| arg.ends_with("ComfyUI/main.py") || arg.ends_with("ComfyUI\\main.py")));
        assert!(args.iter().all(|arg| !arg.contains("_pyrepl")));
        assert!(args.contains(&String::from("--listen")));
        assert!(args.contains(&String::from("127.0.0.1")));
    }

    #[test]
    fn the_environment_beside_the_program_folder_is_used() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("apps").join("comfy");
        let python = standalone_tree(&home, true);
        let command = launched(root.path(), &home.join("ComfyUI"));
        assert_eq!(command.get_program(), python.as_os_str());
    }

    #[test]
    fn a_versioned_interpreter_is_used_when_its_link_is_missing() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("apps").join("comfy");
        let _ = standalone_tree(&home, false);
        let binary = home.join("standalone-env").join("bin").join("python3.13");
        fs::create_dir_all(binary.parent().unwrap()).unwrap();
        fs::write(&binary, b"").unwrap();
        let command = launched(root.path(), &home);
        assert_eq!(command.get_program(), binary.as_os_str());
    }

    #[test]
    fn a_python_inside_the_library_is_not_the_interpreter() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("apps").join("comfy");
        let _ = standalone_tree(&home, false);
        let library = home.join("standalone-env").join("lib").join("python3.13");
        fs::write(library.join("python3"), b"").unwrap();
        let error = launch_command(
            AppKind::Comfy,
            &home,
            8188,
            &Paths::at(root.path()),
            &ModelLibrary::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, "appPythonMissing");
    }

    #[test]
    fn a_checkout_without_an_environment_uses_the_system_python() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("apps").join("comfy");
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("main.py"), b"#").unwrap();
        fs::write(home.join("folder_paths.py"), b"#").unwrap();
        let command = launched(root.path(), &home);
        let name = Path::new(command.get_program())
            .file_name()
            .unwrap_or(command.get_program())
            .to_string_lossy();
        assert!(name == "python" || name == "python.exe" || name == "python3");
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(args.iter().any(|arg| arg.ends_with("main.py")));
        assert!(args.iter().all(|arg| !arg.contains("_pyrepl")));
    }

    #[test]
    fn a_desktop_application_without_comfyui_is_not_a_damaged_archive() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("apps").join("comfy");
        let bootstrap = home
            .join("Comfy Desktop.app")
            .join("Contents")
            .join("Resources")
            .join("bootstrap-python")
            .join("bin");
        fs::create_dir_all(&bootstrap).unwrap();
        fs::write(bootstrap.join("uv"), b"").unwrap();
        let repl = bootstrap
            .parent()
            .unwrap()
            .join("lib")
            .join("python3.13")
            .join("_pyrepl");
        fs::create_dir_all(&repl).unwrap();
        fs::write(repl.join("main.py"), b"#").unwrap();
        let error = launch_command(
            AppKind::Comfy,
            &home,
            8188,
            &Paths::at(root.path()),
            &ModelLibrary::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, "desktopShell");
    }

    fn tar_bytes(
        fill: impl FnOnce(&mut tar::Builder<flate2::write::GzEncoder<Vec<u8>>>),
    ) -> Vec<u8> {
        let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut builder = tar::Builder::new(encoder);
        fill(&mut builder);
        builder.into_inner().unwrap().finish().unwrap()
    }

    fn tar_file(
        builder: &mut tar::Builder<flate2::write::GzEncoder<Vec<u8>>>,
        name: &str,
        bytes: &[u8],
        mode: u32,
    ) {
        let mut header = tar::Header::new_gnu();
        header.set_mode(mode);
        header.set_size(bytes.len() as u64);
        header.set_cksum();
        builder.append_data(&mut header, name, bytes).unwrap();
    }

    #[test]
    fn a_tar_gz_keeps_the_program_and_refuses_a_path_outside() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("out");
        fs::create_dir_all(&folder).unwrap();
        let bytes = tar_bytes(|builder| {
            tar_file(builder, "ComfyUI/main.py", b"# server", 0o644);
            tar_file(builder, "ComfyUI/folder_paths.py", b"#", 0o644);
            tar_file(builder, "standalone-env/bin/python3.13", b"python", 0o755);
            tar_file(
                builder,
                "standalone-env/lib/python3.13/_pyrepl/main.py",
                b"# stdlib",
                0o644,
            );
            let mut link = tar::Header::new_gnu();
            link.set_entry_type(tar::EntryType::Symlink);
            link.set_mode(0o755);
            link.set_size(0);
            builder
                .append_link(&mut link, "standalone-env/bin/python3", "python3.13")
                .unwrap();
        });
        let archive = root.path().join("env.tar.gz");
        fs::write(&archive, bytes).unwrap();
        unpack_tar_gz(&archive, &folder, &CancelToken::new()).unwrap();
        let main = comfy_main(&folder).unwrap();
        assert!(main.ends_with("ComfyUI/main.py") || main.ends_with("ComfyUI\\main.py"));
        let python = standalone_python(&folder).unwrap();
        assert!(
            python.ends_with("python3") || python.ends_with("python3.13"),
            "{}",
            python.display()
        );
        #[cfg(unix)]
        {
            let mode = fs::metadata(folder.join("standalone-env/bin/python3.13"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o111, 0o111);
        }

        assert!(safe_join(folder.as_path(), Path::new("../escape.txt")).is_none());
        assert!(safe_join(folder.as_path(), Path::new("/etc/passwd")).is_none());
        assert!(safe_join(folder.as_path(), Path::new("ComfyUI/main.py")).is_some());
        let bad = root.path().join("bad.tar.gz");
        fs::write(&bad, hostile_tar_gz("../escape.txt", b"no")).unwrap();
        let error = unpack_tar_gz(&bad, &folder, &CancelToken::new()).unwrap_err();
        assert_eq!(error.code, "badArchive");
        assert!(!root.path().join("escape.txt").exists());
    }

    /// A tar the archive builder itself refuses to write: the name contains `..`.
    fn hostile_tar_gz(name: &str, bytes: &[u8]) -> Vec<u8> {
        let mut header = [0u8; 512];
        assert!(name.len() < 100);
        header[..name.len()].copy_from_slice(name.as_bytes());
        let put = |header: &mut [u8], offset: usize, width: usize, value: u64| {
            let text = format!("{value:0width$o}", width = width - 1);
            header[offset..offset + text.len()].copy_from_slice(text.as_bytes());
        };
        put(&mut header, 100, 8, 0o644);
        put(&mut header, 124, 12, bytes.len() as u64);
        header[156] = b'0';
        header[148..156].fill(b' ');
        let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        let checksum = format!("{sum:06o}\0 ");
        header[148..156].copy_from_slice(checksum.as_bytes());
        let mut raw = header.to_vec();
        raw.extend_from_slice(bytes);
        let pad = (512 - (bytes.len() % 512)) % 512;
        raw.extend(std::iter::repeat_n(0u8, pad + 1024));
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&raw).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn a_mount_point_is_read_from_the_disk_image_list() {
        let text = "<key>mount-point</key>\n<string>/Volumes/ComfyUI Desktop</string>";
        assert_eq!(
            mount_point_from_plist(text),
            Some(PathBuf::from("/Volumes/ComfyUI Desktop"))
        );
        assert!(mount_point_from_plist("<plist></plist>").is_none());
    }

    #[test]
    fn an_empty_choice_uses_the_service_folder() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::at(root.path());
        let folder = chosen_folder(&paths, AppKind::Comfy, Path::new("")).unwrap();
        assert_eq!(folder, paths.components().join("comfyui"));
        let error = chosen_folder(&paths, AppKind::Comfy, Path::new("comfy")).unwrap_err();
        assert_eq!(error.code, "badArguments");
    }

    #[test]
    fn an_empty_folder_does_not_need_replacing() {
        let root = tempfile::tempdir().unwrap();
        let empty = root.path().join("empty");
        fs::create_dir_all(&empty).unwrap();
        assert!(!folder_occupied(&empty));
        fs::write(empty.join("file"), b"x").unwrap();
        assert!(folder_occupied(&empty));
        assert!(!folder_occupied(&root.path().join("missing")));
    }

    #[test]
    fn an_install_fills_empty_model_folders_and_keeps_ones_already_set() {
        let root = tempfile::tempdir().unwrap();
        let program = root.path().join("ComfyUI");
        fs::create_dir_all(&program).unwrap();
        fs::write(program.join("main.py"), b"print('comfy')").unwrap();
        fs::write(program.join("folder_paths.py"), b"").unwrap();
        let mut empty = ModelLibrary::default();
        fill_empty_model_folders(AppKind::Comfy, root.path(), &mut empty);
        let checkpoints = program.join("models").join("checkpoints");
        assert!(checkpoints.is_dir());
        assert_eq!(empty.checkpoints, vec![native_path(&checkpoints)]);
        assert_eq!(empty.vaes.len(), 1);
        let kept = String::from("D:/mine/checkpoints");
        let mut filled = ModelLibrary {
            checkpoints: vec![kept.clone()],
            ..ModelLibrary::default()
        };
        fill_empty_model_folders(AppKind::Comfy, root.path(), &mut filled);
        assert_eq!(filled.checkpoints, vec![kept]);
        assert_eq!(filled.loras.len(), 1);
    }

    /// The archive the Mac install button downloads. This runs in CI on purpose:
    /// a handshake the program cannot finish fails the build, and so does an
    /// archive that does not unpack into ComfyUI and its Python.
    #[test]
    fn the_pinned_mac_archive_downloads_and_installs() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::at(root.path().join("data"));
        fs::create_dir_all(paths.temp()).unwrap();
        let archive = paths.temp().join("comfy-mac.tar.gz");
        let net = Net::new();
        let cancel = CancelToken::new();
        let mut downloaded = false;
        let mut last = String::new();
        for _ in 0..2 {
            let mut progress = |_: u64| {};
            match net.download_sha256(
                COMFY_MAC.url,
                &archive,
                Some(COMFY_MAC.bytes),
                Some(COMFY_MAC.sha256),
                &mut progress,
                &cancel,
            ) {
                Ok(()) => {
                    downloaded = true;
                    break;
                }
                Err(error) => last = error.to_string(),
            }
        }
        assert!(
            downloaded,
            "could not download the pinned ComfyUI archive: {last}"
        );
        let folder = root.path().join("install");
        fs::create_dir_all(&folder).unwrap();
        unpack_archive(&archive, &folder, COMFY_MAC.extension, &cancel)
            .unwrap_or_else(|error| panic!("could not unpack the pinned ComfyUI archive: {error}"));
        let _ = fs::remove_file(&archive);
        let launch = resolve_comfy(&folder)
            .unwrap_or_else(|| panic!("the archive did not contain ComfyUI and its Python"));
        assert!(launch.main.is_file());
        assert!(launch.python.is_file());
        let mut models = ModelLibrary::default();
        fill_empty_model_folders(AppKind::Comfy, &folder, &mut models);
        assert!(
            models
                .checkpoints
                .iter()
                .any(|path| !path.trim().is_empty()),
            "an empty checkpoint folder stayed empty after install"
        );
        #[cfg(target_os = "macos")]
        comfy_server_starts(&folder, &paths);
    }

    /// The Windows install button's archive. It has to reach the ready line on
    /// this machine, or the release does not go out.
    #[cfg(windows)]
    #[test]
    fn the_pinned_windows_archive_starts() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::at(root.path().join("data"));
        fs::create_dir_all(paths.temp()).unwrap();
        let archive = paths.temp().join("comfy-windows.7z");
        let net = Net::new();
        let cancel = CancelToken::new();
        let mut downloaded = false;
        let mut last = String::new();
        for _ in 0..2 {
            let mut progress = |_: u64| {};
            match net.download_sha256(
                COMFY_WINDOWS.url,
                &archive,
                Some(COMFY_WINDOWS.bytes),
                Some(COMFY_WINDOWS.sha256),
                &mut progress,
                &cancel,
            ) {
                Ok(()) => {
                    downloaded = true;
                    break;
                }
                Err(error) => last = error.to_string(),
            }
        }
        assert!(
            downloaded,
            "could not download the pinned Windows ComfyUI archive: {last}"
        );
        let folder = root.path().join("install");
        fs::create_dir_all(&folder).unwrap();
        unpack_archive(&archive, &folder, COMFY_WINDOWS.extension, &cancel).unwrap_or_else(
            |error| panic!("could not unpack the pinned Windows ComfyUI archive: {error}"),
        );
        let _ = fs::remove_file(&archive);
        comfy_server_starts(&folder, &paths);
    }

    fn comfy_server_starts(home: &Path, paths: &Paths) {
        use std::io::{BufRead, BufReader};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::Instant;

        prepare_standalone(home)
            .unwrap_or_else(|error| panic!("could not prepare ComfyUI: {error}"));
        let models = ModelLibrary::default();
        let port = 39721u16;
        let mut command = launch_command(AppKind::Comfy, home, port, paths, &models)
            .unwrap_or_else(|error| panic!("could not build the ComfyUI command: {error}"));
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("PYTHONUNBUFFERED", "1");
        // The Windows builder has no video card. The NVIDIA build crashes
        // while asking CUDA for a device, so the test stays on the processor.
        #[cfg(windows)]
        command.arg("--cpu");
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command
            .spawn()
            .unwrap_or_else(|error| panic!("could not start ComfyUI: {error}"));
        let log = Arc::new(Mutex::new(String::new()));
        let ready = Arc::new(AtomicBool::new(false));
        let watch = |stream: Box<dyn std::io::Read + Send>| {
            let log = Arc::clone(&log);
            let ready = Arc::clone(&ready);
            std::thread::spawn(move || {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    if line.contains("To see the GUI") {
                        ready.store(true, Ordering::SeqCst);
                    }
                    let mut saved = log
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if saved.len() < 16_000 {
                        saved.push_str(&line);
                        saved.push('\n');
                    }
                }
            });
        };
        if let Some(stream) = child.stdout.take() {
            watch(Box::new(stream));
        }
        if let Some(stream) = child.stderr.take() {
            watch(Box::new(stream));
        }
        let deadline = Instant::now() + Duration::from_secs(600);
        let outcome = loop {
            if ready.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_secs(2));
                break match child.try_wait() {
                    Ok(None) => Ok(()),
                    Ok(Some(status)) => {
                        Err(format!("ComfyUI exited {status} after announcing the GUI"))
                    }
                    Err(error) => Err(error.to_string()),
                };
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    break Err(format!("ComfyUI exited {status} before it was ready"));
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(250));
                }
                Ok(None) => break Err(String::from("ComfyUI did not start within 10 minutes")),
                Err(error) => break Err(error.to_string()),
            }
        };
        stop_child(&mut child);
        if let Err(error) = outcome {
            let saved = log
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            panic!("{error}\n{saved}");
        }
    }

    #[test]
    fn removing_a_copy_deletes_its_folder_and_its_log() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::at(root.path().join("data"));
        let home = root.path().join("outside").join("ComfyUI");
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("main.py"), b"#").unwrap();
        fs::create_dir_all(paths.logs()).unwrap();
        let log = log_path(&paths, AppKind::Comfy);
        fs::write(&log, b"hello").unwrap();
        fs::write(log.with_extension("prev.log"), b"old").unwrap();
        let mut models = ModelLibrary {
            checkpoints: vec![home
                .join("models")
                .join("checkpoints")
                .display()
                .to_string()],
            loras: vec![String::from("D:/kept")],
            ..ModelLibrary::default()
        };
        drop_models_inside(&mut models, &home);
        assert!(models.checkpoints.is_empty());
        assert_eq!(models.loras, vec![String::from("D:/kept")]);
        remove_copy(&paths, AppKind::Comfy, &home).unwrap();
        assert!(!home.exists());
        assert!(!log.exists());
        assert!(!log.with_extension("prev.log").exists());
        let error = remove_copy(&paths, AppKind::Comfy, root.path()).unwrap_err();
        assert_eq!(error.code, "badArguments");
    }
}
