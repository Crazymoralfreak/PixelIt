//! ComfyUI and Forge: install, start, stop, update and model search.
//!
//! A download happens only when a button asks for it. A process this section
//! did not start is left running.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use serde_json::json;
use tauri::Emitter;

use pixelit_ai::browse::{self, ModelHit};
use pixelit_ai::{apps, kits, AppKind, ModelKind, SearchSource};
use pixelit_core::{Error, Result};
use pixelit_engine::{JobContext, Lane};

use super::CoreState;
use crate::app::Core;

fn parse_kind(text: &str) -> Result<AppKind> {
    AppKind::parse(text).ok_or_else(|| Error::new("badArguments").with("name", text))
}

fn model_kind(text: &str) -> Result<ModelKind> {
    ModelKind::parse(text).ok_or_else(|| Error::new("badArguments").with("name", text))
}

fn parse_source(text: &str) -> Result<SearchSource> {
    SearchSource::parse(text).ok_or_else(|| Error::new("badArguments").with("name", text))
}

fn remember_address(core: &Core, app: AppKind) {
    let mut settings = core.ai.settings();
    let port = settings.apps.of(app).port;
    let url = format!("http://127.0.0.1:{port}");
    match app {
        AppKind::Comfy => settings.generation.comfy_url = url,
        AppKind::Forge => settings.generation.forge_url = url,
    }
    let _ = core.ai.set_settings(settings);
}

#[tauri::command(async)]
pub fn apps_status(core: CoreState<'_>) -> apps::AppsStatus {
    if core.ai.link_saved_apps() {
        let _ = core.app().emit("ai:changed", ());
    }
    core.ai
        .apps_host
        .status(core.ai.net(), core.ai.paths(), &core.ai.settings().apps)
}

/// The end of what the program wrote since its last start.
#[tauri::command(async)]
pub fn apps_log(core: CoreState<'_>, kind: String) -> Result<apps::AppLog> {
    Ok(apps::read_log(core.ai.paths(), parse_kind(&kind)?))
}

#[tauri::command(async)]
pub fn apps_log_clear(core: CoreState<'_>, kind: String) -> Result<()> {
    apps::clear_log(core.ai.paths(), parse_kind(&kind)?)
}

#[tauri::command(async)]
pub fn apps_set_home(core: CoreState<'_>, kind: String, home: String) -> Result<()> {
    let kind = parse_kind(&kind)?;
    core.ai.set_app_home(kind, home)?;
    let _ = core.app().emit("ai:changed", ());
    Ok(())
}

#[tauri::command(async)]
pub fn apps_use_stability(core: CoreState<'_>, kind: String) -> Result<()> {
    core.ai.use_stability(parse_kind(&kind)?)?;
    let _ = core.app().emit("ai:changed", ());
    Ok(())
}

#[tauri::command(async)]
pub fn apps_fill_models(core: CoreState<'_>) -> Result<()> {
    core.ai.fill_model_folders()?;
    let _ = core.app().emit("ai:changed", ());
    Ok(())
}

#[tauri::command(async)]
pub fn apps_install(core: CoreState<'_>, kind: String, home: String, replace: bool) -> Result<u64> {
    core.ensure_not_updating()?;
    let kind = parse_kind(&kind)?;
    let folder = apps::chosen_folder(core.ai.paths(), kind, Path::new(&home))?;
    if !replace && apps::folder_occupied(&folder) {
        return Err(Error::new("folderNotEmpty").with("path", folder.display()));
    }
    let core = Arc::clone(core.inner());
    Ok(core
        .engine
        .jobs
        .spawn_once("install", kind.name(), Lane::Io, {
            let core = Arc::clone(&core);
            move |job: &JobContext| {
                let _ = core.ai.apps_host.stop(kind);
                let mut progress = |done: u64, total: u64| job.progress(done, total, kind.name());
                let mut installed = apps::install_pinned(
                    core.ai.net(),
                    core.ai.paths(),
                    kind,
                    &folder,
                    &mut progress,
                    &job.cancel,
                )?;
                let current = core.ai.settings().apps.of(kind).port;
                if current > 0 {
                    installed.port = current;
                }
                let home = std::path::PathBuf::from(&installed.home);
                let mut apps = core.ai.settings().apps;
                *apps.of_mut(kind) = installed;
                apps::fill_empty_model_folders(kind, &home, &mut apps.models);
                core.ai.set_settings({
                    let mut settings = core.ai.settings();
                    settings.apps = apps;
                    settings
                })?;
                let _ = core.app().emit("ai:changed", ());
                Ok(json!({ "installed": kind.name() }))
            }
        }))
}

#[tauri::command(async)]
pub fn apps_start(core: CoreState<'_>, kind: String) -> Result<()> {
    let kind = parse_kind(&kind)?;
    let settings = core.ai.settings();
    apps::start(
        &core.ai.apps_host,
        core.ai.net(),
        core.ai.paths(),
        &settings.apps,
        kind,
    )?;
    remember_address(core.inner(), kind);
    let _ = core.app().emit("ai:changed", ());
    Ok(())
}

#[tauri::command(async)]
pub fn apps_stop(core: CoreState<'_>, kind: String) -> Result<()> {
    core.ai.apps_host.stop(parse_kind(&kind)?)?;
    let _ = core.app().emit("ai:changed", ());
    Ok(())
}

/// Stops a program this section started, then deletes its folder and forgets the card.
#[tauri::command(async)]
pub fn apps_remove(core: CoreState<'_>, kind: String) -> Result<()> {
    let kind = parse_kind(&kind)?;
    let settings = core.ai.settings();
    let home = settings.apps.of(kind).home.clone();
    if home.trim().is_empty() {
        return Err(Error::new("appMissing"));
    }
    // A server this section did not start is left running; the button is off then.
    // Stopping here covers a start that happened after the page was drawn.
    match core.ai.apps_host.stop(kind) {
        Ok(()) => {}
        Err(error) if error.code == "appNotOurs" => {}
        Err(error) => return Err(error),
    }
    let home_path = Path::new(&home);
    apps::remove_copy(core.ai.paths(), kind, home_path)?;
    {
        let mut settings = core.ai.settings();
        apps::drop_models_inside(&mut settings.apps.models, home_path);
        core.ai.set_settings(settings)?;
    }
    core.ai.set_app_home(kind, String::new())?;
    let _ = core.app().emit("ai:changed", ());
    Ok(())
}

#[tauri::command(async)]
pub fn apps_open(core: CoreState<'_>, kind: String) -> Result<()> {
    let kind = parse_kind(&kind)?;
    let settings = core.ai.settings();
    let port = settings.apps.of(kind).port;
    let address = format!("http://127.0.0.1:{port}/");
    browser(&address)
        .spawn()
        .map(|_| ())
        .map_err(|error| Error::from(error).with("path", address))
}

fn browser(address: &str) -> Command {
    #[cfg(windows)]
    let program = "explorer.exe";
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(not(any(windows, target_os = "macos")))]
    let program = "xdg-open";
    let mut command = Command::new(program);
    command.arg(address);
    command
}

#[tauri::command(async)]
pub fn apps_check_update(core: CoreState<'_>, kind: String) -> Result<apps::UpdateInfo> {
    let kind = parse_kind(&kind)?;
    let settings = core.ai.settings();
    apps::check_update(core.ai.net(), settings.apps.of(kind), kind)
}

#[tauri::command(async)]
pub fn apps_update(core: CoreState<'_>, kind: String) -> Result<u64> {
    core.ensure_not_updating()?;
    let kind = parse_kind(&kind)?;
    let info = {
        let settings = core.ai.settings();
        apps::check_update(core.ai.net(), settings.apps.of(kind), kind)?
    };
    if !info.newer {
        return Err(Error::new("notFound"));
    }
    let core = Arc::clone(core.inner());
    Ok(core
        .engine
        .jobs
        .spawn_once("install", kind.name(), Lane::Io, {
            let core = Arc::clone(&core);
            move |job: &JobContext| {
                let _ = core.ai.apps_host.stop(kind);
                let settings = core.ai.settings();
                let port = settings.apps.of(kind).port;
                let home = settings.apps.of(kind).home.clone();
                let info = apps::check_update(core.ai.net(), settings.apps.of(kind), kind)?;
                let mut progress = |done: u64, total: u64| job.progress(done, total, kind.name());
                let installed = apps::install_update(
                    core.ai.net(),
                    core.ai.paths(),
                    kind,
                    &info,
                    &home,
                    port,
                    &mut progress,
                    &job.cancel,
                )?;
                let home_path = std::path::PathBuf::from(&installed.home);
                let mut apps = core.ai.settings().apps;
                *apps.of_mut(kind) = installed;
                apps::fill_empty_model_folders(kind, &home_path, &mut apps.models);
                let mut settings = core.ai.settings();
                settings.apps = apps;
                core.ai.set_settings(settings)?;
                let _ = core.app().emit("ai:changed", ());
                Ok(json!({ "updated": kind.name() }))
            }
        }))
}

#[tauri::command(async)]
pub fn apps_search(
    core: CoreState<'_>,
    source: String,
    text: String,
    kind: String,
    sort: String,
    period: String,
    base_model: String,
    hide_installed: bool,
    cursor: String,
) -> Result<browse::SearchPage> {
    apps::search_models(
        core.ai.net(),
        &core.ai.settings().apps,
        parse_source(&source)?,
        &text,
        model_kind(&kind)?,
        &sort,
        &period,
        &base_model,
        hide_installed,
        &cursor,
    )
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewImage {
    pub mime: String,
    pub data: String,
}

/// A catalogue thumbnail. The address is checked before anything is read.
#[tauri::command(async)]
pub fn apps_preview(core: CoreState<'_>, url: String) -> Result<PreviewImage> {
    let (mime, data) = browse::load_preview(core.ai.net(), &url)?;
    Ok(PreviewImage { mime, data })
}

#[tauri::command(async)]
pub fn apps_download(core: CoreState<'_>, hit: ModelHit) -> Result<u64> {
    core.ensure_not_updating()?;
    let core = Arc::clone(core.inner());
    let title = hit.file_name.clone();
    let label = title.clone();
    Ok(core.engine.jobs.spawn_once("install", &label, Lane::Io, {
        let core = Arc::clone(&core);
        move |job: &JobContext| {
            let mut progress = |done: u64, total: u64| job.progress(done, total, &title);
            let path = apps::download_model(
                core.ai.net(),
                &core.ai.settings().apps,
                hit,
                &mut progress,
                &job.cancel,
            )?;
            let _ = core.app().emit("ai:changed", ());
            Ok(json!({ "file": path.display().to_string() }))
        }
    }))
}

/// Every kit of models, with what of it is already in place.
#[tauri::command(async)]
pub fn kits_list(core: CoreState<'_>) -> Vec<kits::KitState> {
    kits::list(core.ai.paths(), &core.ai.settings().apps)
}

/// Downloads the files of a kit that are missing and adds its templates.
#[tauri::command(async)]
pub fn kit_install(core: CoreState<'_>, id: String) -> Result<u64> {
    core.ensure_not_updating()?;
    let title = kits::list(core.ai.paths(), &core.ai.settings().apps)
        .into_iter()
        .find(|kit| kit.id == id)
        .map(|kit| kit.name)
        .ok_or_else(|| Error::new("badArguments").with("name", &id))?;
    let core = Arc::clone(core.inner());
    Ok(core.engine.jobs.spawn_once("install", &title, Lane::Io, {
        let core = Arc::clone(&core);
        move |job: &JobContext| {
            let mut progress = |done: u64, total: u64, file: &str| job.progress(done, total, file);
            let installed = kits::install(
                core.ai.net(),
                core.ai.paths(),
                &core.ai.settings().apps,
                &id,
                &mut progress,
                &job.cancel,
            );
            // A file that arrived before a failure is already in its folder.
            let _ = core.app().emit("ai:changed", ());
            let _ = core.app().emit("templates:changed", ());
            Ok(json!({ "kit": installed?.id }))
        }
    }))
}
