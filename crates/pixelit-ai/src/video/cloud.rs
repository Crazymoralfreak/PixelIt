//! Video services behind the request of the studio: Kling, Luma and Runway.
//!
//! Each one is asked the same way: a task is created, its state is read
//! until the clip is there, and the address of the clip is handed back. The
//! key of a service lies in the credential manager under its host.

use std::thread;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::{json, Value};

use pixelit_core::{CancelToken, Error, Image, Result};

use super::{
    clip_mime, nearest, Progress, SourceChoice, TaskChoice, VideoRequest, VideoSource, VideoTask,
};
use crate::config::AiSettings;
use crate::generate::{access, cloud_png};
use crate::net::{self, Net};
use crate::secrets;

const KLING: &str = "https://api-singapore.klingai.com";
const LUMA: &str = "https://agents.lumalabs.ai/v1";
const RUNWAY: &str = "https://api.dev.runwayml.com/v1";

/// The version of the Runway API these requests are written for.
const RUNWAY_VERSION: &str = "2024-11-06";

/// Pause between two looks at a task. Runway asks for five seconds at least.
const PAUSE: Duration = Duration::from_secs(5);

/// A task whose state has not changed for this long is given up.
const STALL: Duration = Duration::from_mins(20);

/// Longest wait for a request with a picture or a clip inside to be taken.
const SEND: Duration = Duration::from_mins(10);

const SHORT: Duration = Duration::from_secs(30);

/// Answers that could not be read in a row before a task is given up.
const MISSES: u32 = 5;

/// Longest clip Luma changes, in seconds.
const LUMA_LONGEST: u32 = 18;

const KLING_ASPECTS: [&str; 6] = ["16:9", "9:16", "1:1", "4:3", "3:4", "21:9"];
const LUMA_ASPECTS: [&str; 8] = ["16:9", "9:16", "1:1", "4:3", "3:4", "21:9", "3:2", "2:3"];
const RUNWAY_ASPECTS: [&str; 2] = ["16:9", "9:16"];

/// The sizes Runway makes a clip from a picture in, with their shapes.
const RUNWAY_FRAMES: [(&str, &str); 6] = [
    ("16:9", "1280:720"),
    ("9:16", "720:1280"),
    ("4:3", "1104:832"),
    ("1:1", "960:960"),
    ("3:4", "832:1104"),
    ("21:9", "1584:672"),
];

/// What a service is sent.
pub(super) struct Job<'a> {
    pub(super) request: &'a VideoRequest,
    pub(super) picture: Option<&'a Image>,
    pub(super) clip: Option<&'a [u8]>,
    pub(super) seed: u64,
}

fn base(source: VideoSource) -> &'static str {
    match source {
        VideoSource::Kling => KLING,
        VideoSource::Luma => LUMA,
        VideoSource::Runway => RUNWAY,
        VideoSource::Builtin | VideoSource::Comfy => "",
    }
}

fn owned(list: &[&str]) -> Vec<String> {
    list.iter().map(|item| (*item).to_owned()).collect()
}

/// One task of a service. `aspects` are offered for a clip from a text
/// only: a clip from a picture keeps the shape of the picture.
fn task(
    task: VideoTask,
    durations: &[u32],
    duration: u32,
    aspects: &[&str],
    resolutions: &[&str],
    resolution: &str,
) -> TaskChoice {
    let shaped = task == VideoTask::Text;
    TaskChoice {
        task,
        durations: durations.to_vec(),
        duration,
        aspects: if shaped { owned(aspects) } else { Vec::new() },
        aspect: if shaped {
            aspects.first().copied().unwrap_or_default().to_owned()
        } else {
            String::new()
        },
        resolutions: owned(resolutions),
        resolution: resolution.to_owned(),
        ..TaskChoice::default()
    }
}

/// A service as the form lists it.
pub(super) fn choice(source: VideoSource, settings: &AiSettings) -> SourceChoice {
    let host = net::host_of(base(source)).unwrap_or_default();
    let mut tasks = match source {
        VideoSource::Kling => {
            let durations = [3, 5, 10, 15, 20, 30];
            let resolutions = ["720p", "1080p", "4k"];
            [VideoTask::Text, VideoTask::Image]
                .into_iter()
                .map(|kind| task(kind, &durations, 5, &KLING_ASPECTS, &resolutions, "1080p"))
                .collect()
        }
        VideoSource::Luma => {
            let durations = [5, 10];
            let resolutions = ["540p", "720p", "1080p"];
            let mut tasks: Vec<TaskChoice> = [VideoTask::Text, VideoTask::Image]
                .into_iter()
                .map(|kind| task(kind, &durations, 5, &LUMA_ASPECTS, &resolutions, "720p"))
                .collect();
            tasks.push(TaskChoice {
                longest: LUMA_LONGEST,
                ..task(VideoTask::Clip, &[], 0, &[], &[], "")
            });
            tasks
        }
        VideoSource::Runway => {
            let durations = [3, 5, 8, 10];
            [VideoTask::Text, VideoTask::Image]
                .into_iter()
                .map(|kind| TaskChoice {
                    seed: true,
                    ..task(kind, &durations, 5, &RUNWAY_ASPECTS, &[], "")
                })
                .collect()
        }
        VideoSource::Builtin | VideoSource::Comfy => Vec::new(),
    };
    let missing = if !settings.allow_cloud {
        "cloudOff"
    } else if !secrets::has(&host) {
        "key"
    } else {
        ""
    };
    for choice in &mut tasks {
        missing.clone_into(&mut choice.missing);
    }
    SourceChoice {
        source,
        name: source.name().to_owned(),
        remote: true,
        host,
        tasks,
    }
}

fn failed(detail: impl std::fmt::Display) -> Error {
    Error::new("videoFailed").detail(detail)
}

fn unsupported(job: &Job<'_>) -> Error {
    Error::new("videoTaskUnsupported").with("source", job.request.source.name())
}

/// The picture of a job as the text a service takes inside its request.
fn picture_base64(job: &Job<'_>) -> Result<String> {
    let image = job.picture.ok_or_else(|| Error::new("videoNeedsImage"))?;
    Ok(STANDARD.encode(cloud_png(image)?))
}

/// The shape of the picture of a job.
fn picture_ratio(job: &Job<'_>) -> f64 {
    job.picture
        .filter(|image| image.height() > 0)
        .map_or(1.0, |image| {
            f64::from(image.width()) / f64::from(image.height())
        })
}

/// What a look at a task tells.
#[derive(Debug, Default)]
struct State {
    /// The address of the clip, once it is made.
    url: Option<String>,
    failure: Option<String>,
    /// Anything that changes while the task moves: its state, its progress.
    mark: String,
    percent: Option<u32>,
}

/// Looks at a task until the clip is there. The wait ends when the state
/// has not changed for `stall`, however long the whole task takes.
fn wait(
    pause: Duration,
    stall: Duration,
    cancel: &CancelToken,
    progress: &Progress<'_>,
    mut look: impl FnMut() -> Result<State>,
) -> Result<String> {
    let slice = Duration::from_millis(250).min(pause);
    let mut moved = Instant::now();
    let mut mark = String::new();
    let mut misses = 0;
    loop {
        let paused = Instant::now();
        while paused.elapsed() < pause {
            cancel.check()?;
            thread::sleep(slice);
        }
        cancel.check()?;
        let state = match look() {
            Ok(state) => {
                misses = 0;
                state
            }
            // A dropped connection says nothing about the task.
            Err(error) if error.code == "network" && misses < MISSES => {
                misses += 1;
                continue;
            }
            Err(error) => return Err(error),
        };
        if let Some(reason) = state.failure {
            return Err(failed(reason));
        }
        if let Some(url) = state.url {
            return Ok(url);
        }
        if state.mark != mark {
            mark = state.mark;
            moved = Instant::now();
        }
        if let Some(percent) = state.percent {
            progress(percent.min(100), 100);
        }
        if moved.elapsed() > stall {
            return Err(Error::new("videoStalled").with("minutes", stall.as_secs() / 60));
        }
    }
}

fn text_of(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

/// The first address of a clip in a list of results, whose items are
/// addresses or objects with a `url`.
fn first_url(list: &Value) -> Option<String> {
    list.as_array()?
        .iter()
        .filter(|item| item["type"].as_str().is_none_or(|kind| kind == "video"))
        .find_map(|item| item.as_str().or_else(|| item["url"].as_str()))
        .filter(|url| !url.is_empty())
        .map(str::to_owned)
}

// -------------------------------------------------------------------- Kling

fn kling_body(job: &Job<'_>) -> Result<(&'static str, Value)> {
    let request = job.request;
    let mut settings = json!({});
    if !request.resolution.trim().is_empty() {
        settings["resolution"] = json!(request.resolution.trim());
    }
    if request.duration > 0 {
        settings["duration"] = json!(request.duration.clamp(3, 30));
    }
    match request.task {
        VideoTask::Text => {
            if !request.aspect.trim().is_empty() {
                settings["aspect_ratio"] = json!(request.aspect.trim());
            }
            Ok((
                "text-to-video",
                json!({ "prompt": request.prompt.trim(), "settings": settings }),
            ))
        }
        VideoTask::Image => Ok((
            "image-to-video",
            json!({
                "contents": [
                    { "type": "prompt", "text": request.prompt.trim() },
                    { "type": "first_frame", "url": picture_base64(job)? },
                ],
                "settings": settings,
            }),
        )),
        VideoTask::Clip => Err(unsupported(job)),
    }
}

fn kling_state(answer: &Value) -> State {
    let task = &answer["data"][0];
    let status = task["status"].as_str().unwrap_or_default();
    let url = (status == "succeeded")
        .then(|| first_url(&task["outputs"]))
        .flatten();
    let failure = match status {
        "failed" => Some(text_of(&task["message"])),
        "succeeded" if url.is_none() => Some(String::from("the service returned no clip")),
        _ => None,
    };
    State {
        url,
        failure,
        mark: status.to_owned(),
        percent: None,
    }
}

fn kling(
    net: &Net,
    key: &str,
    job: &Job<'_>,
    cancel: &CancelToken,
    progress: &Progress<'_>,
) -> Result<String> {
    let (path, body) = kling_body(job)?;
    let answer = net.post_json(
        &format!("{KLING}/{path}/kling-4.0"),
        Some(key),
        &body,
        Some(SEND),
    )?;
    if answer["code"].as_i64().unwrap_or(0) != 0 {
        return Err(failed(text_of(&answer["message"])));
    }
    let id = answer["data"]["id"]
        .as_str()
        .ok_or_else(|| failed("the service returned no task"))?
        .to_owned();
    wait(PAUSE, STALL, cancel, progress, || {
        let answer = net.get_json(
            &format!("{KLING}/tasks?task_ids={id}"),
            Some(key),
            Some(SHORT),
        )?;
        Ok(kling_state(&answer))
    })
}

// --------------------------------------------------------------------- Luma

fn luma_body(job: &Job<'_>) -> Result<Value> {
    let request = job.request;
    if request.task == VideoTask::Clip {
        let clip = job.clip.ok_or_else(|| Error::new("videoNeedsClip"))?;
        return Ok(json!({
            "model": "ray-3.2",
            "type": "video_edit",
            "prompt": request.prompt.trim(),
            "source": {
                "data": STANDARD.encode(clip),
                "media_type": match clip_mime(&request.clip) {
                    mime if mime.starts_with("video/") => mime,
                    _ => "video/mp4",
                },
            },
            "video": { "edit": { "auto_controls": true } },
        }));
    }
    let mut video = json!({});
    if request.duration > 0 {
        video["duration"] = json!(if request.duration > 7 { "10s" } else { "5s" });
    }
    if !request.resolution.trim().is_empty() {
        video["resolution"] = json!(request.resolution.trim());
    }
    let mut body = json!({
        "model": "ray-3.2",
        "type": "video",
        "prompt": request.prompt.trim(),
    });
    match request.task {
        VideoTask::Image => {
            video["start_frame"] = json!({
                "data": picture_base64(job)?,
                "media_type": "image/png",
            });
            body["aspect_ratio"] = json!(nearest(picture_ratio(job), &LUMA_ASPECTS));
        }
        VideoTask::Text | VideoTask::Clip => {
            if !request.aspect.trim().is_empty() {
                body["aspect_ratio"] = json!(request.aspect.trim());
            }
        }
    }
    body["video"] = video;
    Ok(body)
}

fn luma_state(answer: &Value) -> State {
    let state = answer["state"].as_str().unwrap_or_default();
    let url = (state == "completed")
        .then(|| first_url(&answer["output"]))
        .flatten();
    let failure = match state {
        "failed" => {
            let reason = text_of(&answer["failure_reason"]);
            Some(if reason.is_empty() {
                text_of(&answer["failure_code"])
            } else {
                reason
            })
        }
        "completed" if url.is_none() => Some(String::from("the service returned no clip")),
        _ => None,
    };
    State {
        url,
        failure,
        mark: state.to_owned(),
        percent: None,
    }
}

fn luma(
    net: &Net,
    key: &str,
    job: &Job<'_>,
    cancel: &CancelToken,
    progress: &Progress<'_>,
) -> Result<String> {
    let body = luma_body(job)?;
    let answer = net.post_json(&format!("{LUMA}/generations"), Some(key), &body, Some(SEND))?;
    let id = answer["id"]
        .as_str()
        .ok_or_else(|| failed("the service returned no task"))?
        .to_owned();
    wait(PAUSE, STALL, cancel, progress, || {
        let answer = net.get_json(&format!("{LUMA}/generations/{id}"), Some(key), Some(SHORT))?;
        Ok(luma_state(&answer))
    })
}

// ------------------------------------------------------------------- Runway

fn runway_body(job: &Job<'_>) -> Result<(&'static str, Value)> {
    let request = job.request;
    let frame = |aspect: &str| {
        RUNWAY_FRAMES
            .iter()
            .find(|(shape, _)| *shape == aspect)
            .map_or(RUNWAY_FRAMES[0].1, |(_, size)| *size)
    };
    let mut body = json!({
        "model": "gen4.5",
        "promptText": request.prompt.trim().chars().take(1000).collect::<String>(),
        "seed": job.seed.min(u64::from(u32::MAX)),
    });
    if request.duration > 0 {
        body["duration"] = json!(request.duration.clamp(2, 10));
    }
    match request.task {
        VideoTask::Text => {
            body["ratio"] = json!(frame(nearest(
                super::ratio_of(&request.aspect).unwrap_or(16.0 / 9.0),
                &RUNWAY_ASPECTS,
            )));
            Ok(("text_to_video", body))
        }
        VideoTask::Image => {
            let shapes: Vec<&str> = RUNWAY_FRAMES.iter().map(|(shape, _)| *shape).collect();
            body["ratio"] = json!(frame(nearest(picture_ratio(job), &shapes)));
            body["promptImage"] = json!(format!("data:image/png;base64,{}", picture_base64(job)?));
            Ok(("image_to_video", body))
        }
        VideoTask::Clip => Err(unsupported(job)),
    }
}

fn runway_state(answer: &Value) -> State {
    let status = answer["status"].as_str().unwrap_or_default();
    let url = (status == "SUCCEEDED")
        .then(|| first_url(&answer["output"]))
        .flatten();
    let failure = match status {
        "FAILED" => {
            let reason = text_of(&answer["failure"]);
            Some(if reason.is_empty() {
                text_of(&answer["failureCode"])
            } else {
                reason
            })
        }
        "CANCELLED" => Some(String::from("the task was cancelled by the service")),
        "SUCCEEDED" if url.is_none() => Some(String::from("the service returned no clip")),
        _ => None,
    };
    let part = answer["progress"].as_f64();
    State {
        url,
        failure,
        mark: format!("{status} {}", part.unwrap_or(0.0)),
        percent: part.map(|part| (part.clamp(0.0, 1.0) * 100.0).round() as u32),
    }
}

fn runway(
    net: &Net,
    key: &str,
    job: &Job<'_>,
    cancel: &CancelToken,
    progress: &Progress<'_>,
) -> Result<String> {
    let (path, body) = runway_body(job)?;
    let bearer = format!("Bearer {key}");
    let headers = [
        ("Authorization", bearer.as_str()),
        ("X-Runway-Version", RUNWAY_VERSION),
    ];
    let answer = net.post_json_with(&format!("{RUNWAY}/{path}"), &headers, &body, Some(SEND))?;
    let id = answer["id"]
        .as_str()
        .ok_or_else(|| failed("the service returned no task"))?
        .to_owned();
    wait(PAUSE, STALL, cancel, progress, || {
        let answer = net.get_json_with(&format!("{RUNWAY}/tasks/{id}"), &headers, Some(SHORT))?;
        Ok(runway_state(&answer))
    })
}

/// Asks the service of the request for a clip and returns its address.
pub(super) fn run(
    net: &Net,
    settings: &AiSettings,
    job: &Job<'_>,
    cancel: &CancelToken,
    progress: &Progress<'_>,
) -> Result<String> {
    let source = job.request.source;
    let host = net::host_of(base(source)).unwrap_or_default();
    let key = access(settings, base(source))?
        .filter(|key| !key.is_empty())
        .ok_or_else(|| Error::new("keyMissing").with("host", &host))?;
    progress(0, 0);
    match source {
        VideoSource::Kling => kling(net, &key, job, cancel, progress),
        VideoSource::Luma => luma(net, &key, job, cancel, progress),
        VideoSource::Runway => runway(net, &key, job, cancel, progress),
        VideoSource::Builtin | VideoSource::Comfy => Err(unsupported(job)),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use pixelit_core::{Color, Depth};

    use super::super::quiet;
    use super::*;

    fn request(task: VideoTask, source: VideoSource) -> VideoRequest {
        VideoRequest {
            task,
            source,
            prompt: String::from(" the sea at dawn "),
            duration: 5,
            aspect: String::from("9:16"),
            resolution: String::from("720p"),
            ..VideoRequest::default()
        }
    }

    fn picture(width: u32, height: u32) -> Image {
        Image::new(width, height, Depth::Eight, Color::WHITE).unwrap()
    }

    #[test]
    fn kling_takes_a_text_with_its_shape_and_a_picture_without_one() {
        let asked = request(VideoTask::Text, VideoSource::Kling);
        let job = Job {
            request: &asked,
            picture: None,
            clip: None,
            seed: 1,
        };
        let (path, body) = kling_body(&job).unwrap();
        assert_eq!(path, "text-to-video");
        assert_eq!(body["prompt"], "the sea at dawn");
        assert_eq!(body["settings"]["aspect_ratio"], "9:16");
        assert_eq!(body["settings"]["duration"], 5);
        assert_eq!(body["settings"]["resolution"], "720p");

        let asked = request(VideoTask::Image, VideoSource::Kling);
        let image = picture(64, 32);
        let job = Job {
            request: &asked,
            picture: Some(&image),
            clip: None,
            seed: 1,
        };
        let (path, body) = kling_body(&job).unwrap();
        assert_eq!(path, "image-to-video");
        assert_eq!(body["contents"][0]["text"], "the sea at dawn");
        assert_eq!(body["contents"][1]["type"], "first_frame");
        assert!(body["contents"][1]["url"].as_str().unwrap().len() > 16);
        assert!(body["settings"]["aspect_ratio"].is_null());

        let asked = request(VideoTask::Clip, VideoSource::Kling);
        let job = Job {
            request: &asked,
            picture: None,
            clip: Some(b"clip"),
            seed: 1,
        };
        assert_eq!(kling_body(&job).unwrap_err().code, "videoTaskUnsupported");
    }

    #[test]
    fn luma_takes_a_picture_as_the_first_frame_and_a_clip_as_the_source() {
        let asked = request(VideoTask::Image, VideoSource::Luma);
        let image = picture(90, 160);
        let job = Job {
            request: &asked,
            picture: Some(&image),
            clip: None,
            seed: 1,
        };
        let body = luma_body(&job).unwrap();
        assert_eq!(body["type"], "video");
        assert_eq!(body["aspect_ratio"], "9:16");
        assert_eq!(body["video"]["duration"], "5s");
        assert_eq!(body["video"]["start_frame"]["media_type"], "image/png");

        let mut asked = request(VideoTask::Clip, VideoSource::Luma);
        asked.clip = String::from("C:/clips/old.mp4");
        let job = Job {
            request: &asked,
            picture: None,
            clip: Some(b"clip"),
            seed: 1,
        };
        let body = luma_body(&job).unwrap();
        assert_eq!(body["type"], "video_edit");
        assert_eq!(body["source"]["media_type"], "video/mp4");
        assert_eq!(body["source"]["data"], STANDARD.encode(b"clip"));
        assert_eq!(body["video"]["edit"]["auto_controls"], true);
    }

    #[test]
    fn runway_is_asked_for_a_size_it_has() {
        let asked = request(VideoTask::Text, VideoSource::Runway);
        let job = Job {
            request: &asked,
            picture: None,
            clip: None,
            seed: u64::MAX,
        };
        let (path, body) = runway_body(&job).unwrap();
        assert_eq!(path, "text_to_video");
        assert_eq!(body["ratio"], "720:1280");
        assert_eq!(body["seed"], u64::from(u32::MAX));
        assert_eq!(body["duration"], 5);

        let asked = request(VideoTask::Image, VideoSource::Runway);
        let image = picture(400, 300);
        let job = Job {
            request: &asked,
            picture: Some(&image),
            clip: None,
            seed: 3,
        };
        let (path, body) = runway_body(&job).unwrap();
        assert_eq!(path, "image_to_video");
        assert_eq!(body["ratio"], "1104:832");
        assert!(body["promptImage"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,"));
    }

    #[test]
    fn the_state_of_a_task_is_read_from_each_service() {
        let done = kling_state(&json!({ "data": [{
            "status": "succeeded",
            "outputs": [{ "type": "image", "url": "https://a/cover.png" }, { "type": "video", "url": "https://a/clip.mp4" }],
        }] }));
        assert_eq!(done.url.as_deref(), Some("https://a/clip.mp4"));
        let broken = kling_state(&json!({ "data": [{ "status": "failed", "message": "unsafe" }] }));
        assert_eq!(broken.failure.as_deref(), Some("unsafe"));
        assert!(
            kling_state(&json!({ "data": [{ "status": "processing" }] }))
                .url
                .is_none()
        );

        let done = luma_state(
            &json!({ "state": "completed", "output": [{ "type": "video", "url": "https://b/clip.mp4" }] }),
        );
        assert_eq!(done.url.as_deref(), Some("https://b/clip.mp4"));
        let broken = luma_state(&json!({ "state": "failed", "failure_code": "moderation" }));
        assert_eq!(broken.failure.as_deref(), Some("moderation"));

        let running = runway_state(&json!({ "status": "RUNNING", "progress": 0.42 }));
        assert_eq!(running.percent, Some(42));
        assert!(running.url.is_none() && running.failure.is_none());
        let done =
            runway_state(&json!({ "status": "SUCCEEDED", "output": ["https://c/clip.mp4"] }));
        assert_eq!(done.url.as_deref(), Some("https://c/clip.mp4"));
        let empty = runway_state(&json!({ "status": "SUCCEEDED", "output": [] }));
        assert!(empty.failure.is_some());
    }

    #[test]
    fn a_task_is_waited_for_while_it_moves() {
        let cancel = CancelToken::new();
        let pause = Duration::from_millis(1);
        let looks = Cell::new(0u32);
        let url = wait(pause, Duration::from_secs(5), &cancel, &quiet, || {
            looks.set(looks.get() + 1);
            Ok(match looks.get() {
                1 => return Err(Error::new("network")),
                2 => State {
                    mark: String::from("queued"),
                    ..State::default()
                },
                _ => State {
                    url: Some(String::from("https://a/clip.mp4")),
                    ..State::default()
                },
            })
        })
        .unwrap();
        assert_eq!(url, "https://a/clip.mp4");
        assert_eq!(looks.get(), 3);

        // The same state for longer than the limit ends the wait.
        let stalled = wait(pause, Duration::from_millis(20), &cancel, &quiet, || {
            Ok(State {
                mark: String::from("queued"),
                ..State::default()
            })
        })
        .unwrap_err();
        assert_eq!(stalled.code, "videoStalled");

        let refused = wait(pause, Duration::from_secs(5), &cancel, &quiet, || {
            Ok(State {
                failure: Some(String::from("unsafe")),
                ..State::default()
            })
        })
        .unwrap_err();
        assert_eq!(refused.code, "videoFailed");

        cancel.cancel();
        let stopped = wait(pause, Duration::from_secs(5), &cancel, &quiet, || {
            Ok(State::default())
        })
        .unwrap_err();
        assert!(stopped.is_cancelled());
    }

    #[test]
    fn services_wait_for_the_permission_and_a_key() {
        let settings = AiSettings::default();
        for source in [VideoSource::Kling, VideoSource::Luma, VideoSource::Runway] {
            let listed = choice(source, &settings);
            assert!(listed.remote);
            assert!(!listed.host.is_empty());
            assert!(listed.tasks.iter().all(|task| task.missing == "cloudOff"));
            let text = listed.task(VideoTask::Text).unwrap();
            assert!(text.durations.contains(&text.duration));
            assert!(text.aspects.contains(&text.aspect));
            assert!(listed.task(VideoTask::Image).unwrap().aspects.is_empty());
        }
        let luma = choice(VideoSource::Luma, &settings);
        assert_eq!(luma.task(VideoTask::Clip).unwrap().longest, LUMA_LONGEST);
        assert!(choice(VideoSource::Kling, &settings)
            .task(VideoTask::Clip)
            .is_none());
    }
}
