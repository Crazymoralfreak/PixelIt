//! FFmpeg, a component of the catalogue, as the tool for the files of clips:
//! what a clip is, its last frame, several clips joined into one, a clip
//! taken apart into frames and put together again. Every result is an MP4
//! file with H.264 picture and AAC sound, written in one encoding pass.
//!
//! Joined pieces follow each other frame after frame, or one comes in over
//! the end of the other: a transition. A join with transitions is counted
//! in whole frames, so every piece has the length the transitions are
//! placed by.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf, MAIN_SEPARATOR_STR};
use std::process::Command;
use std::time::Duration;

use pixelit_core::{CancelToken, Error, Result};
use pixelit_engine::Paths;
use serde::{Deserialize, Serialize};

use crate::catalog;
use crate::install;
use crate::program::{self, End};

/// Longest wait for one run of FFmpeg.
const TIMEOUT: Duration = Duration::from_mins(60);

/// Lines of the log a failure is told with.
const LOG_LINES: usize = 6;

/// Quality of the written picture: differences from the source are not
/// seen by eye.
const QUALITY: &str = "16";

/// Sound of every written file.
const SOUND_RATE: u32 = 48_000;

/// The scale progress is told on.
const WHOLE: u32 = 1000;

/// The shortest transition, in frames: a shorter one is a cut.
const SHORTEST_FADE: u64 = 2;

/// How long the last frame of a piece is held, in seconds, so a piece
/// the file tells longer than it is still has every frame it is counted
/// with.
const HELD: u32 = 2;

fn failed(detail: impl std::fmt::Display) -> Error {
    Error::new("mediaFailed").detail(detail)
}

/// What a clip is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Probe {
    pub width: u32,
    pub height: u32,
    /// Frames a second.
    pub fps: f64,
    /// Zero when the file does not tell its length.
    pub duration_ms: u64,
    pub audio: bool,
}

/// How a piece comes in after the one before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transition {
    /// Its first frame follows the last frame before it.
    #[default]
    Cut,
    /// One picture dissolves into the other.
    Fade,
    /// The picture goes to black and comes back as the next one.
    Black,
    /// The next picture pushes the one before it out of the frame.
    Slide,
    /// The next picture opens from one side over the one before it.
    Wipe,
}

impl Transition {
    /// The name the `xfade` filter has for it; a cut has none.
    fn filter(self) -> Option<&'static str> {
        match self {
            Self::Cut => None,
            Self::Fade => Some("fade"),
            Self::Black => Some("fadeblack"),
            Self::Slide => Some("slideleft"),
            Self::Wipe => Some("wipeleft"),
        }
    }
}

/// One piece of a joined clip.
#[derive(Clone, Copy, Debug)]
pub struct Part<'a> {
    pub file: &'a Path,
    /// Where the kept part starts.
    pub start_ms: u64,
    /// Where the kept part ends; zero is the end of the file.
    pub end_ms: u64,
    /// The piece starts with the last frame of the piece before it, so its
    /// first frame is left out.
    pub continues: bool,
    /// How the piece comes in, and how long that takes. The transition
    /// lies over the end of the piece before, so the joined clip is
    /// shorter by its length. The first piece has none.
    pub transition: Transition,
    pub fade_ms: u64,
}

impl<'a> Part<'a> {
    /// A whole file.
    pub fn whole(file: &'a Path) -> Self {
        Self {
            file,
            start_ms: 0,
            end_ms: 0,
            continues: false,
            transition: Transition::Cut,
            fade_ms: 0,
        }
    }
}

/// Reports how far a run is: done and all.
pub type Progress<'a> = &'a dyn Fn(u32, u32);

/// The installed FFmpeg.
pub struct Media {
    program: PathBuf,
    scratch: PathBuf,
}

/// Whether FFmpeg is installed.
pub fn ready(paths: &Paths) -> bool {
    install::is_installed(paths, catalog::FFMPEG)
}

impl Media {
    pub fn of(paths: &Paths) -> Result<Self> {
        if !ready(paths) {
            return Err(Error::new("mediaMissing"));
        }
        Ok(Self::at(
            install::main_path(paths, catalog::FFMPEG)?,
            paths.temp(),
        ))
    }

    /// FFmpeg at a known place, with a folder for the logs of its runs.
    pub fn at(program: PathBuf, scratch: PathBuf) -> Self {
        Self { program, scratch }
    }

    /// Runs FFmpeg and returns how it ended with everything it printed.
    /// `watch` gets the end of the log while the program runs.
    fn run(
        &self,
        arguments: &[OsString],
        cancel: &CancelToken,
        watch: &mut dyn FnMut(&str),
    ) -> Result<(End, String)> {
        fs::create_dir_all(&self.scratch)?;
        let log = self
            .scratch
            .join(format!("ffmpeg-{:08x}.log", fastrand::u32(..)));
        let mut command = Command::new(&self.program);
        command
            .args(["-hide_banner", "-nostdin", "-y"])
            .args(arguments);
        let mut look = || watch(&program::tail_text(&log));
        let end = program::run(command, &log, TIMEOUT, cancel, &mut look);
        let text =
            fs::read(&log).map_or_default(|bytes| String::from_utf8_lossy(&bytes).into_owned());
        let _ = fs::remove_file(&log);
        Ok((end.map_err(failed)?, text))
    }

    /// Runs FFmpeg to a written file.
    fn write(
        &self,
        arguments: &[OsString],
        length_ms: u64,
        cancel: &CancelToken,
        progress: Progress<'_>,
    ) -> Result<()> {
        cancel.check()?;
        let mut watch = |text: &str| {
            if let Some(done) = written_ms(text).filter(|_| length_ms > 0) {
                let share = done.min(length_ms) * u64::from(WHOLE) / length_ms;
                progress(u32::try_from(share).unwrap_or(WHOLE), WHOLE);
            }
        };
        let (end, text) = self.run(arguments, cancel, &mut watch)?;
        match end {
            End::Success => Ok(()),
            End::Failure => Err(failed(last_lines(&text))),
            End::TimedOut => Err(failed("timed out")),
            End::Cancelled => Err(Error::cancelled()),
        }
    }

    /// What the clip in `file` is.
    pub fn probe(&self, file: &Path) -> Result<Probe> {
        // Without a file to write FFmpeg describes the source and stops.
        let arguments = [OsString::from("-i"), file.into()];
        let (end, text) = self.run(&arguments, &CancelToken::new(), &mut |_| {})?;
        if end == End::TimedOut {
            return Err(failed("timed out"));
        }
        parse(&text).ok_or_else(|| failed(last_lines(&text)))
    }

    /// Writes the last frame of a clip into `target`, a PNG file.
    pub fn last_frame(&self, file: &Path, target: &Path, cancel: &CancelToken) -> Result<()> {
        // Every frame of the last second replaces the file, the last one stays.
        let arguments = [
            "-sseof".into(),
            "-1".into(),
            "-i".into(),
            file.into(),
            "-an".into(),
            "-update".into(),
            "1".into(),
            target.into(),
        ];
        let _ = fs::remove_file(target);
        self.write(&arguments, 0, cancel, &|_, _| {})?;
        if target.is_file() {
            Ok(())
        } else {
            Err(failed("the clip has no frames"))
        }
    }

    /// Writes the frame a clip shows at a moment into `target`, a PNG file.
    pub fn frame_at(
        &self,
        file: &Path,
        moment_ms: u64,
        target: &Path,
        cancel: &CancelToken,
    ) -> Result<()> {
        let arguments = [
            "-ss".into(),
            seconds(moment_ms).into(),
            "-i".into(),
            file.into(),
            "-an".into(),
            "-frames:v".into(),
            "1".into(),
            "-update".into(),
            "1".into(),
            target.into(),
        ];
        let _ = fs::remove_file(target);
        self.write(&arguments, 0, cancel, &|_, _| {})?;
        if target.is_file() {
            Ok(())
        } else {
            Err(failed("the clip has no frame at this moment"))
        }
    }

    /// Writes the frame the next piece starts from: the one at `end_ms`, or
    /// the last one when the clip is kept to its end or is shorter.
    pub fn joint(
        &self,
        file: &Path,
        end_ms: u64,
        target: &Path,
        cancel: &CancelToken,
    ) -> Result<()> {
        if end_ms > 0 && self.frame_at(file, end_ms, target, cancel).is_ok() {
            return Ok(());
        }
        cancel.check()?;
        self.last_frame(file, target, cancel)
    }

    /// Joins pieces into one clip with the size and the frame rate of the
    /// first one. The pieces are read as they are and encoded once.
    pub fn join(
        &self,
        parts: &[Part<'_>],
        target: &Path,
        cancel: &CancelToken,
        progress: Progress<'_>,
    ) -> Result<()> {
        if parts.is_empty() {
            return Err(failed("nothing to join"));
        }
        let probes = parts
            .iter()
            .map(|part| self.probe(part.file))
            .collect::<Result<Vec<_>>>()?;
        let sound = probes.iter().any(|probe| probe.audio);
        let mut arguments: Vec<OsString> = Vec::new();
        for part in parts {
            arguments.push("-i".into());
            arguments.push(part.file.into());
        }
        let layout = Layout::of(parts, &probes);
        arguments.push("-filter_complex".into());
        arguments.push(
            match &layout {
                Some(layout) => faded(parts, &probes, layout),
                None => graph(parts, &probes),
            }
            .into(),
        );
        arguments.extend(["-map".into(), "[v]".into()]);
        if sound {
            arguments.extend(["-map".into(), "[a]".into()]);
        }
        arguments.extend(encoding(sound));
        arguments.push(target.into());
        let length: u64 = match &layout {
            Some(layout) => layout.length_ms(),
            None => parts
                .iter()
                .zip(&probes)
                .map(|(part, probe)| kept_ms(part, probe))
                .sum(),
        };
        self.write(&arguments, length, cancel, progress)
    }

    /// Writes a clip again as MP4, picture and sound kept.
    pub fn convert(
        &self,
        source: &Path,
        target: &Path,
        cancel: &CancelToken,
        progress: Progress<'_>,
    ) -> Result<()> {
        let length = self.probe(source)?.duration_ms;
        let mut arguments: Vec<OsString> = vec!["-i".into(), source.into()];
        arguments.extend(["-map".into(), "0:v:0".into()]);
        arguments.extend(["-map".into(), "0:a:0?".into()]);
        arguments.extend(["-vf".into(), even_filter().into()]);
        arguments.extend(encoding(true));
        arguments.push(target.into());
        self.write(&arguments, length, cancel, progress)
    }

    /// Takes a clip apart: every frame becomes a PNG file in `folder`, named
    /// by its number. Returns how many frames there are.
    pub fn frames(
        &self,
        file: &Path,
        folder: &Path,
        cancel: &CancelToken,
        progress: Progress<'_>,
    ) -> Result<u32> {
        fs::create_dir_all(folder)?;
        let length = self.probe(file)?.duration_ms;
        let arguments = [
            "-i".into(),
            file.into(),
            "-an".into(),
            "-fps_mode".into(),
            "passthrough".into(),
            pattern(folder),
        ];
        self.write(&arguments, length, cancel, progress)?;
        let count = frame_files(folder)?.len();
        if count == 0 {
            return Err(failed("the clip has no frames"));
        }
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// Puts the frames of `folder` together into a clip of `fps` frames a
    /// second. The sound comes from `sound`, a clip, when it has one; `size`
    /// is the size of the picture when it differs from the frames.
    pub fn assemble(
        &self,
        folder: &Path,
        fps: f64,
        sound: Option<&Path>,
        size: Option<(u32, u32)>,
        target: &Path,
        cancel: &CancelToken,
        progress: Progress<'_>,
    ) -> Result<()> {
        let count = frame_files(folder)?.len();
        if count == 0 {
            return Err(failed("no frames"));
        }
        let mut arguments: Vec<OsString> = vec![
            "-framerate".into(),
            rate(fps).into(),
            "-i".into(),
            pattern(folder),
        ];
        if let Some(sound) = sound {
            arguments.extend(["-i".into(), sound.into()]);
        }
        arguments.extend(["-map".into(), "0:v:0".into()]);
        if sound.is_some() {
            arguments.extend(["-map".into(), "1:a:0?".into()]);
        }
        let filter = match size {
            Some((width, height)) => {
                format!("scale={}:{}:{SCALING}:{COLOURS}", even(width), even(height))
            }
            None => even_filter(),
        };
        arguments.extend(["-vf".into(), filter.into()]);
        arguments.extend(encoding(sound.is_some()));
        arguments.push(target.into());
        let length = if fps > 0.0 {
            (count as f64 / fps * 1000.0) as u64
        } else {
            0
        };
        self.write(&arguments, length, cancel, progress)
    }
}

/// How the colours of every written picture are kept: the matrix of
/// high-definition video in the narrow range, named in the file, so every
/// player and every later join reads them the same way.
const COLOURS: &str = "out_color_matrix=bt709:out_range=tv,format=yuv420p";

/// How a picture is scaled and its colours are converted: without the
/// shortcuts that shift the brightness by a level or two.
const SCALING: &str = "flags=lanczos+accurate_rnd+full_chroma_int";

/// Keeps the size of a picture even, as H.264 asks.
fn even_filter() -> String {
    format!("scale=trunc(iw/2)*2:trunc(ih/2)*2:{SCALING}:{COLOURS}")
}

fn even(side: u32) -> u32 {
    (side / 2 * 2).max(2)
}

/// How a file is encoded: the same for everything PixelIt writes, so joined
/// pieces look alike.
fn encoding(sound: bool) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = [
        "-c:v",
        "libx264",
        "-preset",
        "slow",
        "-crf",
        QUALITY,
        "-pix_fmt",
        "yuv420p",
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
        "-color_range",
        "tv",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    if sound {
        arguments.extend(["-c:a", "aac", "-b:a", "192k"].map(OsString::from));
    }
    arguments.extend(["-movflags", "+faststart"].map(OsString::from));
    arguments
}

/// The names of the frames in a folder as FFmpeg reads them.
fn pattern(folder: &Path) -> OsString {
    // A percent sign of the path itself is doubled, so it is no number.
    let mut text = OsString::from(folder.to_string_lossy().replace('%', "%%"));
    text.push(MAIN_SEPARATOR_STR);
    text.push("%06d.png");
    text
}

/// The frames of a folder in their order.
pub fn frame_files(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = fs::read_dir(folder)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
        })
        .collect();
    files.sort();
    Ok(files)
}

/// A frame rate as a fraction: frames in so many seconds. Rates of
/// television are fractions of a thousand and one.
fn ratio(fps: f64) -> (u32, u32) {
    for whole in [24u32, 30, 60] {
        let fraction = f64::from(whole) * 1000.0 / 1001.0;
        if (fps - fraction).abs() < 0.006 {
            return (whole * 1000, 1001);
        }
    }
    if fps > 0.0 && (fps - fps.round()).abs() < 0.001 {
        return (fps.round() as u32, 1);
    }
    if fps > 0.0 {
        return ((fps * 1000.0).round() as u32, 1000);
    }
    (24, 1)
}

/// A frame rate as FFmpeg takes it.
fn rate(fps: f64) -> String {
    match ratio(fps) {
        (frames, 1) => frames.to_string(),
        (frames, seconds) => format!("{frames}/{seconds}"),
    }
}

fn seconds(milliseconds: u64) -> String {
    format!("{}.{:03}", milliseconds / 1000, milliseconds % 1000)
}

/// How long the kept part of a piece is.
fn kept_ms(part: &Part<'_>, probe: &Probe) -> u64 {
    let end = if part.end_ms > 0 {
        part.end_ms
    } else {
        probe.duration_ms
    };
    end.saturating_sub(start_ms(part, probe))
}

/// Where the kept part of a piece starts. A piece that continues the one
/// before it starts a frame later, unless it is cut further already.
fn start_ms(part: &Part<'_>, probe: &Probe) -> u64 {
    let frame = if part.continues && probe.fps > 0.0 {
        (1000.0 / probe.fps).round() as u64
    } else {
        0
    };
    part.start_ms.max(frame)
}

/// The filter that cuts a piece, `trim` for the picture and `atrim` for the
/// sound, with the comma after it. Empty when the whole piece is kept.
fn cut(filter: &str, after_first_frame: bool, start: u64, end: u64) -> String {
    let mut bounds = Vec::new();
    if after_first_frame {
        // By the number of the frame: exact whatever the time stamps are.
        bounds.push(String::from("start_frame=1"));
    } else if start > 0 {
        bounds.push(format!("start={}", seconds(start)));
    }
    if end > 0 {
        bounds.push(format!("end={}", seconds(end)));
    }
    if bounds.is_empty() {
        String::new()
    } else {
        format!("{filter}={},", bounds.join(":"))
    }
}

/// The filter graph of a join: every piece cut, brought to the size and the
/// frame rate of the first one, then all of them one after another.
fn graph(parts: &[Part<'_>], probes: &[Probe]) -> String {
    let first = probes[0];
    let (width, height) = (even(first.width), even(first.height));
    let sound = probes.iter().any(|probe| probe.audio);
    let mut chains = Vec::new();
    let mut ends = Vec::new();
    for (index, (part, probe)) in parts.iter().zip(probes).enumerate() {
        let start = start_ms(part, probe);
        let trim = cut(
            "trim",
            part.continues && part.start_ms == 0,
            start,
            part.end_ms,
        );
        chains.push(format!(
            "[{index}:v:0]{trim}setpts=PTS-STARTPTS,fps={},{}[v{index}]",
            rate(first.fps),
            fitted(width, height)
        ));
        ends.push(format!("[v{index}]"));
        if !sound {
            continue;
        }
        if probe.audio {
            let trim = cut("atrim", false, start, part.end_ms);
            chains.push(format!(
                "[{index}:a:0]{trim}asetpts=PTS-STARTPTS,{}[a{index}]",
                voiced()
            ));
        } else {
            // A silent piece gets silence of its own length.
            chains.push(format!(
                "anullsrc=r={SOUND_RATE}:cl=stereo,atrim=duration={}[a{index}]",
                seconds(kept_ms(part, probe).max(1))
            ));
        }
        ends.push(format!("[a{index}]"));
    }
    let (ends, count) = (ends.concat(), parts.len());
    chains.push(if sound {
        format!("{ends}concat=n={count}:v=1:a=1[v][a]")
    } else {
        format!("{ends}concat=n={count}:v=1:a=0[v]")
    });
    chains.join(";")
}

/// The filters that bring a picture to the size of the join, bars around a
/// picture of another shape.
fn fitted(width: u32, height: u32) -> String {
    format!(
        "scale={width}:{height}:force_original_aspect_ratio=decrease:{SCALING}:\
         {COLOURS},pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,setsar=1"
    )
}

/// The filters that bring a sound to the one of the join.
fn voiced() -> String {
    format!("aresample={SOUND_RATE},aformat=sample_fmts=fltp:channel_layouts=stereo")
}

/// A join with transitions, counted in frames of the written clip.
struct Layout {
    /// The frame rate of the join.
    rate: (u32, u32),
    /// How long every piece is.
    frames: Vec<u64>,
    /// How long every piece takes to come in; zero is a cut.
    fades: Vec<u64>,
}

impl Layout {
    /// The layout of a join that has a transition; none when every piece
    /// follows the one before it frame after frame.
    fn of(parts: &[Part<'_>], probes: &[Probe]) -> Option<Self> {
        let rate = ratio(probes.first()?.fps);
        let count = |ms: u64| {
            let (frames, seconds) = (u64::from(rate.0), u64::from(rate.1));
            (ms * frames + 500 * seconds) / (1000 * seconds)
        };
        let frames: Vec<u64> = parts
            .iter()
            .zip(probes)
            .map(|(part, probe)| count(kept_ms(part, probe)).max(1))
            .collect();
        let fades: Vec<u64> = parts
            .iter()
            .enumerate()
            .map(|(index, part)| {
                if index == 0 || part.transition.filter().is_none() {
                    return 0;
                }
                // A piece comes in and goes out within its own length.
                let room = frames[index - 1].min(frames[index]) / 2;
                Some(count(part.fade_ms).min(room))
                    .filter(|fade| *fade >= SHORTEST_FADE)
                    .unwrap_or(0)
            })
            .collect();
        fades.iter().any(|fade| *fade > 0).then_some(Self {
            rate,
            frames,
            fades,
        })
    }

    /// The time of a number of frames, in microseconds.
    fn micros(&self, frames: u64) -> u64 {
        frames * u64::from(self.rate.1) * 1_000_000 / u64::from(self.rate.0)
    }

    /// The time of a number of frames, in seconds as FFmpeg takes them.
    fn time(&self, frames: u64) -> String {
        let micros = self.micros(frames);
        format!("{}.{:06}", micros / 1_000_000, micros % 1_000_000)
    }

    /// How long the joined clip is.
    fn length_ms(&self) -> u64 {
        let frames = self.frames.iter().sum::<u64>() - self.fades.iter().sum::<u64>();
        self.micros(frames) / 1000
    }
}

/// The filter graph of a join with transitions. Every piece is brought to
/// the size and the frame rate of the first one and to its counted length,
/// then the pieces are put together two at a time: one after the other at
/// a cut, one over the end of the other at a transition.
fn faded(parts: &[Part<'_>], probes: &[Probe], layout: &Layout) -> String {
    let first = probes[0];
    let (width, height) = (even(first.width), even(first.height));
    let sound = probes.iter().any(|probe| probe.audio);
    let mut chains = Vec::new();
    for (index, (part, probe)) in parts.iter().zip(probes).enumerate() {
        let start = start_ms(part, probe);
        let frames = layout.frames[index];
        let trim = cut(
            "trim",
            part.continues && part.start_ms == 0,
            start,
            part.end_ms,
        );
        // The same time base for every piece: a transition asks for it.
        chains.push(format!(
            "[{index}:v:0]{trim}setpts=PTS-STARTPTS,fps={},{},\
             tpad=stop_mode=clone:stop_duration={HELD},trim=end_frame={frames},\
             settb=AVTB[v{index}]",
            rate(first.fps),
            fitted(width, height)
        ));
        if !sound {
            continue;
        }
        let length = layout.time(frames);
        if probe.audio {
            let trim = cut("atrim", false, start, part.end_ms);
            chains.push(format!(
                "[{index}:a:0]{trim}asetpts=PTS-STARTPTS,{},apad,\
                 atrim=duration={length}[a{index}]",
                voiced()
            ));
        } else {
            chains.push(format!(
                "anullsrc=r={SOUND_RATE}:cl=stereo,atrim=duration={length}[a{index}]"
            ));
        }
    }
    let (mut picture, mut tone) = (String::from("[v0]"), String::from("[a0]"));
    let mut length = layout.frames[0];
    for (index, part) in parts.iter().enumerate().skip(1) {
        let last = index + 1 == parts.len();
        let (next_picture, next_tone) = if last {
            (String::from("[v]"), String::from("[a]"))
        } else {
            (format!("[x{index}]"), format!("[y{index}]"))
        };
        let fade = layout.fades[index];
        // How the picture and the sound of the piece join what is before it.
        let (seen, heard) = part.transition.filter().filter(|_| fade > 0).map_or_else(
            || {
                (
                    String::from("concat=n=2:v=1:a=0"),
                    String::from("concat=n=2:v=0:a=1"),
                )
            },
            |name| {
                let (took, from) = (layout.time(fade), layout.time(length - fade));
                (
                    format!("xfade=transition={name}:duration={took}:offset={from}"),
                    format!("acrossfade=d={took}"),
                )
            },
        );
        chains.push(format!("{picture}[v{index}]{seen}{next_picture}"));
        if sound {
            chains.push(format!("{tone}[a{index}]{heard}{next_tone}"));
        }
        length += layout.frames[index] - fade;
        (picture, tone) = (next_picture, next_tone);
    }
    chains.join(";")
}

/// The last lines of what FFmpeg printed.
fn last_lines(text: &str) -> String {
    let lines: Vec<&str> = text
        .split(['\n', '\r'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    lines[lines.len().saturating_sub(LOG_LINES)..].join("\n")
}

/// `HH:MM:SS.cc` in milliseconds.
fn clock_ms(text: &str) -> Option<u64> {
    let mut fields = text.trim().split(':');
    let hours: u64 = fields.next()?.parse().ok()?;
    let minutes: u64 = fields.next()?.parse().ok()?;
    let seconds: f64 = fields.next()?.parse().ok()?;
    if fields.next().is_some() || seconds < 0.0 {
        return None;
    }
    Some((hours * 60 + minutes) * 60_000 + (seconds * 1000.0).round() as u64)
}

/// How much of the result is written, by the last progress line of a log.
fn written_ms(log: &str) -> Option<u64> {
    let from = log.rfind("time=")? + "time=".len();
    let rest = &log[from..];
    let end = rest
        .find(|letter: char| letter.is_whitespace())
        .unwrap_or(rest.len());
    clock_ms(&rest[..end])
}

/// Splits the description of a stream at the commas outside brackets.
fn fields(line: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut depth = 0u32;
    let mut start = 0;
    for (index, letter) in line.char_indices() {
        match letter {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                found.push(line[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    found.push(line[start..].trim());
    found
}

/// `1280x704` at the start of a field.
fn size_of(field: &str) -> Option<(u32, u32)> {
    let (width, height) = field.split_whitespace().next()?.split_once('x')?;
    let (width, height) = (width.parse().ok()?, height.parse().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

/// Reads what FFmpeg tells about a source.
fn parse(text: &str) -> Option<Probe> {
    let mut duration_ms = 0;
    let mut picture = None;
    let mut audio = false;
    for line in text.lines().map(str::trim_start) {
        if let Some(rest) = line.strip_prefix("Duration: ") {
            duration_ms = rest.split(',').next().and_then(clock_ms).unwrap_or(0);
        } else if line.starts_with("Stream #") {
            if let Some((_, stream)) = line.split_once(": Video: ") {
                if picture.is_some() {
                    continue;
                }
                let fields = fields(stream);
                let size = fields.iter().find_map(|field| size_of(field));
                let speed = |unit: &str| {
                    fields.iter().find_map(|field| {
                        field
                            .strip_suffix(unit)
                            .and_then(|value| value.trim().parse::<f64>().ok())
                            .filter(|value| *value > 0.0)
                    })
                };
                if let Some((width, height)) = size {
                    let fps = speed(" fps").or_else(|| speed(" tbr")).unwrap_or(0.0);
                    picture = Some((width, height, fps));
                }
            } else if line.contains(": Audio: ") {
                audio = true;
            }
        }
    }
    let (width, height, fps) = picture?;
    Some(Probe {
        width,
        height,
        fps,
        duration_ms,
        audio,
    })
}

/// What the live tests of this crate share.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// The program of the workspace tools, when it is there.
    pub(crate) fn program() -> Option<PathBuf> {
        let name = if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        };
        let program = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tools/ffmpeg")
            .join(name);
        program.is_file().then_some(program)
    }

    /// FFmpeg of the workspace tools, when it is there: the live tests run
    /// the real program and are skipped without it.
    pub(crate) fn live() -> Option<(Media, tempfile::TempDir)> {
        let folder = tempfile::tempdir().ok()?;
        Some((Media::at(program()?, folder.path().join("logs")), folder))
    }

    /// Writes a test clip: moving bars, with a tone when `sound` is set.
    pub(crate) fn sample(
        media: &Media,
        target: &Path,
        size: &str,
        fps: u32,
        seconds: u32,
        sound: bool,
    ) {
        let mut arguments: Vec<OsString> = vec![
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            format!("testsrc=size={size}:rate={fps}:duration={seconds}").into(),
        ];
        if sound {
            arguments.extend([
                "-f".into(),
                "lavfi".into(),
                "-i".into(),
                format!("sine=frequency=440:duration={seconds}").into(),
            ]);
        }
        arguments.extend(encoding(sound));
        arguments.push(target.into());
        media
            .write(&arguments, 0, &CancelToken::new(), &|_, _| {})
            .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::testing::{live, sample};
    use super::*;
    use crate::generate::decode_image;

    const MP4: &str = "\
Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'clip.mp4':
  Metadata:
    major_brand     : isom
    comment         : Stream #0:0: Video: fake, 10x10, Duration: 00:59:00.00
  Duration: 00:00:05.04, start: 0.000000, bitrate: 2301 kb/s
  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, bt709, progressive), 1280x704 [SAR 1:1 DAR 20:11], 2166 kb/s, 24 fps, 24 tbr, 12288 tbn (default)
    Metadata:
      handler_name    : VideoHandler
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, stereo, fltp, 128 kb/s (default)
At least one output file must be specified
";

    const AVI: &str = "\
Input #0, avi, from 'clip.avi':
  Duration: 00:01:02.50, start: 0.000000, bitrate: 31422 kb/s
  Stream #0:0: Video: mjpeg (Baseline) (MJPG / 0x47504A4D), yuvj420p(pc, bt470bg/unknown/unknown), 832x480, 31430 kb/s, 23.98 fps, 23.98 tbr, 16 tbn
";

    #[test]
    fn a_source_is_read_from_what_ffmpeg_tells() {
        assert_eq!(
            parse(MP4),
            Some(Probe {
                width: 1280,
                height: 704,
                fps: 24.0,
                duration_ms: 5040,
                audio: true,
            })
        );
        assert_eq!(
            parse(AVI),
            Some(Probe {
                width: 832,
                height: 480,
                fps: 23.98,
                duration_ms: 62_500,
                audio: false,
            })
        );
        assert_eq!(parse("clip.txt: Invalid data found"), None);
        // A file with sound alone is no clip.
        assert_eq!(
            parse("  Duration: N/A\n  Stream #0:0: Audio: mp3, 44100 Hz, stereo"),
            None
        );
    }

    #[test]
    fn rates_and_times_are_written_as_ffmpeg_takes_them() {
        assert_eq!(rate(24.0), "24");
        assert_eq!(rate(23.98), "24000/1001");
        assert_eq!(rate(29.97), "30000/1001");
        assert_eq!(rate(12.5), "12500/1000");
        assert_eq!(rate(0.0), "24");
        assert_eq!(seconds(5040), "5.040");
        assert_eq!(clock_ms("00:01:02.50"), Some(62_500));
        assert_eq!(clock_ms("N/A"), None);
        assert_eq!(
            written_ms(
                "frame= 10 time=00:00:01.00 bitrate=1\rframe= 48 time=00:00:02.00 bitrate=2"
            ),
            Some(2000)
        );
        assert_eq!(written_ms("frame= 0 time=N/A bitrate=N/A"), None);
        assert_eq!(even(705), 704);
    }

    fn probe(audio: bool) -> Probe {
        Probe {
            width: 1280,
            height: 705,
            fps: 24.0,
            duration_ms: 5000,
            audio,
        }
    }

    #[test]
    fn silent_pieces_are_joined_without_the_repeated_frame() {
        let (first, second) = (Path::new("a.mp4"), Path::new("b.mp4"));
        let parts = [
            Part::whole(first),
            Part {
                continues: true,
                ..Part::whole(second)
            },
        ];
        let graph = graph(&parts, &[probe(false), probe(false)]);
        assert_eq!(
            graph,
            "[0:v:0]setpts=PTS-STARTPTS,fps=24,\
             scale=1280:704:force_original_aspect_ratio=decrease:\
             flags=lanczos+accurate_rnd+full_chroma_int:\
             out_color_matrix=bt709:out_range=tv,format=yuv420p,\
             pad=1280:704:(ow-iw)/2:(oh-ih)/2,setsar=1[v0];\
             [1:v:0]trim=start_frame=1,setpts=PTS-STARTPTS,fps=24,\
             scale=1280:704:force_original_aspect_ratio=decrease:\
             flags=lanczos+accurate_rnd+full_chroma_int:\
             out_color_matrix=bt709:out_range=tv,format=yuv420p,\
             pad=1280:704:(ow-iw)/2:(oh-ih)/2,setsar=1[v1];\
             [v0][v1]concat=n=2:v=1:a=0[v]"
        );
    }

    #[test]
    fn sound_is_kept_and_a_silent_piece_gets_silence() {
        let (first, second) = (Path::new("a.mp4"), Path::new("b.mp4"));
        let parts = [
            Part {
                start_ms: 500,
                end_ms: 4000,
                ..Part::whole(first)
            },
            Part {
                continues: true,
                ..Part::whole(second)
            },
        ];
        let graph = graph(&parts, &[probe(true), probe(false)]);
        assert!(graph.contains("[0:v:0]trim=start=0.500:end=4.000,setpts"));
        assert!(graph.contains("[0:a:0]atrim=start=0.500:end=4.000,asetpts=PTS-STARTPTS"));
        // The second piece loses one frame of 24 a second: 42 ms.
        assert!(graph.contains("anullsrc=r=48000:cl=stereo,atrim=duration=4.958[a1]"));
        assert!(graph.ends_with("[v0][a0][v1][a1]concat=n=2:v=1:a=1[v][a]"));
        assert_eq!(kept_ms(&parts[0], &probe(true)), 3500);

        // A piece cut at its start by hand keeps the cut.
        let cut = Part {
            start_ms: 1000,
            continues: true,
            ..Part::whole(second)
        };
        let graph = super::graph(&[cut], &[probe(true)]);
        assert!(graph.contains("[0:v:0]trim=start=1.000,"));
        assert!(graph.contains("[0:a:0]atrim=start=1.000,"));
    }

    #[test]
    fn a_transition_lies_over_the_end_of_the_piece_before() {
        let (first, second, third) = (Path::new("a.mp4"), Path::new("b.mp4"), Path::new("c.mp4"));
        let parts = [
            // A transition of the first piece has nothing to lie over.
            Part {
                transition: Transition::Fade,
                fade_ms: 1000,
                ..Part::whole(first)
            },
            Part {
                transition: Transition::Fade,
                fade_ms: 500,
                ..Part::whole(second)
            },
            Part::whole(third),
        ];
        let probes = [probe(true), probe(false), probe(false)];
        let layout = Layout::of(&parts, &probes).unwrap();
        // Five seconds of 24 frames each, half a second of them shared.
        assert_eq!(layout.frames, [120, 120, 120]);
        assert_eq!(layout.fades, [0, 12, 0]);
        assert_eq!(layout.length_ms(), 14_500);

        let graph = faded(&parts, &probes, &layout);
        assert!(graph.contains(
            "setsar=1,tpad=stop_mode=clone:stop_duration=2,trim=end_frame=120,settb=AVTB[v1]"
        ));
        assert!(graph.contains(",apad,atrim=duration=5.000000[a0]"));
        assert!(graph.contains("anullsrc=r=48000:cl=stereo,atrim=duration=5.000000[a1]"));
        assert!(
            graph.contains("[v0][v1]xfade=transition=fade:duration=0.500000:offset=4.500000[x1]")
        );
        assert!(graph.contains("[a0][a1]acrossfade=d=0.500000[y1]"));
        // The cut after it follows the nine and a half seconds joined so far.
        assert!(graph.contains("[x1][v2]concat=n=2:v=1:a=0[v]"));
        assert!(graph.ends_with("[y1][a2]concat=n=2:v=0:a=1[a]"));

        // A transition takes no more than half of the shorter piece, and
        // one too short to be seen is a cut.
        let long = Part {
            transition: Transition::Black,
            fade_ms: 9000,
            ..Part::whole(second)
        };
        let layout = Layout::of(&[parts[0], long], &probes[..2]).unwrap();
        assert_eq!(layout.fades, [0, 60]);
        let short = Part {
            fade_ms: 40,
            ..long
        };
        assert!(Layout::of(&[parts[0], short], &probes[..2]).is_none());
        // Cuts alone are joined as before.
        assert!(Layout::of(&[parts[0], parts[2]], &probes[..2]).is_none());
    }

    #[test]
    fn live_pieces_are_joined_with_transitions() {
        let Some((media, folder)) = live() else {
            return;
        };
        let cancel = CancelToken::new();
        let first = folder.path().join("first.mp4");
        let second = folder.path().join("second.mp4");
        let third = folder.path().join("third.mp4");
        sample(&media, &first, "320x240", 24, 2, true);
        sample(&media, &second, "640x360", 30, 1, false);
        sample(&media, &third, "320x240", 24, 2, true);

        let coming = |file, transition, fade_ms| Part {
            transition,
            fade_ms,
            ..Part::whole(file)
        };
        // A cut and every kind of transition, between pieces of two sizes
        // and frame rates, with sound and without.
        let parts = [
            Part::whole(&first),
            coming(&second, Transition::Fade, 500),
            Part::whole(&third),
            coming(&first, Transition::Black, 500),
            coming(&third, Transition::Slide, 300),
            coming(&second, Transition::Wipe, 200),
        ];
        let joined = folder.path().join("faded.mp4");
        media.join(&parts, &joined, &cancel, &|_, _| {}).unwrap();
        let probe = media.probe(&joined).unwrap();
        assert_eq!((probe.width, probe.height), (320, 240));
        assert!((probe.fps - 24.0).abs() < 0.01);
        assert!(probe.audio);
        // Ten seconds of pieces, a second and a half of them shared.
        assert!((8400..=8650).contains(&probe.duration_ms), "{probe:?}");

        // Silent pieces are joined the same way.
        let silent = folder.path().join("silent.mp4");
        let parts = [Part::whole(&second), coming(&second, Transition::Fade, 400)];
        media.join(&parts, &silent, &cancel, &|_, _| {}).unwrap();
        let probe = media.probe(&silent).unwrap();
        assert!(!probe.audio);
        assert!((1500..=1700).contains(&probe.duration_ms), "{probe:?}");
    }

    #[test]
    fn frames_are_named_by_number_whatever_the_folder_is() {
        let pattern = pattern(Path::new("work 100%"));
        let text = pattern.to_string_lossy();
        assert!(text.starts_with("work 100%%"));
        assert!(text.ends_with("%06d.png"));
    }

    #[test]
    fn live_clips_are_probed_joined_and_taken_apart() {
        let Some((media, folder)) = live() else {
            return;
        };
        let cancel = CancelToken::new();
        let first = folder.path().join("first clip.mp4");
        let second = folder.path().join("second.mp4");
        sample(&media, &first, "320x240", 24, 2, true);
        sample(&media, &second, "640x360", 30, 1, false);

        let probe = media.probe(&first).unwrap();
        assert_eq!((probe.width, probe.height), (320, 240));
        assert!((probe.fps - 24.0).abs() < 0.01);
        assert!(probe.audio);
        assert!((1900..=2200).contains(&probe.duration_ms));
        assert!(!media.probe(&second).unwrap().audio);
        assert_eq!(
            media
                .probe(&folder.path().join("absent.mp4"))
                .unwrap_err()
                .code,
            "mediaFailed"
        );

        let frame = folder.path().join("last.png");
        media.last_frame(&first, &frame, &cancel).unwrap();
        let picture = decode_image(&fs::read(&frame).unwrap()).unwrap();
        assert_eq!((picture.width(), picture.height()), (320, 240));

        // A frame in the middle differs from the last one; a moment after
        // the end gives the last one.
        let middle = folder.path().join("middle.png");
        media.joint(&first, 1000, &middle, &cancel).unwrap();
        assert_ne!(fs::read(&middle).unwrap(), fs::read(&frame).unwrap());
        let beyond = folder.path().join("beyond.png");
        media.joint(&first, 60_000, &beyond, &cancel).unwrap();
        assert_eq!(fs::read(&beyond).unwrap(), fs::read(&frame).unwrap());

        // The second piece continues the first: 48 frames and 30 - 1 frames
        // of 30 a second brought to 24 a second.
        let joined = folder.path().join("joined.mp4");
        let parts = [
            Part::whole(&first),
            Part {
                continues: true,
                ..Part::whole(&second)
            },
        ];
        let steps = Cell::new(0u32);
        media
            .join(&parts, &joined, &cancel, &|done, all| {
                assert!(done <= all);
                steps.set(steps.get() + 1);
            })
            .unwrap();
        let probe = media.probe(&joined).unwrap();
        assert_eq!((probe.width, probe.height), (320, 240));
        assert!((probe.fps - 24.0).abs() < 0.01);
        assert!(probe.audio);
        assert!((2850..=3150).contains(&probe.duration_ms), "{probe:?}");

        let frames = folder.path().join("frames");
        let count = media.frames(&first, &frames, &cancel, &|_, _| {}).unwrap();
        assert_eq!(count, 48);
        let again = folder.path().join("again.mp4");
        media
            .assemble(
                &frames,
                24.0,
                Some(&first),
                Some((640, 480)),
                &again,
                &cancel,
                &|_, _| {},
            )
            .unwrap();
        let probe = media.probe(&again).unwrap();
        assert_eq!((probe.width, probe.height), (640, 480));
        assert!(probe.audio);
        assert!((1900..=2200).contains(&probe.duration_ms));

        let copy = folder.path().join("copy.mp4");
        media.convert(&second, &copy, &cancel, &|_, _| {}).unwrap();
        let probe = media.probe(&copy).unwrap();
        assert_eq!((probe.width, probe.height), (640, 360));
        assert!(!probe.audio);

        // A clip written again keeps its colours.
        let colours = |clip: &Path| {
            let frame = folder.path().join("colours.png");
            media.last_frame(clip, &frame, &cancel).unwrap();
            decode_image(&fs::read(&frame).unwrap()).unwrap().to_rgb8()
        };
        let (before, after) = (colours(&second), colours(&copy));
        let difference: u64 = before
            .iter()
            .zip(after.iter())
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        assert!(difference / (before.len() as u64) < 4, "{difference}");
    }

    #[test]
    fn a_cancelled_run_leaves_with_the_cancel_error() {
        let Some((media, folder)) = live() else {
            return;
        };
        let clip = folder.path().join("clip.mp4");
        sample(&media, &clip, "320x240", 24, 1, false);
        let cancel = CancelToken::new();
        cancel.cancel();
        let error = media
            .convert(&clip, &folder.path().join("copy.mp4"), &cancel, &|_, _| {})
            .unwrap_err();
        assert!(error.is_cancelled());
    }
}
