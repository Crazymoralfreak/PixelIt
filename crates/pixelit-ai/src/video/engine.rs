//! The built-in video engine: stable-diffusion.cpp, a component of the
//! catalogue, run once for every clip.
//!
//! A recipe tells what a model needs: which file goes to which parameter of
//! the program, the frame rate, the lengths in frames the model takes, the
//! size and the sampler settings. The files of a recipe come with a kit.
//! The program writes an AVI file, which keeps the sound of a model that
//! makes one; FFmpeg then writes the MP4 file the history keeps.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use pixelit_core::ops::resize::resize_to;
use pixelit_core::pipeline::ResizeFilter;
use pixelit_core::{CancelToken, Error, Image, Result};
use pixelit_engine::Paths;

use super::media::{self, Media};
use super::{
    failed, free_file, fresh_seed, ratio_of, Made, Progress, SourceChoice, TaskChoice,
    TemplateChoice, VideoRequest, VideoSource, VideoTask,
};
use crate::config::AiSettings;
use crate::generate::{opaque_png, sdcpp_program};
use crate::kits;
use crate::program::{self, End};

/// Longest wait for one clip.
const TIMEOUT: Duration = Duration::from_hours(3);

/// Lines of the log a failure is told with.
const LOG_LINES: usize = 8;

/// Shapes offered for a clip from a text.
const ASPECTS: [&str; 5] = ["16:9", "9:16", "1:1", "4:3", "3:4"];

/// The shape of a clip when the request names none.
const DEFAULT_RATIO: f64 = 16.0 / 9.0;

/// The scale progress is told on, with the parts of it the stages end at:
/// the sampler, the decoding of the frames, and the writing of the file.
const WHOLE: u32 = 1000;
const SAMPLED: u32 = 600;
const DECODED: u32 = 900;

/// The lines of the log the stages start with.
const SAMPLING_STARTED: &str = "sampling started";
const SAMPLING_COMPLETED: &str = "sampling completed";

/// A parameter of the program that takes a model file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Diffusion,
    HighNoise,
    T5,
    Llm,
    Connectors,
    Vae,
    AudioVae,
}

impl Input {
    pub const fn flag(self) -> &'static str {
        match self {
            Self::Diffusion => "--diffusion-model",
            Self::HighNoise => "--high-noise-diffusion-model",
            Self::T5 => "--t5xxl",
            Self::Llm => "--llm",
            Self::Connectors => "--embeddings-connectors",
            Self::Vae => "--vae",
            Self::AudioVae => "--audio-vae",
        }
    }
}

/// What a model needs to make a clip.
#[derive(Clone, Copy, Debug)]
pub struct Recipe {
    /// The name the form and the history keep; the kit with the files has
    /// the same one.
    pub id: &'static str,
    pub name: &'static str,
    /// The files of the kit, each with the parameter it goes to.
    pub inputs: &'static [(Input, &'static str)],
    pub tasks: &'static [VideoTask],
    pub fps: u32,
    /// A clip has `step * n + rest` frames.
    pub step: u32,
    pub rest: u32,
    /// Pixels of a frame.
    pub area: u64,
    /// The step both sides of a frame stand on.
    pub grid: u32,
    /// Steps of the sampler; zero leaves them to the program.
    pub steps: u32,
    /// The weight of the prompt. A model distilled to `1` takes no words
    /// for what a clip must not have.
    pub cfg: f32,
    /// The shift of the flow; zero leaves it to the program.
    pub shift: f32,
    /// Lengths offered, in seconds, and the one chosen at first.
    pub durations: &'static [u32],
    pub duration: u32,
    /// What a clip must not have, when the request names nothing.
    pub negative: &'static str,
    /// Whether the clip comes with sound.
    pub sound: bool,
    /// Further parameters of the program.
    pub arguments: &'static [&'static str],
}

/// Wan 2.2 TI2V 5B: a clip from a text or from a picture, 720p at 24 frames
/// a second.
pub static WAN: Recipe = Recipe {
    id: "wan22-gguf",
    name: "Wan 2.2 (5B) GGUF",
    inputs: &[
        (Input::Diffusion, "Wan2.2-TI2V-5B-Q5_K_M.gguf"),
        (Input::T5, "umt5-xxl-encoder-Q5_K_M.gguf"),
        (Input::Vae, "wan2.2_vae.safetensors"),
    ],
    tasks: &[VideoTask::Text, VideoTask::Image],
    fps: 24,
    step: 4,
    rest: 1,
    area: 1280 * 704,
    grid: 32,
    steps: 20,
    cfg: 5.0,
    shift: 5.0,
    durations: &[2, 3, 4, 5],
    duration: 5,
    negative: "blurry, low quality, distorted, static picture, watermark, subtitles, text, \
               jpeg artifacts, extra fingers, deformed hands, deformed face",
    sound: false,
    // The frames are decoded in large tiles: a third of the time small
    // ones take, and within the memory of a card of 8 GB.
    arguments: &[
        "--sampling-method",
        "euler",
        "--vae-tiling",
        "--vae-tile-size",
        "512",
        "--vae-tile-overlap",
        "0.25",
    ],
};

/// LTX-2.3 Distilled: a clip with sound in eight steps.
pub static LTX: Recipe = Recipe {
    id: "ltx23-gguf",
    name: "LTX-2.3 Distilled GGUF",
    inputs: &[
        (Input::Diffusion, "ltx-2.3-22b-distilled-1.1-Q4_K_M.gguf"),
        (Input::Llm, "gemma-3-12b-it-qat-UD-Q4_K_XL.gguf"),
        (
            Input::Connectors,
            "ltx-2.3-22b-distilled_embeddings_connectors.safetensors",
        ),
        (Input::Vae, "ltx-2.3-22b-distilled_video_vae.safetensors"),
        (
            Input::AudioVae,
            "ltx-2.3-22b-distilled_audio_vae.safetensors",
        ),
    ],
    tasks: &[VideoTask::Text, VideoTask::Image],
    fps: 24,
    step: 8,
    rest: 1,
    area: 1024 * 576,
    grid: 32,
    steps: 8,
    cfg: 1.0,
    shift: 0.0,
    durations: &[3, 5, 8, 10],
    duration: 5,
    negative: "",
    sound: true,
    arguments: &["--sampling-method", "euler", "--offload-to-cpu"],
};

/// MiniMax H3 FL2VA: a clip with sound, up to fifteen seconds long.
pub static H3: Recipe = Recipe {
    id: "minimax-h3-gguf",
    name: "MiniMax H3 (FL2VA)",
    inputs: &[
        (Input::Diffusion, "minimax_h3_fl2va_pruned-Q4_K_M.gguf"),
        (Input::Llm, "qwen3vl_32b_minimax_h3-Q4_K_M.gguf"),
        (Input::Vae, "minimax_h3_video_vae_fp16.safetensors"),
        (Input::AudioVae, "minimax_h3_audio_vae_fp32.safetensors"),
    ],
    tasks: &[VideoTask::Text, VideoTask::Image],
    fps: 24,
    step: 17,
    rest: 5,
    area: 1344 * 768,
    grid: 32,
    steps: 0,
    cfg: 1.0,
    shift: 0.0,
    durations: &[5, 10, 15],
    duration: 5,
    negative: "",
    sound: true,
    arguments: &[
        "--sampling-method",
        "euler",
        "--rng",
        "cpu",
        "--offload-to-cpu",
    ],
};

impl Recipe {
    /// Frames of a clip of `seconds`: the length the model takes that is
    /// nearest to it.
    pub fn frames(&self, seconds: u32) -> u32 {
        let step = self.step.max(1);
        let wanted = seconds.max(1).saturating_mul(self.fps.max(1));
        let count = (wanted.saturating_sub(self.rest) + step / 2) / step;
        count.max(1) * step + self.rest
    }

    /// The size of a frame of the given shape. A picture that already
    /// stands on the grid and has about the area of the model keeps its
    /// size, so a clip continued from its last frame is not scaled.
    pub fn size(&self, ratio: f64, picture: Option<(u32, u32)>) -> (u32, u32) {
        let grid = self.grid.max(1);
        if let Some((width, height)) = picture {
            let area = u64::from(width) * u64::from(height);
            let fits = width % grid == 0
                && height % grid == 0
                && area * 2 >= self.area
                && area * 10 <= self.area * 11;
            if fits {
                return (width, height);
            }
        }
        let side = |value: f64| ((value / f64::from(grid)).round() as u32).max(4) * grid;
        let height = (self.area as f64 / ratio).sqrt();
        (side(height * ratio), side(height))
    }

    /// Whether the model takes words for what a clip must not have.
    fn takes_negative(&self) -> bool {
        self.cfg > 1.0
    }

    fn choice(&self) -> TemplateChoice {
        TemplateChoice {
            id: self.id.to_owned(),
            name: self.name.to_owned(),
            duration: self.duration,
            aspect: String::from(ASPECTS[0]),
            negative: self.takes_negative(),
            durations: self.durations.to_vec(),
        }
    }
}

/// The folder of PixelIt for the model files of the engine. A file that is
/// already in a shared folder of its kind is read from there.
pub fn folder(paths: &Paths) -> PathBuf {
    paths.models().join("video")
}

/// Whether the programs are installed: the engine and FFmpeg.
pub fn ready(paths: &Paths) -> bool {
    sdcpp_program(paths).is_ok() && media::ready(paths)
}

/// The engine as a source: a clip from a text and from a picture, with the
/// models whose files are in place.
pub fn choice(paths: &Paths, settings: &AiSettings) -> SourceChoice {
    let ready = ready(paths);
    let placed: Vec<&Recipe> = kits::recipes()
        .filter(|recipe| kits::recipe_files(paths, &settings.apps, recipe).is_some())
        .collect();
    let tasks = [VideoTask::Text, VideoTask::Image]
        .into_iter()
        .map(|task| {
            let own: Vec<TemplateChoice> = placed
                .iter()
                .filter(|recipe| recipe.tasks.contains(&task))
                .map(|recipe| recipe.choice())
                .collect();
            // Without a model the form shows what the first kit will take.
            let shown = own.first().cloned().unwrap_or_else(|| WAN.choice());
            TaskChoice {
                task,
                missing: String::from(if !ready {
                    "engine"
                } else if own.is_empty() {
                    "kit"
                } else {
                    ""
                }),
                durations: shown.durations.clone(),
                duration: shown.duration,
                aspects: if task == VideoTask::Text {
                    ASPECTS.iter().map(|aspect| (*aspect).to_owned()).collect()
                } else {
                    Vec::new()
                },
                aspect: shown.aspect.clone(),
                resolutions: Vec::new(),
                resolution: String::new(),
                seed: true,
                negative: shown.negative,
                longest: 0,
                templates: own,
                // The setup of local video installs what the engine lacks.
                kit: String::new(),
            }
        })
        .collect();
    SourceChoice {
        source: VideoSource::Builtin,
        name: VideoSource::Builtin.name().to_owned(),
        remote: false,
        host: String::new(),
        tasks,
    }
}

/// One run of the program.
#[derive(Debug)]
struct Run<'a> {
    recipe: &'a Recipe,
    files: &'a [(Input, PathBuf)],
    prompt: &'a Path,
    negative: Option<&'a Path>,
    picture: Option<&'a Path>,
    width: u32,
    height: u32,
    frames: u32,
    seed: u64,
    output: &'a Path,
}

/// The parameters of a run, in the order the program is given them.
fn arguments(run: &Run<'_>) -> Vec<String> {
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let recipe = run.recipe;
    let mut list: Vec<String> = vec!["-M".into(), "vid_gen".into()];
    for (input, file) in run.files {
        list.extend([input.flag().to_owned(), text(file)]);
    }
    list.extend(["--prompt-file".to_owned(), text(run.prompt)]);
    if let Some(negative) = run.negative {
        list.extend(["--negative-prompt-file".to_owned(), text(negative)]);
    }
    if let Some(picture) = run.picture {
        list.extend(["-i".to_owned(), text(picture)]);
    }
    list.extend(["-W".to_owned(), run.width.to_string()]);
    list.extend(["-H".to_owned(), run.height.to_string()]);
    list.extend(["--video-frames".to_owned(), run.frames.to_string()]);
    list.extend(["--fps".to_owned(), recipe.fps.to_string()]);
    if recipe.steps > 0 {
        list.extend(["--steps".to_owned(), recipe.steps.to_string()]);
    }
    list.extend(["--cfg-scale".to_owned(), recipe.cfg.to_string()]);
    if recipe.shift > 0.0 {
        list.extend(["--flow-shift".to_owned(), recipe.shift.to_string()]);
    }
    list.extend(["-s".to_owned(), run.seed.to_string()]);
    list.extend(recipe.arguments.iter().map(|word| (*word).to_owned()));
    // The file is read once more by FFmpeg: it is written as it is.
    list.extend(["--compression-quality".to_owned(), "100".to_owned()]);
    list.extend(["-o".to_owned(), text(run.output)]);
    list
}

/// The last bar of a stage in a log: the part done and the whole. A bar of
/// a stage is drawn with `=`; the bars of loading files are drawn with `#`.
fn bar(text: &str) -> Option<(u32, u32)> {
    text.split(['\n', '\r']).rev().find_map(|line| {
        let rest = line.trim_start().strip_prefix("|=")?;
        let (_, numbers) = rest.rsplit_once('|')?;
        let (done, whole) = numbers.split_whitespace().next()?.split_once('/')?;
        let (done, whole): (u32, u32) = (done.parse().ok()?, whole.parse().ok()?);
        (whole > 0 && done <= whole).then_some((done, whole))
    })
}

/// How far a run is by its log, on the scale of `WHOLE`: the sampler first,
/// then the decoding of the frames.
fn stage(log: &str) -> Option<u32> {
    let sampling = &log[log.rfind(SAMPLING_STARTED)?..];
    match sampling.rfind(SAMPLING_COMPLETED) {
        Some(end) => {
            let (done, whole) = bar(&sampling[end..]).unwrap_or((0, 1));
            Some(SAMPLED + done * (DECODED - SAMPLED) / whole)
        }
        None => bar(sampling).map(|(done, whole)| done * SAMPLED / whole),
    }
}

/// The recipe a request runs on: the one it names, or the first whose files
/// are in place and that has the task.
fn chosen(
    paths: &Paths,
    settings: &AiSettings,
    request: &VideoRequest,
) -> Result<(&'static Recipe, Vec<(Input, PathBuf)>)> {
    let asked = request.template.trim();
    let mut named = false;
    for recipe in kits::recipes() {
        if !asked.is_empty() && recipe.id != asked {
            continue;
        }
        named = true;
        if !recipe.tasks.contains(&request.task) {
            continue;
        }
        if let Some(files) = kits::recipe_files(paths, &settings.apps, recipe) {
            return Ok((recipe, files));
        }
    }
    Err(if !asked.is_empty() && !named {
        Error::new("templateMissing").with("name", asked)
    } else if request.task == VideoTask::Clip {
        Error::new("videoTaskUnsupported").with("source", VideoSource::Builtin.name())
    } else {
        Error::new("videoNoModel")
    })
}

/// Makes the clip of a request with the engine.
pub fn run(
    paths: &Paths,
    settings: &AiSettings,
    request: &VideoRequest,
    picture: Option<&Image>,
    cancel: &CancelToken,
    progress: &Progress<'_>,
) -> Result<Made> {
    let engine = sdcpp_program(paths).map_err(|_| Error::new("videoNoEngine"))?;
    let media = Media::of(paths)?;
    let (recipe, files) = chosen(paths, settings, request)?;
    let ratio = match picture {
        Some(image) if image.height() > 0 => f64::from(image.width()) / f64::from(image.height()),
        _ => ratio_of(&request.aspect).unwrap_or(DEFAULT_RATIO),
    };
    let (width, height) = recipe.size(
        ratio.clamp(0.25, 4.0),
        picture.map(|image| (image.width(), image.height())),
    );
    let seconds = if request.duration == 0 {
        recipe.duration
    } else {
        request.duration
    };
    let seed = request.seed.unwrap_or_else(fresh_seed);
    let scratch = paths
        .temp()
        .join(format!("video-{:08x}", fastrand::u32(..)));
    fs::create_dir_all(&scratch)?;
    let result = (|| -> Result<PathBuf> {
        let prompt = scratch.join("prompt.txt");
        fs::write(&prompt, request.prompt.trim())?;
        let negative = if recipe.takes_negative() {
            let file = scratch.join("negative.txt");
            let unwanted = request.negative.trim();
            fs::write(
                &file,
                if unwanted.is_empty() {
                    recipe.negative
                } else {
                    unwanted
                },
            )?;
            Some(file)
        } else {
            None
        };
        let start = match picture {
            Some(image) => {
                let file = scratch.join("start.png");
                let sized = if (image.width(), image.height()) == (width, height) {
                    opaque_png(image)?
                } else {
                    let scaled =
                        resize_to(image, width, height, ResizeFilter::Lanczos3, false, None)?;
                    opaque_png(&scaled)?
                };
                fs::write(&file, sized)?;
                Some(file)
            }
            None => None,
        };
        let output = scratch.join("clip.avi");
        let log = scratch.join("log.txt");
        let mut command = Command::new(&engine);
        command.args(arguments(&Run {
            recipe,
            files: &files,
            prompt: &prompt,
            negative: negative.as_deref(),
            picture: start.as_deref(),
            width,
            height,
            frames: recipe.frames(seconds),
            seed,
            output: &output,
        }));
        if let Some(home) = engine.parent() {
            command.current_dir(home);
        }
        progress(0, 0);
        let mut watch = || {
            if let Some(done) = stage(&program::text(&log)) {
                progress(done, WHOLE);
            }
        };
        let end = program::run(command, &log, TIMEOUT, cancel, &mut watch).map_err(failed)?;
        match end {
            End::Success if output.is_file() => {}
            End::Success | End::Failure => return Err(failed(program::tail(&log, LOG_LINES))),
            End::TimedOut => {
                return Err(Error::new("videoTooSlow").with("hours", TIMEOUT.as_secs() / 3600))
            }
            End::Cancelled => return Err(Error::cancelled()),
        }
        let target = free_file(paths, "mp4")?;
        let written = media.convert(&output, &target, cancel, &|done, whole| {
            progress(DECODED + done * (WHOLE - DECODED) / whole.max(1), WHOLE);
        });
        if written.is_err() {
            let _ = fs::remove_file(&target);
        }
        written.map(|()| target)
    })();
    let _ = fs::remove_dir_all(&scratch);
    Ok(Made {
        file: result?,
        seed,
        width,
        height,
        duration: seconds,
        model: recipe.name.to_owned(),
        template: recipe.id.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::quiet;

    #[test]
    fn a_length_is_the_nearest_one_the_model_takes() {
        // Wan: 4n + 1 frames at 24 a second.
        assert_eq!(WAN.frames(5), 121);
        assert_eq!(WAN.frames(2), 49);
        assert_eq!(WAN.frames(0), 25);
        // LTX: 8n + 1 frames.
        assert_eq!(LTX.frames(5), 121);
        assert_eq!(LTX.frames(3), 73);
        assert_eq!(LTX.frames(10), 241);
        // MiniMax H3: 17n + 5 frames.
        assert_eq!(H3.frames(5), 124);
        assert_eq!(H3.frames(10), 243);
        assert_eq!(H3.frames(15), 362);
        for seconds in 1..=15 {
            assert_eq!((H3.frames(seconds) - 5) % 17, 0);
            assert_eq!((LTX.frames(seconds) - 1) % 8, 0);
            assert_eq!((WAN.frames(seconds) - 1) % 4, 0);
        }
    }

    #[test]
    fn a_frame_stands_on_the_grid_and_a_continued_clip_keeps_its_size() {
        assert_eq!(WAN.size(16.0 / 9.0, None), (1280, 704));
        assert_eq!(WAN.size(9.0 / 16.0, None), (704, 1280));
        assert_eq!(WAN.size(1.0, None), (960, 960));
        // A photo is brought to the area of the model.
        assert_eq!(WAN.size(1.5, Some((6000, 4000))), (1152, 768));
        // The last frame of a clip of the model stays as it is.
        assert_eq!(WAN.size(1.0, Some((832, 1088))), (832, 1088));
        // A small picture is not left small.
        assert_eq!(WAN.size(1.0, Some((320, 320))), (960, 960));
        for (width, height) in [WAN.size(2.39, None), WAN.size(0.3, None)] {
            assert_eq!((width % 32, height % 32), (0, 0));
        }
    }

    #[test]
    fn the_program_is_told_the_files_the_size_and_the_length() {
        let files = [
            (Input::Diffusion, PathBuf::from("models/wan.gguf")),
            (Input::T5, PathBuf::from("models/umt5.gguf")),
            (Input::Vae, PathBuf::from("models/vae.safetensors")),
        ];
        let run = Run {
            recipe: &WAN,
            files: &files,
            prompt: Path::new("work/prompt.txt"),
            negative: Some(Path::new("work/negative.txt")),
            picture: None,
            width: 1280,
            height: 704,
            frames: 121,
            seed: 7,
            output: Path::new("work/clip.avi"),
        };
        let line = arguments(&run).join(" ");
        assert_eq!(
            line,
            "-M vid_gen --diffusion-model models/wan.gguf --t5xxl models/umt5.gguf \
             --vae models/vae.safetensors --prompt-file work/prompt.txt \
             --negative-prompt-file work/negative.txt -W 1280 -H 704 --video-frames 121 \
             --fps 24 --steps 20 --cfg-scale 5 --flow-shift 5 -s 7 --sampling-method euler \
             --vae-tiling --vae-tile-size 512 --vae-tile-overlap 0.25 \
             --compression-quality 100 -o work/clip.avi"
        );
        let from_picture = Run {
            picture: Some(Path::new("work/start.png")),
            ..run
        };
        let line = arguments(&from_picture).join(" ");
        assert!(line.contains("--negative-prompt-file work/negative.txt -i work/start.png -W"));

        // A distilled model with sound: no words against, the steps and
        // the shift of the program.
        let files = [
            (Input::Diffusion, PathBuf::from("h3.gguf")),
            (Input::Llm, PathBuf::from("qwen.gguf")),
            (Input::Vae, PathBuf::from("vae.safetensors")),
            (Input::AudioVae, PathBuf::from("audio.safetensors")),
        ];
        let line = arguments(&Run {
            recipe: &H3,
            files: &files,
            negative: None,
            width: 1344,
            height: 768,
            frames: H3.frames(15),
            ..from_picture
        })
        .join(" ");
        assert_eq!(
            line,
            "-M vid_gen --diffusion-model h3.gguf --llm qwen.gguf --vae vae.safetensors \
             --audio-vae audio.safetensors --prompt-file work/prompt.txt -i work/start.png \
             -W 1344 -H 768 --video-frames 362 --fps 24 --cfg-scale 1 -s 7 \
             --sampling-method euler --rng cpu --offload-to-cpu --compression-quality 100 \
             -o work/clip.avi"
        );
        assert!(!H3.choice().negative);
        assert!(WAN.choice().negative);
        assert_eq!(LTX.size(16.0 / 9.0, None), (1024, 576));
        assert_eq!(H3.size(16.0 / 9.0, None), (1344, 768));
    }

    #[test]
    fn progress_follows_the_stages_of_the_log() {
        let loading =
            "[I] loading 242/242 tensors from umt5.gguf\n\r  |#####     | 120/242 - 3.18GB/s\r";
        assert_eq!(stage(loading), None);
        let started = format!("{loading}\n[I] sampling started: method=euler, steps=20\n");
        assert_eq!(stage(&started), None);
        // Loading the model inside the stage is no step of it.
        let model = format!("{started}\r  |##########| 825/825 - 3.21GB/s\r\n");
        assert_eq!(stage(&model), None);
        let sampling = format!(
            "{model}\r  |==>       |  1/20 -  14.54s/it - ETA 04:36\r  |=====>    | 10/20 -   1.11it/s - ETA 00:22"
        );
        assert_eq!(stage(&sampling), Some(300));
        let sampled = format!(
            "{sampling}\r  |==========| 20/20 -   1.10it/s\r\n[I] sampling completed, taking 31.76s\n\
             [I] loading 110/196 tensors from vae.safetensors\n\r  |#####| 110/110 - 1.71GB/s\r\n"
        );
        assert_eq!(stage(&sampled), Some(600));
        let decoding = format!("{sampled}\r  |=====>    |  5/10 -   1.04it/s - ETA 00:19");
        assert_eq!(stage(&decoding), Some(750));
        let decoded =
            format!("{decoding}\r  |==========| 10/10 -   1.03it/s\r\n[I] save result video\n");
        assert_eq!(stage(&decoded), Some(900));
    }

    #[test]
    fn without_the_programs_the_source_asks_for_the_engine() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let source = choice(&paths, &AiSettings::default());
        assert_eq!(source.source, VideoSource::Builtin);
        assert!(!source.remote);
        let tasks: Vec<VideoTask> = source.tasks.iter().map(|task| task.task).collect();
        assert_eq!(tasks, [VideoTask::Text, VideoTask::Image]);
        for task in &source.tasks {
            assert_eq!(task.missing, "engine");
            assert!(task.templates.is_empty());
            assert_eq!(task.durations, [2, 3, 4, 5]);
            assert_eq!(task.duration, 5);
        }
        assert_eq!(source.tasks[0].aspects.len(), 5);
        assert!(source.tasks[1].aspects.is_empty());

        let request = VideoRequest {
            source: VideoSource::Builtin,
            prompt: String::from("rain"),
            ..VideoRequest::default()
        };
        let error = run(
            &paths,
            &AiSettings::default(),
            &request,
            None,
            &CancelToken::new(),
            &quiet,
        )
        .unwrap_err();
        assert_eq!(error.code, "videoNoEngine");
    }
}
