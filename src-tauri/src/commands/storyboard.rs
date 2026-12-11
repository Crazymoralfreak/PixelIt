//! Commands for longer clips: a continuation of a clip, the storyboard of
//! its pieces, and a clip made sharper or smoother.

use std::path::Path;
use std::sync::Arc;

use tauri::Emitter;

use pixelit_ai::sequence::{self, Continuation, Remake, Sequence};
use pixelit_ai::video::enhance::{EnhanceChoice, EnhanceRequest, Way};
use pixelit_core::{CancelToken, Error, Result};
use pixelit_engine::{JobContext, Lane};

use super::neural::confirm_cloud;
use super::studio::{changed, lane, shown, with_notice};
use super::CoreState;
use crate::app::Core;

fn told(core: &Core) {
    let _ = core.app().emit("sequences:changed", ());
}

/// Takes the frame the next piece of a clip starts from, and tells the
/// request of the piece that frame belongs to and the storyboard the next
/// piece goes to. A clip of no storyboard starts one.
#[tauri::command(async)]
pub fn video_continue(core: CoreState<'_>, file: String) -> Result<Continuation> {
    let known = sequence::list(core.paths()).len();
    let mut found = core.ai.video_continuation(&file, &CancelToken::new())?;
    found.record = found.record.map(|record| shown(&core, record));
    if sequence::list(core.paths()).len() != known {
        told(&core);
    }
    Ok(found)
}

#[tauri::command(async)]
pub fn sequences_list(core: CoreState<'_>) -> Vec<Sequence> {
    sequence::list(core.paths())
}

/// Keeps a storyboard as the strip shows it: the order, the parts that are
/// kept, the texts.
#[tauri::command(async)]
pub fn sequence_save(core: CoreState<'_>, sequence: Sequence) -> Result<Sequence> {
    let kept = sequence::save(core.paths(), sequence)?;
    told(&core);
    Ok(kept)
}

/// The storyboard a clip belongs to; a clip without one starts its own.
#[tauri::command(async)]
pub fn sequence_open(core: CoreState<'_>, file: String) -> Result<Sequence> {
    if let Some(known) = sequence::holding(core.paths(), &file) {
        return Ok(known);
    }
    let started = sequence::start(core.paths(), &file)?;
    told(&core);
    Ok(started)
}

/// Forgets a storyboard. Its clips stay in the history.
#[tauri::command(async)]
pub fn sequence_remove(core: CoreState<'_>, id: String) -> Result<bool> {
    let removed = sequence::remove(core.paths(), &id)?;
    told(&core);
    Ok(removed)
}

/// Makes a piece again as a job. The result is the storyboard with the new
/// clip in the place of the piece.
#[tauri::command(async)]
pub fn sequence_regenerate(core: CoreState<'_>, remake: Remake, confirmed: bool) -> Result<u64> {
    core.ensure_not_updating()?;
    let source = sequence::source_of(core.paths(), &remake)?;
    confirm_cloud(&core, core.ai.video_leaves_computer(source), confirmed)?;
    let title = sequence::find(core.paths(), &remake.id)?.name;
    let core = Arc::clone(core.inner());
    Ok(core.engine.jobs.spawn("video", &title, lane(source), {
        let core = Arc::clone(&core);
        move |job: &JobContext| {
            let progress =
                |done: u32, whole: u32| job.progress(u64::from(done), u64::from(whole), "");
            let made = core
                .ai
                .sequence_regenerate(&remake, &job.cancel, &progress)?;
            changed(&core);
            told(&core);
            serde_json::to_value(made).map_err(|error| Error::new("internal").detail(error))
        }
    }))
}

/// Joins the pieces of a storyboard into a new clip as a job. The result is
/// the history entry of that clip.
#[tauri::command(async)]
pub fn sequence_build(core: CoreState<'_>, id: String) -> Result<u64> {
    core.ensure_not_updating()?;
    let title = sequence::find(core.paths(), &id)?.name;
    let core = Arc::clone(core.inner());
    Ok(core.engine.jobs.spawn("video", &title, Lane::Cpu, {
        let core = Arc::clone(&core);
        move |job: &JobContext| {
            let progress =
                |done: u32, whole: u32| job.progress(u64::from(done), u64::from(whole), "");
            let entry = sequence::build(core.paths(), &id, &job.cancel, &progress)?;
            changed(&core);
            told(&core);
            with_notice(&shown(&core, entry), "")
        }
    }))
}

/// What is in place for making clips better.
#[tauri::command(async)]
pub fn video_enhance_options(core: CoreState<'_>) -> EnhanceChoice {
    core.ai.enhance_choice()
}

/// Makes a clip sharper, smoother or both as a job. The result is the
/// history entry of the new clip.
#[tauri::command(async)]
pub fn video_enhance(core: CoreState<'_>, request: EnhanceRequest, confirmed: bool) -> Result<u64> {
    core.ensure_not_updating()?;
    confirm_cloud(&core, core.ai.enhance_leaves_computer(&request), confirmed)?;
    let title = Path::new(&request.file)
        .file_name()
        .map_or_default(|name| name.to_string_lossy().into_owned());
    // ComfyUI on another computer leaves the video card of this one free.
    let lane = match request.way {
        Way::Comfy if core.ai.enhance_leaves_computer(&request) => Lane::Io,
        Way::Builtin | Way::Comfy => Lane::Gpu,
    };
    let core = Arc::clone(core.inner());
    Ok(core.engine.jobs.spawn("video", &title, lane, {
        let core = Arc::clone(&core);
        move |job: &JobContext| {
            let progress =
                |done: u32, whole: u32| job.progress(u64::from(done), u64::from(whole), "");
            let entry = core.ai.video_enhance(&request, &job.cancel, &progress)?;
            changed(&core);
            with_notice(&shown(&core, entry), "")
        }
    }))
}
