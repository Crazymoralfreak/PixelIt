//! Storyboards: a longer clip put together from pieces.
//!
//! A storyboard names its pieces in order, with the part of each one that is
//! kept, and a description of the scene every piece is asked with. The final
//! clip is always joined from the pieces themselves, so it is encoded once
//! however many times the storyboard grew. The record lies beside the one
//! of the generated files.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use pixelit_core::{CancelToken, Error, Result};
use pixelit_engine::store::{load_or_default, no_migration, save_json};
use pixelit_engine::Paths;
use serde::{Deserialize, Serialize};

use crate::config::AiSettings;
use crate::history::{self, GeneratedKind, Picture, Record};
use crate::net::Net;
use crate::video::media::{self, Media, Part, Transition};
use crate::video::{self, VideoRequest, VideoSource, VideoTask};

/// Version of `sequences.json`.
const VERSION: u32 = 1;

/// The `service` of a clip joined from the pieces of a storyboard.
pub const JOIN: &str = "join";

/// Characters of a prompt a storyboard is named with.
const NAME_LENGTH: usize = 48;

/// The shortest and the longest transition between two pieces.
const SHORTEST_FADE_MS: u64 = 100;
const LONGEST_FADE_MS: u64 = 3000;

/// One piece of a storyboard.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Piece {
    /// The clip. Kept as a name inside the `generated` folder or as the
    /// full path of a file elsewhere; told as a full path.
    pub file: String,
    /// What happens in the piece, as the user wrote it.
    pub prompt: String,
    /// The part that is kept; an end of zero is the end of the clip.
    pub start_ms: u64,
    pub end_ms: u64,
    /// The clip whose frame the piece starts from, and the moment of that
    /// frame; zero is the last frame. Empty for a piece of its own.
    pub after: String,
    pub after_ms: u64,
    /// How the piece comes in after the one before it, and how long that
    /// takes. A cut takes no time; the first piece has nothing before it.
    pub transition: Transition,
    pub fade_ms: u64,
    /// The piece before changed after this one was made from its frame.
    /// Told on reading.
    pub stale: bool,
    /// The file is gone. Told on reading.
    pub missing: bool,
}

/// A storyboard.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Sequence {
    pub id: String,
    pub name: String,
    /// The heroes and the look, added to the prompt of every piece.
    pub scene: String,
    pub pieces: Vec<Piece>,
    /// The clip the pieces were last joined into.
    pub built: String,
    /// What that clip was joined from: the imprint of the pieces as they
    /// were then. Kept beside `built` and handed back as it was told.
    pub joined: String,
    /// The joined clip is in place and the pieces are as it was joined
    /// from: it shows what joining them now would give. Told on reading.
    pub fresh: bool,
}

/// The clip a piece starts from and the moment of the frame it takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joint {
    pub file: String,
    pub end_ms: u64,
}

fn gate() -> &'static Mutex<()> {
    static GATE: Mutex<()> = Mutex::new(());
    &GATE
}

fn index(paths: &Paths) -> PathBuf {
    paths.generated_index().with_file_name("sequences.json")
}

fn load(paths: &Paths) -> Vec<Sequence> {
    load_or_default(&index(paths), VERSION, no_migration)
}

fn store(paths: &Paths, sequences: &[Sequence]) -> Result<()> {
    save_json(&index(paths), VERSION, &sequences)
}

fn missing(id: &str) -> Error {
    Error::new("sequenceMissing").with("id", id)
}

/// A file as the record keeps it: the name alone inside the `generated`
/// folder, so the record moves with the folder.
fn kept(paths: &Paths, file: &str) -> String {
    let file = file.trim();
    match Path::new(file).strip_prefix(paths.generated()) {
        Ok(rest) if rest.components().count() == 1 => rest.to_string_lossy().into_owned(),
        _ => file.to_owned(),
    }
}

/// The full path of a kept file.
fn full(paths: &Paths, file: &str) -> PathBuf {
    let path = Path::new(file);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        paths.generated().join(path)
    }
}

fn told(paths: &Paths, file: &str) -> String {
    if file.is_empty() {
        String::new()
    } else {
        full(paths, file).display().to_string()
    }
}

/// A storyboard as it is kept: names inside the folder, nothing that is
/// only told on reading, no piece without a file.
fn plain(paths: &Paths, mut sequence: Sequence) -> Sequence {
    sequence.name = sequence.name.trim().to_owned();
    sequence.scene = sequence.scene.trim().to_owned();
    sequence.built = kept(paths, &sequence.built);
    sequence.fresh = false;
    sequence
        .pieces
        .retain(|piece| !piece.file.trim().is_empty());
    for piece in &mut sequence.pieces {
        piece.file = kept(paths, &piece.file);
        piece.after = kept(paths, &piece.after);
        piece.prompt = piece.prompt.trim().to_owned();
        // An empty part is the whole clip.
        if piece.end_ms != 0 && piece.end_ms <= piece.start_ms {
            piece.end_ms = 0;
        }
        piece.fade_ms = match piece.transition {
            Transition::Cut => 0,
            Transition::Fade | Transition::Black | Transition::Slide | Transition::Wipe => {
                piece.fade_ms.clamp(SHORTEST_FADE_MS, LONGEST_FADE_MS)
            }
        };
        piece.stale = false;
        piece.missing = false;
    }
    sequence
}

/// What a join of the pieces depends on: the clip of each one, the part of
/// it that is kept, how it comes in, and whether it starts with the frame
/// the piece before ends with. The texts and the name change nothing in the
/// joined clip. Read from a storyboard as it is told.
fn imprint(paths: &Paths, sequence: &Sequence) -> String {
    sequence
        .pieces
        .iter()
        .enumerate()
        .map(|(index, piece)| {
            format!(
                "{}\t{}\t{}\t{:?}\t{}\t{}",
                kept(paths, &piece.file),
                piece.start_ms,
                piece.end_ms,
                piece.transition,
                piece.fade_ms,
                repeats(sequence, index)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A storyboard as it is told: full paths, the joints that no longer match
/// marked, and whether the joined clip still shows the pieces.
fn shown(paths: &Paths, mut sequence: Sequence) -> Sequence {
    let mut before: Option<Joint> = None;
    for piece in &mut sequence.pieces {
        piece.stale = before.as_ref().is_some_and(|joint| {
            !piece.after.is_empty() && (piece.after != joint.file || piece.after_ms != joint.end_ms)
        });
        before = Some(Joint {
            file: piece.file.clone(),
            end_ms: piece.end_ms,
        });
        piece.missing = !full(paths, &piece.file).is_file();
        piece.file = told(paths, &piece.file);
        piece.after = told(paths, &piece.after);
    }
    sequence.fresh = !sequence.built.is_empty()
        && full(paths, &sequence.built).is_file()
        && sequence.joined == imprint(paths, &sequence);
    sequence.built = told(paths, &sequence.built);
    sequence
}

/// Every storyboard, newest first.
pub fn list(paths: &Paths) -> Vec<Sequence> {
    let _guard = gate().lock().unwrap_or_else(PoisonError::into_inner);
    load(paths)
        .into_iter()
        .map(|sequence| shown(paths, sequence))
        .collect()
}

pub fn find(paths: &Paths, id: &str) -> Result<Sequence> {
    list(paths)
        .into_iter()
        .find(|sequence| sequence.id == id)
        .ok_or_else(|| missing(id))
}

/// The storyboard a clip belongs to: the one joined into it, or the first
/// one that has it as a piece.
pub fn holding(paths: &Paths, file: &str) -> Option<Sequence> {
    let file = told(paths, &kept(paths, file));
    let sequences = list(paths);
    sequences
        .iter()
        .find(|sequence| sequence.built == file)
        .or_else(|| {
            sequences
                .iter()
                .find(|sequence| sequence.pieces.iter().any(|piece| piece.file == file))
        })
        .cloned()
}

/// Where a continuation of a clip goes: the storyboard the clip ends, when
/// there is one, and the frame the next piece starts from.
pub fn tail(paths: &Paths, file: &str) -> (Option<Sequence>, Joint) {
    let file = told(paths, &kept(paths, file));
    if let Some(sequence) = holding(paths, &file) {
        if let Some(last) = sequence.pieces.last() {
            if sequence.built == file || last.file == file {
                let joint = Joint {
                    file: last.file.clone(),
                    end_ms: last.end_ms,
                };
                return (Some(sequence), joint);
            }
        }
    }
    (None, Joint { file, end_ms: 0 })
}

/// The frame the piece at `index` would start from now.
pub fn joint_of(sequence: &Sequence, index: usize) -> Option<Joint> {
    let before = sequence.pieces.get(index.checked_sub(1)?)?;
    Some(Joint {
        file: before.file.clone(),
        end_ms: before.end_ms,
    })
}

/// A name for a storyboard that starts with this clip: the start of its
/// prompt, or the name of the file.
fn name_for(paths: &Paths, file: &str) -> String {
    let prompt = history::find(paths, file).map_or_default(|record| record.prompt);
    let prompt = prompt.trim();
    if prompt.is_empty() {
        Path::new(file)
            .file_stem()
            .map_or_default(|stem| stem.to_string_lossy().into_owned())
    } else {
        prompt.chars().take(NAME_LENGTH).collect()
    }
}

/// Keeps a storyboard: a new one gets its id, a known one is replaced.
pub fn save(paths: &Paths, sequence: Sequence) -> Result<Sequence> {
    let mut sequence = plain(paths, sequence);
    if sequence.id.is_empty() {
        sequence.id = format!("{:016x}", fastrand::u64(..));
    }
    if sequence.name.is_empty() {
        sequence.name = sequence
            .pieces
            .first()
            .map_or_default(|piece| name_for(paths, &piece.file));
    }
    let _guard = gate().lock().unwrap_or_else(PoisonError::into_inner);
    let mut sequences = load(paths);
    match sequences.iter_mut().find(|known| known.id == sequence.id) {
        Some(known) => *known = sequence.clone(),
        None => sequences.insert(0, sequence.clone()),
    }
    store(paths, &sequences)?;
    Ok(shown(paths, sequence))
}

/// A new storyboard with one clip, which keeps the text it was asked with.
pub fn start(paths: &Paths, file: &str) -> Result<Sequence> {
    if !Path::new(file).is_file() {
        return Err(Error::new("notFound").with("path", file));
    }
    let prompt = history::find(paths, file).map_or_default(|record| record.prompt);
    save(
        paths,
        Sequence {
            pieces: vec![Piece {
                file: file.to_owned(),
                prompt,
                ..Piece::default()
            }],
            ..Sequence::default()
        },
    )
}

/// Forgets a storyboard. Its clips stay where they are.
pub fn remove(paths: &Paths, id: &str) -> Result<bool> {
    let _guard = gate().lock().unwrap_or_else(PoisonError::into_inner);
    let mut sequences = load(paths);
    let before = sequences.len();
    sequences.retain(|sequence| sequence.id != id);
    if sequences.len() == before {
        return Ok(false);
    }
    store(paths, &sequences)?;
    Ok(true)
}

/// Changes one storyboard in the record.
fn change(
    paths: &Paths,
    id: &str,
    edit: impl FnOnce(&mut Sequence) -> Result<()>,
) -> Result<Sequence> {
    let _guard = gate().lock().unwrap_or_else(PoisonError::into_inner);
    let mut sequences = load(paths);
    let sequence = sequences
        .iter_mut()
        .find(|sequence| sequence.id == id)
        .ok_or_else(|| missing(id))?;
    edit(sequence)?;
    let changed = sequence.clone();
    store(paths, &sequences)?;
    Ok(shown(paths, changed))
}

/// Adds a piece at the end. `joint` is the frame it was made from.
pub fn append(
    paths: &Paths,
    id: &str,
    file: &str,
    prompt: &str,
    joint: Option<&Joint>,
) -> Result<Sequence> {
    let piece = Piece {
        file: kept(paths, file),
        prompt: prompt.trim().to_owned(),
        after: joint.map_or_default(|joint| kept(paths, &joint.file)),
        after_ms: joint.map_or(0, |joint| joint.end_ms),
        ..Piece::default()
    };
    change(paths, id, |sequence| {
        sequence.pieces.push(piece);
        Ok(())
    })
}

/// Puts another clip in the place of a piece. The part that was kept goes
/// back to the whole clip. `joint` is the frame the new clip was made from;
/// without one the piece starts from what it started from before.
pub fn replace(
    paths: &Paths,
    id: &str,
    index: usize,
    file: &str,
    joint: Option<&Joint>,
) -> Result<Sequence> {
    let file = kept(paths, file);
    let joint = joint.map(|joint| (kept(paths, &joint.file), joint.end_ms));
    change(paths, id, |sequence| {
        let piece = sequence
            .pieces
            .get_mut(index)
            .ok_or_else(|| Error::new("badArguments").with("name", "index"))?;
        piece.file = file;
        piece.start_ms = 0;
        piece.end_ms = 0;
        if let Some((after, after_ms)) = joint {
            piece.after = after;
            piece.after_ms = after_ms;
        }
        Ok(())
    })
}

/// The prompt a piece is asked with: the scene, then what happens in it.
pub fn compose(scene: &str, text: &str) -> String {
    let scene = scene.trim().trim_end_matches('.').trim_end();
    let text = text.trim();
    match (scene.is_empty(), text.is_empty()) {
        (true, _) => text.to_owned(),
        (false, true) => scene.to_owned(),
        (false, false) => format!("{scene}. {text}"),
    }
}

/// Writes the frame the next piece starts from and returns its file. The
/// frames lie in a folder of their own, out of the list of generated files.
pub fn frame(paths: &Paths, media: &Media, joint: &Joint, cancel: &CancelToken) -> Result<PathBuf> {
    let source = Path::new(&joint.file);
    if !source.is_file() {
        return Err(Error::new("notFound").with("path", &joint.file));
    }
    let folder = paths.generated().join("frames");
    fs::create_dir_all(&folder)?;
    let stem = source
        .file_stem()
        .map_or_default(|stem| stem.to_string_lossy().into_owned());
    let target = folder.join(format!("{stem}-{}.png", joint.end_ms));
    media.joint(source, joint.end_ms, &target, cancel)?;
    Ok(target)
}

/// Whether the piece at `index` starts with the last frame of the piece
/// before it: that frame is then shown once.
fn repeats(sequence: &Sequence, index: usize) -> bool {
    let piece = &sequence.pieces[index];
    index > 0
        && !piece.after.is_empty()
        && !piece.stale
        && piece.after_ms == 0
        && piece.start_ms == 0
}

/// Remembers the clip a storyboard was joined into, with the pieces as
/// they were joined: the storyboard may have changed since the join began.
fn joined_into(paths: &Paths, sequence: &Sequence, name: &str) -> Result<Sequence> {
    let joined = imprint(paths, sequence);
    change(paths, &sequence.id, |known| {
        name.clone_into(&mut known.built);
        known.joined = joined;
        Ok(())
    })
}

fn join(
    paths: &Paths,
    media: &Media,
    sequence: &Sequence,
    cancel: &CancelToken,
    progress: media::Progress<'_>,
) -> Result<Record> {
    if sequence.pieces.is_empty() {
        return Err(Error::new("sequenceEmpty"));
    }
    if let Some(gone) = sequence.pieces.iter().find(|piece| piece.missing) {
        return Err(Error::new("notFound").with("path", &gone.file));
    }
    let files: Vec<PathBuf> = sequence
        .pieces
        .iter()
        .map(|piece| PathBuf::from(&piece.file))
        .collect();
    let parts: Vec<Part<'_>> = sequence
        .pieces
        .iter()
        .zip(&files)
        .enumerate()
        .map(|(index, (piece, file))| Part {
            file,
            start_ms: piece.start_ms,
            end_ms: piece.end_ms,
            continues: repeats(sequence, index),
            transition: piece.transition,
            fade_ms: piece.fade_ms,
        })
        .collect();
    let target = video::free_file(paths, "mp4")?;
    if let Err(error) = media.join(&parts, &target, cancel, progress) {
        let _ = fs::remove_file(&target);
        return Err(error);
    }
    let probe = media.probe(&target)?;
    let name = target
        .file_name()
        .map_or_default(|name| name.to_string_lossy().into_owned());
    joined_into(paths, sequence, &name)?;
    history::record(
        paths,
        Record {
            prompt: sequence.name.clone(),
            final_prompt: sequence.scene.clone(),
            width: probe.width,
            height: probe.height,
            kind: GeneratedKind::Video,
            pictures: vec![Picture {
                file: name,
                width: probe.width,
                height: probe.height,
                ..Picture::default()
            }],
            task: VideoTask::Clip.id().to_owned(),
            service: String::from(JOIN),
            duration: probe.duration_ms.div_ceil(1000) as u32,
            ..Record::default()
        },
    )
}

/// Joins the pieces of a storyboard into a new clip and writes it into the
/// history. The pieces stay as they are.
pub fn build(
    paths: &Paths,
    id: &str,
    cancel: &CancelToken,
    progress: media::Progress<'_>,
) -> Result<Record> {
    let sequence = find(paths, id)?;
    join(paths, &Media::of(paths)?, &sequence, cancel, progress)
}

// ------------------------------------------------------------ new pieces

/// The scale of the progress of a continuation, and the part of it the new
/// piece takes; the join takes the rest.
const WHOLE: u32 = 1000;
const PIECE: u32 = 900;

/// What a continuation of a clip starts from.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Continuation {
    /// The frame the next piece starts from, a PNG file.
    pub frame: String,
    /// The storyboard or the clip that is continued.
    pub name: String,
    /// What happened in the piece the frame comes from, without the scene
    /// of the storyboard: the text the next piece starts with.
    pub prompt: String,
    /// The request of the piece the frame comes from, when the history has
    /// it: the next piece starts with the same source and settings.
    pub record: Option<Record>,
    /// The storyboard the next piece goes to: the one the clip ends, or a
    /// new one that starts with the clip.
    pub sequence: Sequence,
}

/// Takes the frame a continuation of `file` starts from. A clip of no
/// storyboard starts one, so the next piece has a place to be shown in
/// before it is made.
pub fn continuation(paths: &Paths, file: &str, cancel: &CancelToken) -> Result<Continuation> {
    continuation_with(paths, &Media::of(paths)?, file, cancel)
}

fn continuation_with(
    paths: &Paths,
    media: &Media,
    file: &str,
    cancel: &CancelToken,
) -> Result<Continuation> {
    let (known, joint) = tail(paths, file);
    let frame = frame(paths, media, &joint, cancel)?;
    let record = history::find(paths, &joint.file);
    let sequence = match known {
        Some(sequence) => sequence,
        None => start(paths, &joint.file)?,
    };
    // A piece of a storyboard keeps its own text; the record of a clip
    // made in a storyboard has the scene before it.
    let prompt = sequence
        .pieces
        .last()
        .map(|piece| piece.prompt.clone())
        .filter(|prompt| !prompt.is_empty())
        .or_else(|| record.as_ref().map(|record| record.prompt.clone()))
        .unwrap_or_default();
    Ok(Continuation {
        frame: frame.display().to_string(),
        name: sequence.name.clone(),
        prompt,
        record,
        sequence,
    })
}

/// Makes the next piece of a clip and joins everything into a new clip.
/// The request starts from the frame `continuation` took. The clip goes on
/// in the storyboard it ends, or starts one; the pieces stay in the
/// history beside the joined clip.
pub fn extend(
    net: &Net,
    paths: &Paths,
    settings: &AiSettings,
    request: &VideoRequest,
    continues: &str,
    cancel: &CancelToken,
    progress: &video::Progress<'_>,
) -> Result<Record> {
    // Nothing is made when the pieces could not be joined afterwards.
    let media = Media::of(paths)?;
    let (known, joint) = tail(paths, continues);
    let scene = known
        .as_ref()
        .map_or_default(|sequence| sequence.scene.clone());
    let asked = VideoRequest {
        prompt: compose(&scene, &request.prompt),
        ..request.clone()
    };
    let piece = |done: u32, whole: u32| {
        if let Some(share) = (done.min(whole) * PIECE).checked_div(whole) {
            progress(share, WHOLE);
        }
    };
    let made = video::make(net, paths, settings, &asked, None, cancel, &piece)?;
    video::remember(paths, &asked, &made, "")?;
    let id = match known {
        Some(sequence) => sequence.id,
        None => start(paths, &joint.file)?.id,
    };
    let grown = append(
        paths,
        &id,
        &made.file.display().to_string(),
        &request.prompt,
        Some(&joint),
    )?;
    join(paths, &media, &grown, cancel, &|done, whole| {
        if let Some(share) = (done.min(whole) * (WHOLE - PIECE)).checked_div(whole) {
            progress(PIECE + share, WHOLE);
        }
    })
}

/// The request a piece is made with again: the one of its record, with the
/// scene and the text the storyboard has for it now and a seed of its own.
fn request_of(sequence: &Sequence, piece: &Piece, record: &Record) -> Result<VideoRequest> {
    let source =
        VideoSource::parse(&record.service).ok_or_else(|| Error::new("sequenceNoRequest"))?;
    let task = match record.task.as_str() {
        "image" => VideoTask::Image,
        "clip" => VideoTask::Clip,
        _ => VideoTask::Text,
    };
    let prompt = compose(&sequence.scene, &piece.prompt);
    Ok(VideoRequest {
        task,
        source,
        prompt: if prompt.is_empty() {
            record.prompt.clone()
        } else {
            prompt
        },
        negative: record.negative.clone(),
        image: if task == VideoTask::Image {
            record.source.clone()
        } else {
            String::new()
        },
        clip: if task == VideoTask::Clip {
            record.source.clone()
        } else {
            String::new()
        },
        duration: record.duration,
        aspect: record.aspect.clone(),
        resolution: record.resolution.clone(),
        seed: None,
        template: record.template.clone(),
    })
}

fn piece_of<'a>(
    paths: &Paths,
    sequence: &'a Sequence,
    index: usize,
) -> Result<(&'a Piece, Record)> {
    let piece = sequence
        .pieces
        .get(index)
        .ok_or_else(|| Error::new("badArguments").with("name", "index"))?;
    let record =
        history::find(paths, &piece.file).ok_or_else(|| Error::new("sequenceNoRequest"))?;
    Ok((piece, record))
}

/// A piece to make again.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Remake {
    /// The storyboard.
    pub id: String,
    /// The place of the piece in it.
    pub index: usize,
    /// Start from the frame the piece before ends with now. Without it the
    /// piece starts from what it started from before.
    pub joint: bool,
}

/// Where the piece would be made again.
pub fn source_of(paths: &Paths, remake: &Remake) -> Result<VideoSource> {
    let sequence = find(paths, &remake.id)?;
    let (piece, record) = piece_of(paths, &sequence, remake.index)?;
    Ok(request_of(&sequence, piece, &record)?.source)
}

/// Makes a piece again, with a new seed, and puts the new clip in its
/// place. The joints after it are told as stale on reading.
pub fn regenerate(
    net: &Net,
    paths: &Paths,
    settings: &AiSettings,
    remake: &Remake,
    cancel: &CancelToken,
    progress: &video::Progress<'_>,
) -> Result<Sequence> {
    let (id, index) = (remake.id.as_str(), remake.index);
    let sequence = find(paths, id)?;
    let (piece, record) = piece_of(paths, &sequence, index)?;
    let mut request = request_of(&sequence, piece, &record)?;
    let joint = if remake.joint {
        let joint = joint_of(&sequence, index)
            .ok_or_else(|| Error::new("badArguments").with("name", "index"))?;
        let frame = frame(paths, &Media::of(paths)?, &joint, cancel)?;
        if request.task != VideoTask::Image {
            // The template of another task does not take a picture: the
            // source chooses its own for this one.
            request.task = VideoTask::Image;
            request.template.clear();
            request.clip.clear();
        }
        request.image = frame.display().to_string();
        Some(joint)
    } else {
        None
    };
    let made = video::make(net, paths, settings, &request, None, cancel, progress)?;
    video::remember(paths, &request, &made, "")?;
    replace(
        paths,
        id,
        index,
        &made.file.display().to_string(),
        joint.as_ref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::media::testing::{live, sample};

    /// A folder of generated files with empty clips of these names.
    fn home(names: &[&str]) -> (tempfile::TempDir, Paths) {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        fs::create_dir_all(paths.generated()).unwrap();
        for name in names {
            fs::write(paths.generated().join(name), b"clip").unwrap();
        }
        (home, paths)
    }

    fn path(paths: &Paths, name: &str) -> String {
        paths.generated().join(name).display().to_string()
    }

    fn joint(paths: &Paths, name: &str) -> Joint {
        Joint {
            file: path(paths, name),
            end_ms: 0,
        }
    }

    fn stale(sequence: &Sequence) -> Vec<bool> {
        sequence.pieces.iter().map(|piece| piece.stale).collect()
    }

    #[test]
    fn a_storyboard_is_kept_by_names_and_told_by_paths() {
        let (_home, paths) = home(&["a.mp4"]);
        let outside = tempfile::tempdir().unwrap();
        let other = outside.path().join("other.mp4");
        fs::write(&other, b"clip").unwrap();

        let made = start(&paths, &path(&paths, "a.mp4")).unwrap();
        assert_eq!(made.name, "a");
        assert_eq!(made.pieces[0].file, path(&paths, "a.mp4"));
        let grown = append(
            &paths,
            &made.id,
            &other.display().to_string(),
            " rain ",
            None,
        )
        .unwrap();
        assert_eq!(grown.pieces[1].file, other.display().to_string());
        assert_eq!(grown.pieces[1].prompt, "rain");

        // The record holds the name alone for a file of the folder.
        let kept = load(&paths);
        assert_eq!(kept[0].pieces[0].file, "a.mp4");
        assert_eq!(kept[0].pieces[1].file, other.display().to_string());

        // A file that is gone is told, and a piece without a file is dropped.
        fs::remove_file(&other).unwrap();
        let mut read = find(&paths, &made.id).unwrap();
        assert!(read.pieces[1].missing && !read.pieces[0].missing);
        read.pieces.push(Piece::default());
        read.pieces[0].start_ms = 900;
        read.pieces[0].end_ms = 400;
        // A cut takes no time, another transition a length within bounds.
        read.pieces[0].fade_ms = 700;
        read.pieces[1].transition = Transition::Fade;
        let saved = save(&paths, read).unwrap();
        assert_eq!(saved.pieces.len(), 2);
        assert_eq!(saved.pieces[0].end_ms, 0);
        assert_eq!(saved.pieces[0].fade_ms, 0);
        assert_eq!(saved.pieces[1].fade_ms, SHORTEST_FADE_MS);
        let mut long = saved;
        long.pieces[1].fade_ms = 60_000;
        let saved = save(&paths, long).unwrap();
        assert_eq!(
            (saved.pieces[1].transition, saved.pieces[1].fade_ms),
            (Transition::Fade, LONGEST_FADE_MS)
        );

        assert!(remove(&paths, &made.id).unwrap());
        assert!(!remove(&paths, &made.id).unwrap());
        assert_eq!(find(&paths, &made.id).unwrap_err().code, "sequenceMissing");
    }

    #[test]
    fn a_changed_piece_marks_the_joints_after_it() {
        let (_home, paths) = home(&["a.mp4", "b.mp4", "c.mp4", "a2.mp4", "b2.mp4", "own.mp4"]);
        let id = start(&paths, &path(&paths, "a.mp4")).unwrap().id;
        append(
            &paths,
            &id,
            &path(&paths, "b.mp4"),
            "",
            Some(&joint(&paths, "a.mp4")),
        )
        .unwrap();
        let made = append(
            &paths,
            &id,
            &path(&paths, "c.mp4"),
            "",
            Some(&joint(&paths, "b.mp4")),
        )
        .unwrap();
        assert_eq!(stale(&made), [false, false, false]);
        assert!(repeats(&made, 1) && repeats(&made, 2) && !repeats(&made, 0));

        // The first piece is made again: the piece after it no longer
        // starts from its last frame.
        let made = replace(&paths, &id, 0, &path(&paths, "a2.mp4"), None).unwrap();
        assert_eq!(stale(&made), [false, true, false]);
        assert!(!repeats(&made, 1));

        // The second one is made again from the new joint: its own joint is
        // right, the one after it is not.
        let from = joint_of(&made, 1).unwrap();
        assert_eq!(from, joint(&paths, "a2.mp4"));
        let made = replace(&paths, &id, 1, &path(&paths, "b2.mp4"), Some(&from)).unwrap();
        assert_eq!(stale(&made), [false, false, true]);

        // A cut at the end of a piece moves the joint as well, and taking
        // the cut back mends it.
        let mut cut = made.clone();
        cut.pieces[0].end_ms = 1500;
        let cut = save(&paths, cut).unwrap();
        assert_eq!(stale(&cut), [false, true, true]);
        let mut whole = cut;
        whole.pieces[0].end_ms = 0;
        assert_eq!(stale(&save(&paths, whole).unwrap()), [false, false, true]);

        // A clip of its own has no joint to lose, wherever it stands.
        let made = append(&paths, &id, &path(&paths, "own.mp4"), "", None).unwrap();
        let mut moved = made.clone();
        moved.pieces.swap(0, 3);
        let moved = save(&paths, moved).unwrap();
        assert!(!moved.pieces[0].stale);
        // The piece that led the storyboard starts from nothing.
        assert!(!moved.pieces[3].stale);
        assert!(moved.pieces[1].stale && moved.pieces[2].stale);
    }

    #[test]
    fn a_continuation_goes_to_the_storyboard_the_clip_ends() {
        let (_home, paths) = home(&["a.mp4", "b.mp4", "built.mp4", "lone.mp4"]);
        let id = start(&paths, &path(&paths, "a.mp4")).unwrap().id;
        let mut made = append(
            &paths,
            &id,
            &path(&paths, "b.mp4"),
            "",
            Some(&joint(&paths, "a.mp4")),
        )
        .unwrap();
        made.built = path(&paths, "built.mp4");
        made.pieces[1].end_ms = 2000;
        save(&paths, made).unwrap();

        let end = Joint {
            file: path(&paths, "b.mp4"),
            end_ms: 2000,
        };
        // The joined clip and the last piece continue the storyboard.
        for name in ["built.mp4", "b.mp4"] {
            let (sequence, joint) = tail(&paths, &path(&paths, name));
            assert_eq!(sequence.map(|sequence| sequence.id), Some(id.clone()));
            assert_eq!(joint, end);
        }
        // A piece in the middle and a clip of no storyboard start a new one.
        for name in ["a.mp4", "lone.mp4"] {
            let (sequence, joint) = tail(&paths, &path(&paths, name));
            assert!(sequence.is_none());
            assert_eq!(joint, self::joint(&paths, name));
        }
        assert_eq!(
            holding(&paths, &path(&paths, "a.mp4")).map(|sequence| sequence.id),
            Some(id)
        );
        assert!(holding(&paths, &path(&paths, "lone.mp4")).is_none());
    }

    #[test]
    fn a_joined_clip_is_fresh_until_the_pieces_change() {
        let (_home, paths) = home(&["a.mp4", "b.mp4", "c.mp4", "built.mp4"]);
        let id = start(&paths, &path(&paths, "a.mp4")).unwrap().id;
        let made = append(
            &paths,
            &id,
            &path(&paths, "b.mp4"),
            "",
            Some(&joint(&paths, "a.mp4")),
        )
        .unwrap();
        // Nothing was joined yet.
        assert!(!made.fresh && made.built.is_empty());

        let built = joined_into(&paths, &made, "built.mp4").unwrap();
        assert!(built.fresh);
        assert_eq!(built.built, path(&paths, "built.mp4"));

        // A text and the name change nothing in the joined clip.
        let mut told = built.clone();
        told.name = String::from("Fox");
        told.scene = String::from("A red fox");
        told.pieces[1].prompt = String::from("It runs");
        let told = save(&paths, told).unwrap();
        assert!(told.fresh);

        // A kept part, a transition and the order do; taking the change
        // back makes the clip right again.
        let mut cut = told.clone();
        cut.pieces[0].start_ms = 500;
        assert!(!save(&paths, cut).unwrap().fresh);
        let mut faded = told.clone();
        faded.pieces[1].transition = Transition::Fade;
        faded.pieces[1].fade_ms = 500;
        assert!(!save(&paths, faded).unwrap().fresh);
        let mut turned = told.clone();
        turned.pieces.swap(0, 1);
        assert!(!save(&paths, turned).unwrap().fresh);
        assert!(save(&paths, told.clone()).unwrap().fresh);

        // The piece after a moved end no longer starts with its last frame.
        let mut moved = told.clone();
        moved.pieces[0].end_ms = 1500;
        assert!(!save(&paths, moved).unwrap().fresh);

        // Another piece, and a joined clip that is gone.
        let grown = append(&paths, &id, &path(&paths, "c.mp4"), "", None).unwrap();
        assert!(!grown.fresh);
        let again = joined_into(&paths, &grown, "built.mp4").unwrap();
        assert!(again.fresh);
        fs::remove_file(paths.generated().join("built.mp4")).unwrap();
        let read = find(&paths, &id).unwrap();
        assert!(!read.fresh);
        assert_eq!(read.built, path(&paths, "built.mp4"));

        // What the strip hands back as fresh is told again by the record.
        let mut claimed = read;
        claimed.fresh = true;
        assert!(!save(&paths, claimed).unwrap().fresh);
    }

    #[test]
    fn the_scene_leads_the_prompt_of_every_piece() {
        assert_eq!(
            compose("A red fox, snowy forest.", "It runs"),
            "A red fox, snowy forest. It runs"
        );
        assert_eq!(compose(" A red fox ", " It runs "), "A red fox. It runs");
        assert_eq!(compose("", "It runs"), "It runs");
        assert_eq!(compose("A red fox", ""), "A red fox");
    }

    #[test]
    fn a_piece_is_made_again_with_the_request_of_its_record() {
        let sequence = Sequence {
            scene: String::from("A fox in the snow."),
            ..Sequence::default()
        };
        let mut piece = Piece {
            prompt: String::from("It jumps"),
            ..Piece::default()
        };
        let mut record = Record {
            prompt: String::from("A fox jumps"),
            negative: String::from("blur"),
            source: String::from("start.png"),
            task: String::from("image"),
            service: String::from("kling"),
            duration: 5,
            aspect: String::from("16:9"),
            ..Record::default()
        };
        let request = request_of(&sequence, &piece, &record).unwrap();
        assert_eq!(request.source, VideoSource::Kling);
        assert_eq!(request.task, VideoTask::Image);
        assert_eq!(request.prompt, "A fox in the snow. It jumps");
        assert_eq!(request.image, "start.png");
        assert_eq!(request.clip, "");
        assert_eq!((request.duration, request.aspect.as_str()), (5, "16:9"));
        assert_eq!(request.negative, "blur");
        // Another seed every time.
        assert_eq!(request.seed, None);

        // Without a scene and a text of its own the piece keeps its prompt.
        piece.prompt.clear();
        let request = request_of(&Sequence::default(), &piece, &record).unwrap();
        assert_eq!(request.prompt, "A fox jumps");

        // A clip that was cut or joined has no request to repeat.
        record.service = String::from(video::TRIM);
        assert_eq!(
            request_of(&sequence, &piece, &record).unwrap_err().code,
            "sequenceNoRequest"
        );
    }

    #[test]
    fn live_pieces_are_joined_into_a_clip_of_the_history() {
        let Some((media, _logs)) = live() else {
            return;
        };
        let (_home, paths) = home(&[]);
        let cancel = CancelToken::new();
        let first = paths.generated().join("first.mp4");
        let second = paths.generated().join("second.mp4");
        sample(&media, &first, "320x240", 24, 2, false);
        sample(&media, &second, "320x240", 24, 2, false);

        let id = start(&paths, &first.display().to_string()).unwrap().id;
        let from = Joint {
            file: first.display().to_string(),
            end_ms: 0,
        };
        let frame = frame(&paths, &media, &from, &cancel).unwrap();
        assert!(frame.starts_with(paths.generated().join("frames")) && frame.is_file());
        let mut made = append(&paths, &id, &second.display().to_string(), "", Some(&from)).unwrap();
        made.name = String::from("Fox");
        made.pieces[1].end_ms = 1000;
        let made = save(&paths, made).unwrap();

        let record = join(&paths, &media, &made, &cancel, &|_, _| {}).unwrap();
        assert_eq!(record.service, JOIN);
        assert_eq!(record.prompt, "Fox");
        assert_eq!((record.width, record.height), (320, 240));
        let built = paths.generated().join(&record.pictures[0].file);
        // Two seconds and one second, less the frame both pieces share.
        let length = media.probe(&built).unwrap().duration_ms;
        assert!((2850..=3050).contains(&length), "{length}");
        let joined = find(&paths, &id).unwrap();
        assert_eq!(joined.built, built.display().to_string());
        assert!(joined.fresh);
        // The frames folder stays out of the history.
        assert_eq!(history::list(&paths).len(), 3);

        // A transition lies over the end of the piece before it: the
        // joined clip is shorter by its length.
        let mut faded = find(&paths, &id).unwrap();
        faded.pieces[1].transition = Transition::Fade;
        faded.pieces[1].fade_ms = 500;
        let faded = save(&paths, faded).unwrap();
        let record = join(&paths, &media, &faded, &cancel, &|_, _| {}).unwrap();
        let built = paths.generated().join(&record.pictures[0].file);
        let length = media.probe(&built).unwrap().duration_ms;
        assert!((2400..=2550).contains(&length), "{length}");

        let empty = save(&paths, Sequence::default()).unwrap();
        assert_eq!(
            join(&paths, &media, &empty, &cancel, &|_, _| {})
                .unwrap_err()
                .code,
            "sequenceEmpty"
        );
    }

    #[test]
    fn a_live_continuation_shows_the_storyboard_it_goes_to() {
        let Some((media, _logs)) = live() else {
            return;
        };
        let (_home, paths) = home(&[]);
        let cancel = CancelToken::new();
        let clip = paths.generated().join("clip.mp4");
        sample(&media, &clip, "320x240", 24, 2, false);
        let file = clip.display().to_string();

        // A clip of no storyboard starts one with itself as the only piece.
        let found = continuation_with(&paths, &media, &file, &cancel).unwrap();
        assert_eq!(found.sequence.pieces.len(), 1);
        assert_eq!(found.sequence.pieces[0].file, file);
        assert_eq!(found.name, "clip");
        assert!(Path::new(&found.frame).is_file());
        // Asked again, the same storyboard answers.
        let again = continuation_with(&paths, &media, &file, &cancel).unwrap();
        assert_eq!(again.sequence.id, found.sequence.id);
        assert_eq!(again.frame, found.frame);
        assert_eq!(list(&paths).len(), 1);

        // The piece cut shorter: the next one starts from the frame at
        // the cut.
        let mut cut = again.sequence;
        cut.pieces[0].end_ms = 1000;
        save(&paths, cut).unwrap();
        let moved = continuation_with(&paths, &media, &file, &cancel).unwrap();
        assert_ne!(moved.frame, found.frame);
        assert_ne!(
            fs::read(&moved.frame).unwrap(),
            fs::read(&found.frame).unwrap()
        );

        // A clip that is gone starts nothing.
        let gone = path(&paths, "gone.mp4");
        assert_eq!(
            continuation_with(&paths, &media, &gone, &cancel)
                .unwrap_err()
                .code,
            "notFound"
        );
        assert_eq!(list(&paths).len(), 1);
    }
}
