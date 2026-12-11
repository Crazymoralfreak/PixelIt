//! Image generation through the provider the user chose: ComfyUI, Forge or
//! AUTOMATIC1111, stable-diffusion.cpp on this computer, or a cloud API.

use std::fs;
#[cfg(windows)]
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use pixelit_codecs::{decode_bytes, encode, DecodeOptions, EncodeOptions};
use pixelit_core::pipeline::{Mask, ResizeFilter};
use pixelit_core::{ops, CancelToken, Error, Image, ImageFormat, Result};
use pixelit_engine::Paths;

use crate::catalog::Kind;
use crate::checkpoints::chosen_model;
use crate::comfy_errors;
use crate::config::{AiSettings, Embedding, GenerationProvider, Lora, Tuning};
use crate::ideogram;
use crate::install;
use crate::net::{self, Net, Part, SocketMessage};
use crate::progress::{self, comfy_preview, comfy_step, forge_progress, sampler_step};
use crate::secrets;
use crate::styles;
use crate::templates::{self, Loaded, Output, Role, Values};

/// Keeps stable-diffusion.cpp from opening a console window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Longest wait for one generation.
const GENERATION_TIMEOUT: Duration = Duration::from_mins(30);

const SHORT_TIMEOUT: Duration = Duration::from_secs(20);

/// Longest wait for a file to reach the server.
const UPLOAD_TIMEOUT: Duration = Duration::from_mins(10);

/// Most pictures of one request.
const MAX_COUNT: u32 = 8;

/// Most reference pictures of one request.
pub const MAX_REFERENCES: usize = templates::MAX_REFERENCES;

/// The note of a request whose generator takes no reference pictures.
pub const REFERENCES_SKIPPED: &str = "referencesSkipped";

/// The note of a request whose service refused the reference pictures and
/// drew without them.
pub const REFERENCES_REFUSED: &str = "referencesRefused";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GenerateRequest {
    pub prompt: String,
    pub negative: String,
    /// Zero takes the size from the settings.
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub cfg: f32,
    /// `None` picks a random seed.
    pub seed: Option<u64>,
    pub count: u32,
    /// How far the result may move from the source picture, from 0 to 1.
    pub strength: f32,
    /// `None` uses the generator of the settings.
    pub provider: GenerationProvider,
    /// Empty uses the model of the settings.
    pub model: String,
    /// Styles to apply, in order. Empty applies none.
    pub styles: Vec<String>,
    /// The sampler, the schedule, the VAE and LoRA files. ComfyUI and Forge
    /// take them; the other generators leave them aside.
    pub tuning: Tuning,
    /// The ComfyUI template to run. Empty uses the one of the settings,
    /// `builtin` the graph built into PixelIt.
    pub template: String,
    /// Pictures that show what the result should look like, at most
    /// [`MAX_REFERENCES`]. A generator that takes none draws without them.
    pub references: Vec<String>,
}

/// What a generation used and the pictures it returned.
#[derive(Debug)]
pub struct Outcome {
    pub images: Vec<Image>,
    pub seeds: Vec<u64>,
    pub provider: GenerationProvider,
    pub model: String,
    pub prompt: String,
    pub negative: String,
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub cfg: f32,
    /// The tuning that was applied; empty when the generator takes none.
    pub tuning: Tuning,
    /// The ComfyUI template that ran; empty for the built-in graph and for
    /// the other generators.
    pub template: String,
    /// What the user should know about the run; empty when nothing.
    pub notice: &'static str,
}

/// A moment of a generation: picture index, picture count, sampler step,
/// sampler steps, and an encoded preview when the provider sent one.
pub type Tick<'a> = dyn Fn(u32, u32, u32, u32, Option<&[u8]>) + Sync + 'a;

/// A tick that ignores the progress.
pub fn quiet(_index: u32, _count: u32, _step: u32, _steps: u32, _preview: Option<&[u8]>) {}

impl Default for GenerateRequest {
    fn default() -> Self {
        Self {
            prompt: String::new(),
            negative: String::new(),
            width: 0,
            height: 0,
            steps: 0,
            cfg: 0.0,
            seed: None,
            count: 1,
            strength: 0.6,
            provider: GenerationProvider::None,
            model: String::new(),
            styles: Vec::new(),
            tuning: Tuning::default(),
            template: String::new(),
            references: Vec::new(),
        }
    }
}

/// A picture to change, with an optional area to repaint.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub image: &'a Image,
    pub mask: Option<&'a Mask>,
}

/// One request as a generator receives it, after the settings filled the gaps.
#[derive(Clone, Copy)]
pub(crate) struct Job<'a> {
    pub(crate) prompt: &'a str,
    pub(crate) negative: &'a str,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) steps: u32,
    pub(crate) cfg: f32,
    pub(crate) seed: u64,
    pub(crate) count: u32,
    pub(crate) strength: f32,
    pub(crate) checkpoint: &'a str,
    pub(crate) tuning: &'a Tuning,
    /// Pictures that show what the result should look like.
    pub(crate) references: &'a [Image],
}

pub fn decode_image(bytes: &[u8]) -> Result<Image> {
    decode_bytes(bytes, None, &DecodeOptions::default(), &CancelToken::new())?
        .media
        .into_first()
        .ok_or_else(|| Error::new("badImage"))
}

pub fn png(image: &Image) -> Result<Vec<u8>> {
    encode(
        image,
        &EncodeOptions::new(ImageFormat::Png),
        &CancelToken::new(),
    )
}

/// The key stored for the server of `url`. Servers outside this computer are
/// refused until the user allows them in the settings.
pub fn access(settings: &AiSettings, url: &str) -> Result<Option<String>> {
    let host = net::host_of(url).ok_or_else(|| Error::new("badUrl").with("url", url))?;
    if !net::is_local(url) && !settings.allow_cloud {
        return Err(Error::new("cloudDisabled").with("host", host));
    }
    Ok(secrets::get(&host))
}

/// The source as PNG whose transparent pixels mark the area to repaint.
fn png_with_holes(source: &Source<'_>) -> Result<Vec<u8>> {
    let mut rgba = source.image.to_rgba8();
    if let Some(mask) = source.mask {
        for (pixel, cover) in rgba.chunks_exact_mut(4).zip(&mask.data) {
            pixel[3] = 255 - *cover;
        }
    } else {
        for pixel in rgba.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
    }
    png(&Image::from_rgba8(
        source.image.width(),
        source.image.height(),
        rgba,
    )?)
}

/// The mask as a white-on-black PNG.
fn mask_png(mask: &Mask) -> Result<Vec<u8>> {
    let mut rgba = Vec::with_capacity(mask.data.len() * 4);
    for value in &mask.data {
        rgba.extend_from_slice(&[*value, *value, *value, 255]);
    }
    let mut image = Image::from_rgba8(mask.width, mask.height, rgba)?;
    image.set_has_alpha(false);
    png(&image)
}

pub(crate) fn opaque_png(image: &Image) -> Result<Vec<u8>> {
    let mut flat = image.clone();
    flat.flatten(pixelit_core::Color::WHITE);
    png(&flat)
}

fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
    out
}

/// Digits of a percent-encoded byte.
const HEX: &[u8; 16] = b"0123456789ABCDEF";

fn failed(detail: impl std::fmt::Display) -> Error {
    Error::new("generationFailed").detail(detail)
}

// ------------------------------------------------------------------ ComfyUI

/// The sampler and the schedule of the built-in ComfyUI graph when none is chosen.
pub const COMFY_SAMPLER: &str = "euler";
pub const COMFY_SCHEDULER: &str = "normal";

/// A side longer than this is encoded and decoded in tiles, so the video card
/// can hold the picture.
pub(crate) const TILED_SIDE: u32 = 1280;

/// The kind of text encoder the built-in graph asks for when none is chosen.
pub const COMFY_CLIP_TYPE: &str = "stable_diffusion";

/// The node that loads a text encoder apart from the checkpoint.
const CLIP_NODE: &str = "11";

/// The first node of the LoRA chain; the next ones count up from it.
const LORA_NODE: usize = 20;

/// The word that starts a new piece of a prompt in AUTOMATIC1111 and Forge.
const BREAK: &str = "BREAK";

/// The most pieces one prompt is split into.
const MAX_PIECES: usize = 16;

/// The first nodes of the further pieces of the prompt and of the negative
/// prompt. A piece takes two nodes, so the ranges never meet.
const POSITIVE_NODE: usize = 100;
const NEGATIVE_NODE: usize = 200;

/// How ComfyUI names an embedding in a prompt.
const EMBEDDING_PREFIX: &str = "embedding:";

/// The marks of prompt syntax that end a word: lists, weights and groups.
const PROMPT_MARKS: [char; 11] = [',', '(', ')', '[', ']', '{', '}', ':', '|', '<', '>'];

/// The built-in ComfyUI graph: text to image, or a repaint of an uploaded
/// picture. `tiled` encodes and decodes in tiles, for pictures too large for
/// the video card in one piece.
pub(crate) fn comfy_graph(
    job: &Job<'_>,
    checkpoint: &str,
    upload: Option<&str>,
    masked: bool,
    tiled: bool,
) -> Value {
    let tuning = job.tuning;
    let mut graph = json!({
        "1": { "class_type": "CheckpointLoaderSimple", "inputs": { "ckpt_name": checkpoint } },
    });
    // Every LoRA takes the model and the text encoder from the one before it.
    let mut model = json!(["1", 0]);
    let mut clip = if tuning.clip.is_empty() {
        json!(["1", 1])
    } else {
        // A text encoder of its own, for a checkpoint that has none inside.
        graph[CLIP_NODE] = json!({ "class_type": "CLIPLoader", "inputs": {
            "clip_name": tuning.clip,
            "type": if tuning.clip_type.is_empty() { COMFY_CLIP_TYPE } else { tuning.clip_type.as_str() },
            "device": "default",
        } });
        json!([CLIP_NODE, 0])
    };
    for (index, lora) in tuning.loras.iter().enumerate() {
        let id = (LORA_NODE + index).to_string();
        graph[&id] = json!({ "class_type": "LoraLoader", "inputs": {
            "lora_name": lora.name,
            "strength_model": lora.weight, "strength_clip": lora.weight,
            "model": model, "clip": clip,
        } });
        model = json!([id, 0]);
        clip = json!([id, 1]);
    }
    let vae = if tuning.vae.is_empty() {
        json!(["1", 2])
    } else {
        graph["10"] = json!({ "class_type": "VAELoader", "inputs": { "vae_name": tuning.vae } });
        json!(["10", 0])
    };
    let sampler = if tuning.sampler.is_empty() {
        COMFY_SAMPLER
    } else {
        tuning.sampler.as_str()
    };
    let scheduler = if tuning.scheduler.is_empty() {
        COMFY_SCHEDULER
    } else {
        tuning.scheduler.as_str()
    };
    let positive = comfy_encode(&mut graph, "2", POSITIVE_NODE, job.prompt, &clip);
    let negative = comfy_encode(&mut graph, "3", NEGATIVE_NODE, job.negative, &clip);
    graph["5"] = json!({ "class_type": "KSampler", "inputs": {
        "seed": job.seed, "steps": job.steps, "cfg": job.cfg,
        "sampler_name": sampler, "scheduler": scheduler,
        "denoise": if upload.is_some() { job.strength } else { 1.0 },
        "model": model, "positive": positive, "negative": negative,
        "latent_image": [if masked { "9" } else { "4" }, 0],
    } });
    let mut decode = json!({ "samples": ["5", 0], "vae": vae });
    if tiled {
        set_tiles(&mut decode);
    }
    graph["6"] = json!({
        "class_type": if tiled { "VAEDecodeTiled" } else { "VAEDecode" },
        "inputs": decode,
    });
    graph["7"] = json!({ "class_type": "SaveImage", "inputs": { "filename_prefix": "PixelIt", "images": ["6", 0] } });
    match upload {
        Some(name) => {
            graph["8"] = json!({ "class_type": "LoadImage", "inputs": { "image": name } });
            let mut encode = json!({ "pixels": ["8", 0], "vae": vae });
            if tiled {
                set_tiles(&mut encode);
            }
            graph["4"] = json!({
                "class_type": if tiled { "VAEEncodeTiled" } else { "VAEEncode" },
                "inputs": encode,
            });
            if masked {
                graph["9"] = json!({ "class_type": "SetLatentNoiseMask", "inputs": { "samples": ["4", 0], "mask": ["8", 1] } });
            }
        }
        None => {
            graph["4"] = json!({ "class_type": "EmptyLatentImage", "inputs": {
                "width": job.width, "height": job.height, "batch_size": 1,
            } });
        }
    }
    graph
}

/// Encodes one prompt and returns the output the sampler reads.
///
/// `BREAK` starts a new piece, as AUTOMATIC1111 and Forge read it: every piece
/// is encoded on its own and the pieces are joined in order. ComfyUI itself
/// would read the word as text. The first piece is node `first`; the others
/// and their joins count up from `more`.
fn comfy_encode(graph: &mut Value, first: &str, more: usize, text: &str, clip: &Value) -> Value {
    let mut pieces = prompt_pieces(text).into_iter();
    graph[first] = json!({ "class_type": "CLIPTextEncode", "inputs": {
        "text": pieces.next().unwrap_or_default(), "clip": clip,
    } });
    let mut output = json!([first, 0]);
    for (index, piece) in pieces.enumerate() {
        let encoded = (more + index * 2).to_string();
        let joined = (more + index * 2 + 1).to_string();
        graph[&encoded] =
            json!({ "class_type": "CLIPTextEncode", "inputs": { "text": piece, "clip": clip } });
        graph[&joined] = json!({ "class_type": "ConditioningConcat", "inputs": {
            "conditioning_to": output, "conditioning_from": [encoded, 0],
        } });
        output = json!([joined, 0]);
    }
    output
}

/// The pieces of a prompt between `BREAK` words, without the commas around
/// them. A prompt without the word is one piece, as it was written. Past
/// `MAX_PIECES` the rest stays in the last piece.
fn prompt_pieces(text: &str) -> Vec<&str> {
    let edge = |character: char| character.is_whitespace() || character == ',';
    let mut pieces = Vec::new();
    let mut start = 0;
    for (at, word) in text.match_indices(BREAK) {
        let end = at + word.len();
        let alone = text[..at].chars().next_back().is_none_or(edge)
            && text[end..].chars().next().is_none_or(edge);
        if !alone || pieces.len() + 1 >= MAX_PIECES {
            continue;
        }
        pieces.push(&text[start..at]);
        start = end;
    }
    if pieces.is_empty() {
        return vec![text];
    }
    pieces.push(&text[start..]);
    let mut pieces: Vec<&str> = pieces
        .into_iter()
        .map(|piece| piece.trim_matches(edge))
        .filter(|piece| !piece.is_empty())
        .collect();
    if pieces.is_empty() {
        pieces.push("");
    }
    pieces
}

/// The embeddings a ComfyUI server has, as it names them: without the
/// extension, with the folder when the file lies in one. A server that does
/// not answer has none.
pub(crate) fn comfy_embeddings(net: &Net, base: &str, key: Option<&str>) -> Vec<String> {
    net.get_json(&format!("{base}/embeddings"), key, Some(SHORT_TIMEOUT))
        .ok()
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A prompt as ComfyUI reads it. AUTOMATIC1111 and Forge take an embedding by
/// the bare name of its file; ComfyUI takes such a name as plain words and
/// wants `embedding:name`. Every word that names an embedding of the server
/// gets the prefix; a word that already has it, and any other, is left alone.
fn comfy_text(text: &str, embeddings: &[String]) -> String {
    if embeddings.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(|character| !outside(character)) {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let word = &tail[..tail.find(outside).unwrap_or(tail.len())];
        let written = out.as_bytes();
        let named = written.len() >= EMBEDDING_PREFIX.len()
            && written[written.len() - EMBEDDING_PREFIX.len()..]
                .eq_ignore_ascii_case(EMBEDDING_PREFIX.as_bytes());
        let known = embeddings.iter().find(|name| is_named(name, word));
        match known {
            Some(name) if !named => {
                out.push_str(EMBEDDING_PREFIX);
                out.push_str(name);
            }
            _ => out.push_str(word),
        }
        rest = &tail[word.len()..];
    }
    out.push_str(rest);
    out
}

/// Whether a character lies between the words of a prompt.
fn outside(character: char) -> bool {
    character.is_whitespace() || PROMPT_MARKS.contains(&character)
}

/// The file of a listed name, without the folder it lies in.
fn file_of(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

/// Whether `word` names the embedding a generator lists as `name`: by its
/// file or with the folder, in any case of letters.
fn is_named(name: &str, word: &str) -> bool {
    file_of(name).eq_ignore_ascii_case(word) || name.eq_ignore_ascii_case(word)
}

/// A prompt with the chosen embeddings named at its end; `negative` takes
/// those of the negative prompt. An embedding works only as a word of the
/// text: ComfyUI wants `embedding:name`, Forge and AUTOMATIC1111 the bare
/// name of the file. A weight other than 1 is written the way both read it,
/// `(word:weight)`. One the text already names is not named twice.
pub(crate) fn with_embeddings(
    text: &str,
    embeddings: &[Embedding],
    negative: bool,
    comfy: bool,
) -> String {
    let mut out = text.to_owned();
    for embedding in embeddings
        .iter()
        .filter(|embedding| embedding.negative == negative)
    {
        if out
            .split(outside)
            .any(|word| is_named(&embedding.name, word))
        {
            continue;
        }
        out.truncate(
            out.trim_end_matches(|character: char| character.is_whitespace() || character == ',')
                .len(),
        );
        if !out.is_empty() {
            out.push_str(", ");
        }
        let weight = trim_weight(embedding.weight);
        let weighted = weight != "1";
        if weighted {
            out.push('(');
        }
        if comfy {
            out.push_str(EMBEDDING_PREFIX);
            out.push_str(&embedding.name);
        } else {
            out.push_str(file_of(&embedding.name));
        }
        if weighted {
            out.push(':');
            out.push_str(&weight);
            out.push(')');
        }
    }
    out
}

/// Both prompts of a job as ComfyUI reads them: the chosen embeddings are
/// named, and every embedding the server has gets its prefix.
pub(crate) fn comfy_texts(
    net: &Net,
    base: &str,
    key: Option<&str>,
    job: &Job<'_>,
) -> (String, String) {
    let chosen = &job.tuning.embeddings;
    let prompt = with_embeddings(job.prompt, chosen, false, true);
    let negative = with_embeddings(job.negative, chosen, true, true);
    let known = comfy_embeddings(net, base, key);
    (comfy_text(&prompt, &known), comfy_text(&negative, &known))
}

/// The fields ComfyUI's tiled encoder and decoder require. The last two are
/// for video; a still picture needs them present all the same.
fn set_tiles(inputs: &mut Value) {
    inputs["tile_size"] = json!(512);
    inputs["overlap"] = json!(64);
    inputs["temporal_size"] = json!(64);
    inputs["temporal_overlap"] = json!(8);
}

pub(crate) fn comfy_checkpoint(
    net: &Net,
    base: &str,
    key: Option<&str>,
    wanted: &str,
) -> Result<String> {
    if !wanted.trim().is_empty() {
        return Ok(wanted.trim().to_owned());
    }
    let info = net.get_json(
        &format!("{base}/object_info/CheckpointLoaderSimple"),
        key,
        Some(SHORT_TIMEOUT),
    )?;
    comfy_choices(&info, "CheckpointLoaderSimple", "ckpt_name")
        .into_iter()
        .next()
        .ok_or_else(|| Error::new("noCheckpoint"))
}

/// The files ComfyUI offers for one input of a node.
///
/// Older nodes answer `[[names], {..}]`; nodes on the newer schema answer
/// `["COMBO", {"options": [names]}]`. Both are read.
pub(crate) fn comfy_choices(answer: &Value, node: &str, input: &str) -> Vec<String> {
    let entry = &answer[node]["input"]["required"][input];
    entry[0]
        .as_array()
        .or_else(|| entry[1]["options"].as_array())
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(crate) fn watch_comfy(
    net: &Net,
    base: &str,
    key: Option<&str>,
    client: &str,
    picture: &AtomicU32,
    count: u32,
    stop: &AtomicBool,
    cancel: &CancelToken,
    tick: &Tick<'_>,
) {
    let Ok(mut socket) = net.connect_socket(&net::websocket_of(base, client), key) else {
        return;
    };
    while !stop.load(Ordering::Relaxed) && !cancel.is_cancelled() {
        let message = match socket.recv() {
            Ok(Some(message)) => message,
            Ok(None) => continue,
            Err(_) => break,
        };
        let index = picture.load(Ordering::Relaxed);
        match message {
            SocketMessage::Text(text) => {
                let id = serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|value| value["data"]["prompt_id"].as_str().map(str::to_owned))
                    .unwrap_or_default();
                if let Some((step, total)) = comfy_step(&text, &id) {
                    tick(index, count, step, total, None);
                }
            }
            SocketMessage::Binary(bytes) => {
                if let Some(preview) = comfy_preview(&bytes) {
                    tick(index, count, 0, 0, Some(preview));
                }
            }
        }
    }
}

pub(crate) fn upload_png(net: &Net, base: &str, key: Option<&str>, bytes: &[u8]) -> Result<String> {
    upload_file(net, base, key, "png", "image/png", bytes)
}

/// Puts a file into the input folder of the server under a name of its own
/// and returns that name. A clip goes the same way as a picture.
pub(crate) fn upload_file(
    net: &Net,
    base: &str,
    key: Option<&str>,
    extension: &str,
    mime: &str,
    bytes: &[u8],
) -> Result<String> {
    let name = format!("pixelit-{:08x}.{extension}", fastrand::u32(..));
    let answer = net.post_form(
        &format!("{base}/upload/image"),
        key,
        &[
            Part::file("image", &name, mime, bytes),
            Part::field("overwrite", "true"),
        ],
        Some(UPLOAD_TIMEOUT),
    )?;
    let stored = answer["name"].as_str().unwrap_or(&name).to_owned();
    Ok(match answer["subfolder"].as_str() {
        Some(folder) if !folder.is_empty() => format!("{folder}/{stored}"),
        _ => stored,
    })
}

/// One file a graph saved: its name, its folder and the kind of that folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ComfyFile {
    pub(crate) name: String,
    pub(crate) subfolder: String,
    pub(crate) kind: String,
}

impl ComfyFile {
    /// The address the server hands this file out at.
    pub(crate) fn url(&self, base: &str) -> String {
        format!(
            "{base}/view?filename={}&subfolder={}&type={}",
            percent_encode(&self.name),
            percent_encode(&self.subfolder),
            percent_encode(&self.kind),
        )
    }
}

/// The files of a finished run that its nodes list under one of `keys`:
/// `images` for pictures, `gifs` and `videos` for clips.
pub(crate) fn comfy_files(outputs: &Value, keys: &[&str]) -> Vec<ComfyFile> {
    let mut files = Vec::new();
    for node in outputs.as_object().into_iter().flat_map(|map| map.values()) {
        for key in keys {
            for file in node[*key].as_array().into_iter().flatten() {
                let Some(name) = file["filename"].as_str() else {
                    continue;
                };
                files.push(ComfyFile {
                    name: name.to_owned(),
                    subfolder: file["subfolder"].as_str().unwrap_or_default().to_owned(),
                    kind: file["type"].as_str().unwrap_or("output").to_owned(),
                });
            }
        }
    }
    files
}

/// Queues one graph, waits for it and returns what its nodes saved, as the
/// history of the server lists it. `limit` is the longest wait.
pub(crate) fn run_comfy_outputs(
    net: &Net,
    base: &str,
    key: Option<&str>,
    client: &str,
    graph: &Value,
    cancel: &CancelToken,
    limit: Duration,
) -> Result<Value> {
    cancel.check()?;
    let (status, body) = net.post_answer(
        &format!("{base}/prompt"),
        key,
        &json!({ "prompt": graph, "client_id": client }),
        Some(SHORT_TIMEOUT),
    )?;
    if !(200..300).contains(&status) {
        return Err(comfy_errors::refusal(status, &body));
    }
    let queued: Value =
        serde_json::from_slice(&body).map_err(|error| Error::new("badResponse").detail(error))?;
    let id = queued["prompt_id"]
        .as_str()
        .ok_or_else(|| comfy_errors::refusal(status, &body))?
        .to_owned();
    let started = Instant::now();
    loop {
        if cancel.is_cancelled() {
            let _ = net.post(
                &format!("{base}/interrupt"),
                key,
                &json!({}),
                Some(SHORT_TIMEOUT),
            );
            return Err(Error::cancelled());
        }
        if started.elapsed() > limit {
            return Err(failed("timed out"));
        }
        thread::sleep(Duration::from_millis(700));
        let history = net.get_json(&format!("{base}/history/{id}"), key, Some(SHORT_TIMEOUT))?;
        let entry = &history[id.as_str()];
        if entry.is_null() {
            continue;
        }
        if entry["status"]["status_str"].as_str() == Some("error") {
            return Err(comfy_errors::execution(&entry["status"]["messages"]));
        }
        return Ok(entry["outputs"].clone());
    }
}

/// Queues one graph and returns the pictures it saved.
pub(crate) fn run_comfy(
    net: &Net,
    base: &str,
    key: Option<&str>,
    client: &str,
    graph: &Value,
    cancel: &CancelToken,
    tick: &Tick<'_>,
    index: u32,
    count: u32,
    steps: u32,
) -> Result<Vec<Image>> {
    tick(index, count, 0, steps, None);
    let outputs = run_comfy_outputs(net, base, key, client, graph, cancel, GENERATION_TIMEOUT)?;
    let mut images = Vec::new();
    for file in comfy_files(&outputs, &["images"]) {
        images.push(decode_image(&net.get(
            &file.url(base),
            key,
            Some(Duration::from_secs(120)),
        )?)?);
    }
    if images.is_empty() {
        return Err(failed("the workflow saved no pictures"));
    }
    Ok(images)
}

/// Runs one graph and watches it for previews.
pub(crate) fn comfy_once(
    net: &Net,
    settings: &AiSettings,
    graph: &Value,
    cancel: &CancelToken,
    tick: &Tick<'_>,
    index: u32,
    count: u32,
    steps: u32,
) -> Result<Image> {
    let base = settings.generation.comfy_url.as_str();
    let key = access(settings, base)?;
    let key = key.as_deref();
    let client = format!("pixelit-{:016x}", fastrand::u64(..));
    let stop = AtomicBool::new(false);
    let picture = AtomicU32::new(index);
    let images = thread::scope(|scope| {
        scope.spawn(|| {
            watch_comfy(
                net, base, key, &client, &picture, count, &stop, cancel, tick,
            );
        });
        let result = run_comfy(
            net, base, key, &client, graph, cancel, tick, index, count, steps,
        );
        stop.store(true, Ordering::Relaxed);
        result
    })?;
    images
        .into_iter()
        .next()
        .ok_or_else(|| failed("the workflow saved no pictures"))
}

fn comfy(
    net: &Net,
    settings: &AiSettings,
    job: &Job<'_>,
    source: Option<&Source<'_>>,
    template: Option<&Loaded>,
    cancel: &CancelToken,
    tick: &Tick<'_>,
) -> Result<Vec<Image>> {
    let base = settings.generation.comfy_url.as_str();
    let key = access(settings, base)?;
    let key = key.as_deref();
    if let Some(loaded) = template {
        let name = &loaded.template.name;
        if loaded.template.output != Output::Image {
            return Err(Error::new("templateMakesVideo").with("name", name));
        }
        if source.is_some() && !loaded.template.has(Role::Image) {
            return Err(Error::new("templateTakesNoImage").with("name", name));
        }
    }
    let upload = match source {
        Some(source) => Some(upload_png(net, base, key, &png_with_holes(source)?)?),
        None => None,
    };
    let masked = source.is_some_and(|source| source.mask.is_some());
    let mut references = Vec::new();
    if let Some(loaded) = template {
        for image in job.references.iter().take(loaded.references()) {
            references.push(upload_png(net, base, key, &opaque_png(image)?)?);
        }
    }
    let checkpoint = match template {
        // A template without a field for the model has its own.
        Some(loaded) if !loaded.template.has(Role::Model) => String::new(),
        // A field keeps what the file has; a mark needs a name in its place.
        Some(loaded) if !loaded.marks_model() => job.checkpoint.to_owned(),
        Some(_) | None => comfy_checkpoint(net, base, key, job.checkpoint)?,
    };
    let (prompt, negative) = comfy_texts(net, base, key, job);
    let job = &Job {
        prompt: &prompt,
        negative: &negative,
        ..*job
    };
    // A large picture is encoded in tiles, so the video card can hold it.
    let tiled =
        source.is_some_and(|source| source.image.width().max(source.image.height()) > TILED_SIDE);
    let client = format!("pixelit-{:016x}", fastrand::u64(..));
    let stop = AtomicBool::new(false);
    let picture = AtomicU32::new(0);
    let mut images = Vec::new();
    let result = thread::scope(|scope| {
        scope.spawn(|| {
            watch_comfy(
                net, base, key, &client, &picture, job.count, &stop, cancel, tick,
            );
        });
        let result = (|| -> Result<Vec<Image>> {
            for index in 0..job.count {
                picture.store(index, Ordering::Relaxed);
                let job = Job {
                    seed: job.seed.wrapping_add(u64::from(index)),
                    ..*job
                };
                let graph = match template {
                    Some(loaded) => {
                        let graph = loaded.fill(&Values {
                            prompt: job.prompt,
                            negative: job.negative,
                            image: upload.as_deref(),
                            references: &references,
                            video: None,
                            width: job.width,
                            height: job.height,
                            seed: job.seed,
                            steps: job.steps,
                            cfg: job.cfg,
                            model: &checkpoint,
                            length: 0,
                            fps: 0,
                        })?;
                        if index == 0 {
                            // A missing model file is named before the server is asked to run.
                            templates::check(net, base, key, &graph)?;
                        }
                        graph
                    }
                    None => comfy_graph(&job, &checkpoint, upload.as_deref(), masked, tiled),
                };
                images.extend(run_comfy(
                    net, base, key, &client, &graph, cancel, tick, index, job.count, job.steps,
                )?);
            }
            if images.is_empty() {
                return Err(failed("the workflow saved no pictures"));
            }
            Ok(images)
        })();
        stop.store(true, Ordering::Relaxed);
        result
    })?;
    Ok(result)
}

// ----------------------------------------------------- Forge / AUTOMATIC1111

fn forge(
    net: &Net,
    settings: &AiSettings,
    job: &Job<'_>,
    source: Option<&Source<'_>>,
    cancel: &CancelToken,
    tick: &Tick<'_>,
) -> Result<Vec<Image>> {
    let base = settings.generation.forge_url.as_str();
    let key = access(settings, base)?;
    let embeddings = &job.tuning.embeddings;
    let prompt = with_embeddings(job.prompt, embeddings, false, false);
    let mut body = json!({
        "prompt": forge_prompt(&prompt, &job.tuning.loras),
        "negative_prompt": with_embeddings(job.negative, embeddings, true, false),
        "width": job.width,
        "height": job.height,
        "steps": job.steps,
        "cfg_scale": job.cfg,
        "seed": job.seed,
        "batch_size": job.count,
    });
    if !job.tuning.sampler.is_empty() {
        body["sampler_name"] = json!(job.tuning.sampler);
    }
    if !job.tuning.scheduler.is_empty() {
        body["scheduler"] = json!(job.tuning.scheduler);
    }
    let route = match source {
        Some(source) => {
            body["init_images"] = json!([STANDARD.encode(opaque_png(source.image)?)]);
            body["denoising_strength"] = json!(job.strength);
            body["width"] = json!(source.image.width());
            body["height"] = json!(source.image.height());
            if let Some(mask) = source.mask {
                body["mask"] = json!(STANDARD.encode(mask_png(mask)?));
                body["inpainting_fill"] = json!(1);
                body["inpaint_full_res"] = json!(true);
                body["inpaint_full_res_padding"] = json!(32);
                body["mask_blur"] = json!(4);
            }
            "img2img"
        }
        None => "txt2img",
    };
    apply_forge_model(&mut body, job.checkpoint);
    let url = format!("{base}/sdapi/v1/{route}");
    tick(0, job.count, 0, job.steps, None);
    let (sender, receiver) = mpsc::channel();
    let answer = thread::scope(|scope| {
        scope.spawn(|| {
            let _ =
                sender.send(net.post_json(&url, key.as_deref(), &body, Some(GENERATION_TIMEOUT)));
        });
        loop {
            match receiver.recv_timeout(Duration::from_millis(300)) {
                Ok(answer) => break answer,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Ok(progress) = net.get_json(
                        &format!("{base}/sdapi/v1/progress"),
                        key.as_deref(),
                        Some(SHORT_TIMEOUT),
                    ) {
                        if let Some((step, total, preview)) = forge_progress(&progress) {
                            let bytes = preview.and_then(|text| {
                                let text = text.rsplit(',').next().unwrap_or(text);
                                STANDARD.decode(text).ok()
                            });
                            tick(0, job.count, step, total, bytes.as_deref());
                        }
                    }
                    if cancel.is_cancelled() {
                        let _ = net.post(
                            &format!("{base}/sdapi/v1/interrupt"),
                            key.as_deref(),
                            &json!({}),
                            Some(SHORT_TIMEOUT),
                        );
                        // The interrupted request still answers; wait for it.
                        let _ = receiver.recv();
                        break Err(Error::cancelled());
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break Err(failed("request thread stopped"))
                }
            }
        }
    })?;
    let mut images = Vec::new();
    for encoded in answer["images"].as_array().into_iter().flatten() {
        let text = encoded.as_str().unwrap_or_default();
        // Some versions prefix the data with a `data:` header.
        let text = text.rsplit(',').next().unwrap_or(text);
        let bytes = STANDARD.decode(text).map_err(failed)?;
        images.push(decode_image(&bytes)?);
    }
    // With several pictures the server may put a contact sheet first.
    if images.len() > job.count as usize {
        images.drain(..images.len() - job.count as usize);
    }
    if images.is_empty() {
        return Err(failed("the server returned no pictures"));
    }
    Ok(images)
}

// ------------------------------------------------------ stable-diffusion.cpp

fn sdcpp_program(paths: &Paths) -> Result<PathBuf> {
    install::installed_of(paths, Kind::Generator)
        .first()
        .ok_or_else(|| Error::new("componentMissing").with("id", "sdcpp-vulkan"))
        .and_then(|entry| install::main_path(paths, entry.id))
}

fn tail(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().rev().take(6).collect();
    lines.into_iter().rev().collect::<Vec<_>>().join("\n")
}

fn sdcpp(
    paths: &Paths,
    settings: &AiSettings,
    job: &Job<'_>,
    source: Option<&Source<'_>>,
    cancel: &CancelToken,
    tick: &Tick<'_>,
) -> Result<Vec<Image>> {
    let program = sdcpp_program(paths)?;
    let model = job.checkpoint.trim();
    if model.is_empty() || !Path::new(model).is_file() {
        return Err(Error::new("noCheckpoint"));
    }
    let folder = paths.temp().join(format!("sd-{:08x}", fastrand::u32(..)));
    fs::create_dir_all(&folder)?;
    let result = (|| -> Result<Vec<Image>> {
        let mut extra: Vec<String> = Vec::new();
        if let Some(source) = source {
            let init = folder.join("init.png");
            fs::write(&init, opaque_png(source.image)?)?;
            extra.extend(["-i".to_owned(), init.to_string_lossy().into_owned()]);
            extra.extend(["--strength".to_owned(), job.strength.to_string()]);
            if let Some(mask) = source.mask {
                let mask_file = folder.join("mask.png");
                fs::write(&mask_file, mask_png(mask)?)?;
                extra.extend([
                    "--mask".to_owned(),
                    mask_file.to_string_lossy().into_owned(),
                ]);
            }
        }
        let mut images = Vec::new();
        for index in 0..job.count {
            cancel.check()?;
            let out = folder.join(format!("out-{index}.png"));
            let log = folder.join("log.txt");
            let mut command = Command::new(&program);
            command
                .arg("-m")
                .arg(model)
                .arg("-p")
                .arg(job.prompt)
                .arg("-W")
                .arg(job.width.to_string())
                .arg("-H")
                .arg(job.height.to_string())
                .arg("--steps")
                .arg(job.steps.to_string())
                .arg("--cfg-scale")
                .arg(job.cfg.to_string())
                .arg("-s")
                .arg(job.seed.wrapping_add(u64::from(index)).to_string())
                .arg("-o")
                .arg(&out)
                .args(&extra)
                .args(settings.generation.sdcpp_arguments.split_whitespace())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(fs::File::create(&log).map_or_else(|_| Stdio::null(), Stdio::from));
            if !job.negative.is_empty() {
                command.arg("-n").arg(job.negative);
            }
            if let Some(home) = program.parent() {
                command.current_dir(home);
            }
            #[cfg(windows)]
            command.creation_flags(CREATE_NO_WINDOW);
            let mut child = command.spawn().map_err(failed)?;
            let started = Instant::now();
            let status = loop {
                if let Some(status) = child.try_wait().map_err(failed)? {
                    break status;
                }
                if let Some((step, total)) = sampler_step(&tail(&log)) {
                    tick(index, job.count, step, total, None);
                }
                if cancel.is_cancelled() || started.elapsed() > GENERATION_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    cancel.check()?;
                    return Err(failed("timed out"));
                }
                thread::sleep(Duration::from_millis(200));
            };
            if !status.success() || !out.is_file() {
                return Err(failed(tail(&log)));
            }
            images.push(decode_image(&fs::read(&out)?)?);
        }
        Ok(images)
    })();
    let _ = fs::remove_dir_all(&folder);
    result
}

// -------------------------------------------------------------------- cloud

/// Longest side of a picture sent to a cloud service: larger ones travel
/// long and most services refuse them.
const CLOUD_SIDE: u32 = 2048;

/// Pixel counts every known image service accepts: from 1024 x 1024 to
/// 1536 x 1024.
const CLOUD_MIN_AREA: u64 = 1024 * 1024;
const CLOUD_MAX_AREA: u64 = 1536 * 1024;

/// A size of the same shape inside the accepted pixel counts, with sides
/// divisible by 16.
fn budget_size(width: u32, height: u32) -> (u32, u32) {
    let area = u64::from(width.max(1)) * u64::from(height.max(1));
    let scale = if area < CLOUD_MIN_AREA {
        (CLOUD_MIN_AREA as f64 / area as f64).sqrt()
    } else if area > CLOUD_MAX_AREA {
        (CLOUD_MAX_AREA as f64 / area as f64).sqrt()
    } else {
        1.0
    };
    let snap = |side: u32| ((f64::from(side) * scale / 16.0).round().max(1.0) as u32) * 16;
    let (mut width, mut height) = (snap(width), snap(height));
    let area = |width: u32, height: u32| u64::from(width) * u64::from(height);
    while area(width, height) > CLOUD_MAX_AREA && width.max(height) > 16 {
        if width >= height {
            width -= 16;
        } else {
            height -= 16;
        }
    }
    while area(width, height) < CLOUD_MIN_AREA {
        if width <= height {
            width += 16;
        } else {
            height += 16;
        }
    }
    (width, height)
}

/// The size of the closest shape among those every service knows.
fn standard_size(width: u32, height: u32) -> (u32, u32) {
    let ratio = f64::from(width.max(1)) / f64::from(height.max(1));
    if ratio > 1.25 {
        (1536, 1024)
    } else if ratio < 0.8 {
        (1024, 1536)
    } else {
        (1024, 1024)
    }
}

/// Sizes to ask a cloud service for, the most wanted first. Services differ
/// in what they accept, so a refused size is followed by the next one;
/// `None` leaves the choice to the service. `exact` puts the requested size
/// itself first.
fn cloud_sizes(width: u32, height: u32, exact: bool) -> Vec<Option<(u32, u32)>> {
    let mut sizes = Vec::with_capacity(4);
    if exact {
        sizes.push(Some((width, height)));
    }
    for size in [
        Some(budget_size(width, height)),
        Some(standard_size(width, height)),
        None,
    ] {
        if !sizes.contains(&size) {
            sizes.push(size);
        }
    }
    sizes
}

/// Whether a service turned the request down because of the picture size.
fn refuses_size(error: &Error) -> bool {
    if error.code != "httpStatus" {
        return false;
    }
    let status = error.params.get("status").map_or("", String::as_str);
    let detail = error
        .params
        .get("detail")
        .map_or_default(|detail| detail.to_lowercase());
    matches!(status, "400" | "422")
        && ["size", "resolution", "dimension"]
            .iter()
            .any(|word| detail.contains(word))
}

fn resize_mask(mask: &Mask, width: u32, height: u32) -> Result<Mask> {
    let mut rgba = Vec::with_capacity(mask.data.len() * 4);
    for value in &mask.data {
        rgba.extend_from_slice(&[*value, *value, *value, 255]);
    }
    let small = ops::resize::resize_to(
        &Image::from_rgba8(mask.width, mask.height, rgba)?,
        width,
        height,
        ResizeFilter::Bilinear,
        false,
        None,
    )?;
    Ok(Mask {
        width,
        height,
        data: small
            .to_rgba8()
            .chunks_exact(4)
            .map(|pixel| pixel[0])
            .collect(),
    })
}

/// The mask as the image services take it: transparent where the picture
/// is to be changed.
fn hole_mask_png(mask: &Mask) -> Result<Vec<u8>> {
    let mut rgba = Vec::with_capacity(mask.data.len() * 4);
    for value in &mask.data {
        rgba.extend_from_slice(&[0, 0, 0, 255 - *value]);
    }
    png(&Image::from_rgba8(mask.width, mask.height, rgba)?)
}

/// A picture small enough for a cloud service, as an opaque PNG.
pub(crate) fn cloud_png(image: &Image) -> Result<Vec<u8>> {
    let longest = image.width().max(image.height());
    if longest <= CLOUD_SIDE {
        return opaque_png(image);
    }
    let side = |value: u32| {
        ((u64::from(value) * u64::from(CLOUD_SIDE) / u64::from(longest)).max(1)) as u32
    };
    let small = ops::resize::resize_to(
        image,
        side(image.width()),
        side(image.height()),
        ResizeFilter::Lanczos3,
        false,
        None,
    )?;
    opaque_png(&small)
}

/// Whether a service turned down a request that carried several pictures.
/// Services that take one picture answer with one of these.
fn refuses_pictures(error: &Error) -> bool {
    error.code == "httpStatus"
        && matches!(
            error.params.get("status").map_or("", String::as_str),
            "400" | "404" | "413" | "415" | "422"
        )
}

/// What is uploaded for an edit: the picture and, with an area to change,
/// its mask.
struct Upload {
    picture: Vec<u8>,
    mask: Option<Vec<u8>>,
}

impl Upload {
    fn of(source: &Source<'_>) -> Result<Self> {
        let image = source.image;
        let longest = image.width().max(image.height());
        if longest <= CLOUD_SIDE {
            return Ok(Self {
                picture: opaque_png(image)?,
                mask: source.mask.map(hole_mask_png).transpose()?,
            });
        }
        let side = |value: u32| {
            ((u64::from(value) * u64::from(CLOUD_SIDE) / u64::from(longest)).max(1)) as u32
        };
        let (width, height) = (side(image.width()), side(image.height()));
        let small =
            ops::resize::resize_to(image, width, height, ResizeFilter::Lanczos3, false, None)?;
        let mask = match source.mask {
            Some(mask) => Some(hole_mask_png(&resize_mask(mask, width, height)?)?),
            None => None,
        };
        Ok(Self {
            picture: opaque_png(&small)?,
            mask,
        })
    }
}

fn cloud(
    net: &Net,
    settings: &AiSettings,
    job: &Job<'_>,
    source: Option<&Source<'_>>,
    cancel: &CancelToken,
    tick: &Tick<'_>,
) -> Result<(Vec<Image>, &'static str)> {
    let endpoint = &settings.generation.cloud;
    let model = if job.checkpoint.is_empty() {
        endpoint.model.as_str()
    } else {
        job.checkpoint
    };
    if endpoint.url.trim().is_empty() || model.is_empty() {
        return Err(Error::new("providerNotSet"));
    }
    let base = endpoint.url.as_str();
    let key = access(settings, base)?;
    let upload = source.map(Upload::of).transpose()?;
    let references = job
        .references
        .iter()
        .take(MAX_REFERENCES)
        .map(cloud_png)
        .collect::<Result<Vec<_>>>()?;
    // References travel with the picture being changed, which stays first.
    // A service that takes one picture refuses them, and is asked again
    // without them.
    let with_references = std::cell::Cell::new(!references.is_empty());
    let ask = |size: Option<(u32, u32)>, count: u32| -> Result<Value> {
        let count_text = count.to_string();
        let size = size.map(|(width, height)| format!("{width}x{height}"));
        let extra: &[Vec<u8>] = if with_references.get() {
            &references
        } else {
            &[]
        };
        if upload.is_some() || !extra.is_empty() {
            let mut parts = vec![
                Part::field("model", model),
                Part::field("prompt", job.prompt),
                Part::field("n", &count_text),
            ];
            if let Some(size) = &size {
                parts.push(Part::field("size", size));
            }
            // One picture goes as `image`, several as a list.
            let field = if extra.is_empty() { "image" } else { "image[]" };
            if let Some(upload) = &upload {
                parts.push(Part::file(field, "image.png", "image/png", &upload.picture));
            }
            for picture in extra {
                parts.push(Part::file(field, "reference.png", "image/png", picture));
            }
            if let Some(mask) = upload.as_ref().and_then(|upload| upload.mask.as_ref()) {
                parts.push(Part::file("mask", "mask.png", "image/png", mask));
            }
            net.post_form(
                &format!("{base}/images/edits"),
                key.as_deref(),
                &parts,
                Some(GENERATION_TIMEOUT),
            )
        } else {
            let mut body = json!({ "model": model, "prompt": job.prompt, "n": count });
            if let Some(size) = size {
                body["size"] = json!(size);
            }
            net.post_json(
                &format!("{base}/images/generations"),
                key.as_deref(),
                &body,
                Some(GENERATION_TIMEOUT),
            )
        }
    };
    let once = |count: u32| -> Result<Vec<Image>> {
        let mut refusal = None;
        let mut answer = None;
        let mut sizes = cloud_sizes(job.width, job.height, source.is_none()).into_iter();
        let mut size = sizes.next();
        while let Some(asked) = size {
            match ask(asked, count) {
                Ok(value) => {
                    answer = Some(value);
                    break;
                }
                Err(error) if refuses_size(&error) => {
                    refusal = Some(error);
                    size = sizes.next();
                }
                // The same size is asked for again, without the references.
                Err(error) if with_references.get() && refuses_pictures(&error) => {
                    with_references.set(false);
                }
                Err(error) => return Err(error),
            }
        }
        let Some(answer) = answer else {
            return Err(refusal.unwrap_or_else(|| failed("the service accepted no size")));
        };
        let mut images = Vec::new();
        for item in answer["data"].as_array().into_iter().flatten() {
            if let Some(encoded) = item["b64_json"].as_str() {
                images.push(decode_image(&STANDARD.decode(encoded).map_err(failed)?)?);
            } else if let Some(url) = item["url"].as_str() {
                images.push(decode_image(&net.get(
                    url,
                    None,
                    Some(Duration::from_secs(120)),
                )?)?);
            }
        }
        Ok(images)
    };
    let mut images = Vec::new();
    let mut single = false;
    while (images.len() as u32) < job.count {
        cancel.check()?;
        let left = job.count - images.len() as u32;
        let count = if single { 1 } else { left };
        tick(images.len() as u32, job.count, 0, 0, None);
        match once(count) {
            Ok(batch) if batch.is_empty() => {
                if images.is_empty() {
                    return Err(failed("the service returned no pictures"));
                }
                break;
            }
            Ok(batch) => {
                if (batch.len() as u32) < count {
                    single = true;
                }
                images.extend(batch);
            }
            Err(error) if images.is_empty() && count > 1 && progress::refuses_count(&error) => {
                single = true;
            }
            Err(_error) if !images.is_empty() => break,
            Err(error) => return Err(error),
        }
    }
    images.truncate(job.count as usize);
    let notice = if references.is_empty() || with_references.get() {
        ""
    } else {
        REFERENCES_REFUSED
    };
    Ok((images, notice))
}

/// Whether the chosen provider sends pictures and prompts off this computer.
pub fn leaves_computer(settings: &AiSettings) -> bool {
    leaves_with(settings, settings.generation.provider)
}

/// Whether this generator, rather than the one in the settings, sends work
/// off this computer.
pub fn leaves_with(settings: &AiSettings, provider: GenerationProvider) -> bool {
    let generation = &settings.generation;
    match provider {
        GenerationProvider::None | GenerationProvider::SdCpp => false,
        GenerationProvider::Comfy => !net::is_local(&generation.comfy_url),
        GenerationProvider::Forge => !net::is_local(&generation.forge_url),
        GenerationProvider::Cloud => !net::is_local(&generation.cloud.url),
        GenerationProvider::Ideogram => !net::is_local(ideogram::base(settings)),
    }
}

/// The prompt with the LoRA tags Forge reads: `<lora:name:weight>`.
fn forge_prompt(prompt: &str, loras: &[Lora]) -> String {
    let mut text = prompt.to_owned();
    for lora in loras {
        // Forge names a LoRA by its file, without the folder and the extension.
        let file = lora.name.rsplit(['/', '\\']).next().unwrap_or(&lora.name);
        let name = LORA_EXTENSIONS
            .iter()
            .find_map(|extension| file.strip_suffix(extension))
            .unwrap_or(file);
        text.push_str(" <lora:");
        text.push_str(name);
        text.push(':');
        text.push_str(&trim_weight(lora.weight));
        text.push('>');
    }
    text
}

const LORA_EXTENSIONS: [&str; 3] = [".safetensors", ".ckpt", ".pt"];

fn trim_weight(value: f32) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Whether this generator applies a [`Tuning`] when a request names no
/// template. A ComfyUI template decides these things itself.
pub fn takes_tuning(settings: &AiSettings, provider: GenerationProvider) -> bool {
    takes_tuning_with(settings, provider, "")
}

/// Whether this generator applies a [`Tuning`] to a request that asks for
/// `template`; empty is the template of the settings.
pub fn takes_tuning_with(
    settings: &AiSettings,
    provider: GenerationProvider,
    template: &str,
) -> bool {
    match provider {
        GenerationProvider::Comfy => templates::chosen_id(settings, template) == templates::BUILTIN,
        GenerationProvider::Forge => true,
        GenerationProvider::None
        | GenerationProvider::SdCpp
        | GenerationProvider::Cloud
        | GenerationProvider::Ideogram => false,
    }
}

/// Reads the reference pictures of a request.
fn load_references(files: &[String]) -> Result<Vec<Image>> {
    files
        .iter()
        .map(|file| file.trim())
        .filter(|file| !file.is_empty())
        .take(MAX_REFERENCES)
        .map(|file| {
            let bytes = fs::read(file).map_err(|_| Error::new("notFound").with("path", file))?;
            decode_image(&bytes).map_err(|error| error.with("path", file))
        })
        .collect()
}

fn apply_forge_model(body: &mut Value, checkpoint: &str) {
    if checkpoint.is_empty() {
        return;
    }
    body["override_settings"] = json!({ "sd_model_checkpoint": checkpoint });
    body["override_settings_restore_afterwards"] = json!(false);
}

/// Generates pictures. `tick` is told the sampler step and, when the provider
/// sends one, a preview. A provider of `None` and an empty model use the settings.
pub fn generate(
    net: &Net,
    paths: &Paths,
    settings: &AiSettings,
    request: &GenerateRequest,
    source: Option<&Source<'_>>,
    cancel: &CancelToken,
    tick: &Tick<'_>,
) -> Result<Outcome> {
    if request.prompt.trim().is_empty() {
        return Err(Error::new("emptyPrompt"));
    }
    let defaults = &settings.generation;
    let provider = match request.provider {
        GenerationProvider::None => defaults.provider,
        chosen => chosen,
    };
    // A ComfyUI template brings its own numbers: what a request leaves
    // open is what the file has, and the settings come last.
    let template = if provider == GenerationProvider::Comfy {
        match templates::chosen(paths, settings, &request.template)? {
            // The template of the settings is for one kind of request; the
            // other kinds run the built-in graph. A template the request
            // names itself is run as asked.
            Some(loaded)
                if request.template.trim().is_empty() && !loaded.fits_picture(source.is_some()) =>
            {
                None
            }
            chosen => chosen,
        }
    } else {
        None
    };
    let own = template
        .as_ref()
        .map_or_default(|loaded| loaded.template.defaults);
    let pick = |value: u32, own: u32, fallback: u32| {
        if value != 0 {
            value
        } else if own != 0 {
            own
        } else {
            fallback
        }
    };
    let (width, height) = match source {
        Some(source) => (source.image.width(), source.image.height()),
        None => (
            (pick(request.width, own.width, defaults.width).clamp(64, 4096) / 8) * 8,
            (pick(request.height, own.height, defaults.height).clamp(64, 4096) / 8) * 8,
        ),
    };
    let negative = if request.negative.is_empty() {
        defaults.negative.clone()
    } else {
        request.negative.clone()
    };
    let styles = styles::selected(paths, &request.styles);
    let (prompt, negative) = styles::apply(request.prompt.trim(), &negative, &styles);
    let model = chosen_model(settings, provider, &request.model).to_owned();
    let steps = pick(request.steps, own.steps, defaults.steps).clamp(1, 150);
    let cfg = if request.cfg > 0.0 {
        request.cfg
    } else if own.cfg > 0.0 {
        own.cfg
    } else {
        defaults.cfg
    };
    let tuned = match provider {
        GenerationProvider::Comfy => template.is_none(),
        other => takes_tuning(settings, other),
    };
    let mut tuning = if tuned {
        request.tuning.tidy()
    } else {
        Tuning::default()
    };
    // Only a generator that looks at references has them read.
    let takes_references = match provider {
        GenerationProvider::Comfy => template
            .as_ref()
            .is_some_and(|loaded| loaded.references() > 0),
        GenerationProvider::Cloud | GenerationProvider::Ideogram => true,
        GenerationProvider::None | GenerationProvider::Forge | GenerationProvider::SdCpp => false,
    };
    let asked_references = request
        .references
        .iter()
        .any(|file| !file.trim().is_empty());
    let references = if takes_references {
        load_references(&request.references)?
    } else {
        Vec::new()
    };
    let skipped = if asked_references && !takes_references {
        REFERENCES_SKIPPED
    } else {
        ""
    };
    if provider == GenerationProvider::Forge {
        // Forge versions disagree on how a VAE is named in a request, so it
        // stays the one chosen in Forge itself.
        tuning.vae.clear();
    }
    let job = Job {
        prompt: &prompt,
        negative: &negative,
        width,
        height,
        steps,
        cfg,
        seed: request.seed.unwrap_or_else(|| u64::from(fastrand::u32(..))),
        count: request.count.clamp(1, MAX_COUNT),
        strength: request.strength.clamp(0.05, 1.0),
        checkpoint: &model,
        tuning: &tuning,
        references: &references,
    };
    cancel.check()?;
    let (images, notice) = match provider {
        GenerationProvider::None => return Err(Error::new("providerNotSet")),
        GenerationProvider::Comfy => (
            comfy(net, settings, &job, source, template.as_ref(), cancel, tick)?,
            skipped,
        ),
        GenerationProvider::Forge => (forge(net, settings, &job, source, cancel, tick)?, skipped),
        GenerationProvider::SdCpp => (sdcpp(paths, settings, &job, source, cancel, tick)?, skipped),
        GenerationProvider::Cloud => cloud(net, settings, &job, source, cancel, tick)?,
        GenerationProvider::Ideogram => (
            ideogram::generate(net, settings, &job, source, cancel, tick)?,
            "",
        ),
    };
    let seeds = (0..images.len())
        .map(|index| job.seed.wrapping_add(index as u64))
        .collect();
    Ok(Outcome {
        images,
        seeds,
        provider,
        model,
        prompt,
        negative,
        width,
        height,
        steps,
        cfg,
        tuning,
        template: template.map_or_default(|loaded| loaded.template.id),
        notice,
    })
}

/// Saves generated pictures as PNG files in the application's folder and
/// returns their paths. `notes` are the `parameters` blocks, one per picture;
/// a missing or empty note writes a plain PNG.
pub fn save_generated(
    paths: &Paths,
    images: &[Image],
    notes: Option<&[String]>,
) -> Result<Vec<PathBuf>> {
    let folder = paths.generated();
    fs::create_dir_all(&folder)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let mut saved = Vec::with_capacity(images.len());
    for (index, image) in images.iter().enumerate() {
        let mut number = index + 1;
        let path = loop {
            let candidate = folder.join(format!("pixelit-{stamp}-{number}.png"));
            if !candidate.exists() {
                break candidate;
            }
            number += images.len();
        };
        let mut bytes = png(image)?;
        if let Some(note) = notes
            .and_then(|notes| notes.get(index))
            .filter(|note| !note.is_empty())
        {
            bytes = pixelit_codecs::png_set_text(bytes, "parameters", note);
        }
        fs::write(&path, bytes)?;
        saved.push(path);
    }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use pixelit_core::{Color, Depth};

    use super::*;

    fn job() -> Job<'static> {
        Job {
            prompt: "a \"red\" fox",
            negative: "blur",
            width: 512,
            height: 768,
            steps: 20,
            cfg: 7.0,
            seed: 42,
            count: 1,
            strength: 0.5,
            checkpoint: "model.safetensors",
            tuning: &PLAIN,
            references: &[],
        }
    }

    static PLAIN: Tuning = Tuning {
        sampler: String::new(),
        scheduler: String::new(),
        clip: String::new(),
        clip_type: String::new(),
        vae: String::new(),
        loras: Vec::new(),
        embeddings: Vec::new(),
    };

    #[test]
    fn text_to_image_graph_is_complete() {
        let graph = comfy_graph(&job(), "model.safetensors", None, false, false);
        assert_eq!(graph["4"]["class_type"], "EmptyLatentImage");
        assert_eq!(graph["4"]["inputs"]["height"], 768);
        assert_eq!(graph["5"]["inputs"]["denoise"], 1.0);
        assert_eq!(graph["5"]["inputs"]["latent_image"][0], "4");
        assert!(graph.get("8").is_none());
        // Without a tuning everything comes from the checkpoint, as before.
        assert_eq!(graph["5"]["inputs"]["sampler_name"], "euler");
        assert_eq!(graph["5"]["inputs"]["scheduler"], "normal");
        assert_eq!(graph["5"]["inputs"]["model"], json!(["1", 0]));
        assert_eq!(graph["2"]["inputs"]["clip"], json!(["1", 1]));
        assert_eq!(graph["6"]["inputs"]["vae"], json!(["1", 2]));
        assert!(graph.get("10").is_none());
        assert!(graph.get("11").is_none());
        assert!(graph.get("20").is_none());
    }

    #[test]
    fn a_text_encoder_of_its_own_feeds_the_prompts_and_the_loras() {
        let tuning = Tuning {
            clip: String::from("clip_l.safetensors"),
            loras: vec![Lora {
                name: String::from("detail.safetensors"),
                weight: 1.0,
            }],
            ..Tuning::default()
        };
        let job = Job {
            tuning: &tuning,
            ..job()
        };
        let graph = comfy_graph(&job, "model.safetensors", None, false, false);
        assert_eq!(graph["11"]["class_type"], "CLIPLoader");
        assert_eq!(graph["11"]["inputs"]["clip_name"], "clip_l.safetensors");
        assert_eq!(graph["11"]["inputs"]["type"], "stable_diffusion");
        assert_eq!(graph["11"]["inputs"]["device"], "default");
        // The LoRA reads the model of the checkpoint and the loaded encoder.
        assert_eq!(graph["20"]["inputs"]["model"], json!(["1", 0]));
        assert_eq!(graph["20"]["inputs"]["clip"], json!(["11", 0]));
        assert_eq!(graph["2"]["inputs"]["clip"], json!(["20", 1]));

        let typed = Tuning {
            clip: String::from("t5xxl.safetensors"),
            clip_type: String::from("sd3"),
            ..Tuning::default()
        };
        let job = Job {
            tuning: &typed,
            ..job
        };
        let graph = comfy_graph(&job, "model.safetensors", None, false, false);
        assert_eq!(graph["11"]["inputs"]["type"], "sd3");
        assert_eq!(graph["2"]["inputs"]["clip"], json!(["11", 0]));
        assert_eq!(graph["3"]["inputs"]["clip"], json!(["11", 0]));
    }

    #[test]
    fn saved_files_are_read_from_every_list_asked_for() {
        let outputs = json!({
            "7": { "images": [{ "filename": "a.png", "subfolder": "", "type": "output" }] },
            "9": {
                "gifs": [{ "filename": "b.mp4", "subfolder": "video", "type": "output" }],
                "videos": [{ "filename": "c.mp4" }],
            },
        });
        let pictures = comfy_files(&outputs, &["images"]);
        assert_eq!(pictures.len(), 1);
        assert_eq!(
            pictures[0].url("http://127.0.0.1:8188"),
            "http://127.0.0.1:8188/view?filename=a.png&subfolder=&type=output"
        );
        let clips = comfy_files(&outputs, &["gifs", "videos"]);
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].subfolder, "video");
        assert_eq!(clips[1].kind, "output");
    }

    #[test]
    fn a_tuning_changes_the_sampler_the_vae_and_chains_the_loras() {
        let tuning = Tuning {
            sampler: String::from("dpmpp_2m"),
            scheduler: String::from("karras"),
            vae: String::from("sdxl_vae.safetensors"),
            loras: vec![
                Lora {
                    name: String::from("detail.safetensors"),
                    weight: 0.5,
                },
                Lora {
                    name: String::from("style.safetensors"),
                    weight: 1.0,
                },
            ],
            ..Tuning::default()
        };
        let job = Job {
            tuning: &tuning,
            ..job()
        };
        let graph = comfy_graph(&job, "model.safetensors", Some("in.png"), false, false);
        assert_eq!(graph["5"]["inputs"]["sampler_name"], "dpmpp_2m");
        assert_eq!(graph["5"]["inputs"]["scheduler"], "karras");
        assert_eq!(graph["10"]["class_type"], "VAELoader");
        assert_eq!(graph["10"]["inputs"]["vae_name"], "sdxl_vae.safetensors");
        assert_eq!(graph["4"]["inputs"]["vae"], json!(["10", 0]));
        assert_eq!(graph["6"]["inputs"]["vae"], json!(["10", 0]));
        // The first LoRA reads the checkpoint, the second reads the first,
        // and the sampler and both prompts read the last one.
        assert_eq!(graph["20"]["class_type"], "LoraLoader");
        assert_eq!(graph["20"]["inputs"]["lora_name"], "detail.safetensors");
        assert_eq!(graph["20"]["inputs"]["strength_model"], 0.5);
        assert_eq!(graph["20"]["inputs"]["model"], json!(["1", 0]));
        assert_eq!(graph["20"]["inputs"]["clip"], json!(["1", 1]));
        assert_eq!(graph["21"]["inputs"]["model"], json!(["20", 0]));
        assert_eq!(graph["21"]["inputs"]["clip"], json!(["20", 1]));
        assert_eq!(graph["5"]["inputs"]["model"], json!(["21", 0]));
        assert_eq!(graph["2"]["inputs"]["clip"], json!(["21", 1]));
        assert_eq!(graph["3"]["inputs"]["clip"], json!(["21", 1]));
    }

    #[test]
    fn a_break_joins_separately_encoded_pieces() {
        // Without the word both prompts are one node each, as before.
        let plain = comfy_graph(&job(), "model.safetensors", None, false, false);
        assert_eq!(plain["2"]["inputs"]["text"], "a \"red\" fox");
        assert_eq!(plain["3"]["inputs"]["text"], "blur");
        assert_eq!(plain["5"]["inputs"]["positive"], json!(["2", 0]));
        assert_eq!(plain["5"]["inputs"]["negative"], json!(["3", 0]));
        assert!(plain.get("100").is_none());
        assert!(plain.get("200").is_none());

        let job = Job {
            negative: "blur, BREAK watermark, logo BREAK, text",
            ..job()
        };
        let graph = comfy_graph(&job, "model.safetensors", None, false, false);
        assert_eq!(graph["3"]["inputs"]["text"], "blur");
        assert_eq!(graph["200"]["class_type"], "CLIPTextEncode");
        assert_eq!(graph["200"]["inputs"]["text"], "watermark, logo");
        assert_eq!(graph["200"]["inputs"]["clip"], json!(["1", 1]));
        assert_eq!(graph["201"]["class_type"], "ConditioningConcat");
        assert_eq!(graph["201"]["inputs"]["conditioning_to"], json!(["3", 0]));
        assert_eq!(
            graph["201"]["inputs"]["conditioning_from"],
            json!(["200", 0])
        );
        assert_eq!(graph["202"]["inputs"]["text"], "text");
        assert_eq!(graph["203"]["inputs"]["conditioning_to"], json!(["201", 0]));
        assert_eq!(graph["5"]["inputs"]["negative"], json!(["203", 0]));
        assert_eq!(graph["5"]["inputs"]["positive"], json!(["2", 0]));
    }

    #[test]
    fn a_break_is_a_word_of_its_own() {
        assert_eq!(prompt_pieces("a fox"), ["a fox"]);
        assert_eq!(prompt_pieces(""), [""]);
        assert_eq!(prompt_pieces("a BREAK b"), ["a", "b"]);
        assert_eq!(prompt_pieces("a,BREAK,b"), ["a", "b"]);
        assert_eq!(prompt_pieces("BREAK a BREAK"), ["a"]);
        assert_eq!(prompt_pieces("BREAK"), [""]);
        // Part of another word, or in lower case, it is only text.
        assert_eq!(prompt_pieces("a BREAKFAST b"), ["a BREAKFAST b"]);
        assert_eq!(prompt_pieces("a break b"), ["a break b"]);
        assert_eq!(prompt_pieces("лиса BREAK кот"), ["лиса", "кот"]);
        let many = vec!["x"; MAX_PIECES + 4].join(" BREAK ");
        let pieces = prompt_pieces(&many);
        assert_eq!(pieces.len(), MAX_PIECES);
        assert!(pieces[MAX_PIECES - 1].contains(BREAK));
    }

    #[test]
    fn comfy_is_told_which_words_are_embeddings() {
        let have = [
            String::from("zPDXL-neg"),
            String::from(r"sdxl\negativeXL_D"),
            String::from("EasyNegative"),
        ];
        assert_eq!(
            comfy_text("score_4, zPDXL-neg, negativexl_d, blurry", &have),
            r"score_4, embedding:zPDXL-neg, embedding:sdxl\negativeXL_D, blurry"
        );
        // Weights and groups stay around the name.
        assert_eq!(
            comfy_text("(easynegative:1.2), [zPDXL-neg]", &have),
            "(embedding:EasyNegative:1.2), [embedding:zPDXL-neg]"
        );
        // A name that already has the prefix is not given a second one.
        assert_eq!(
            comfy_text("embedding:zPDXL-neg, Embedding:EasyNegative", &have),
            "embedding:zPDXL-neg, Embedding:EasyNegative"
        );
        // Longer words and other scripts are text.
        assert_eq!(
            comfy_text("zPDXL-neg2, лиса, EasyNegativeV2", &have),
            "zPDXL-neg2, лиса, EasyNegativeV2"
        );
        assert_eq!(comfy_text("  ", &have), "  ");
        // A server without embeddings changes nothing.
        assert_eq!(comfy_text("zPDXL-neg, blurry", &[]), "zPDXL-neg, blurry");
    }

    #[test]
    fn chosen_embeddings_are_named_in_their_prompt() {
        let chosen = [
            Embedding {
                name: String::from(r"sdxl\zPDXL-neg"),
                weight: 1.0,
                negative: true,
            },
            Embedding {
                name: String::from("negativeXL_D"),
                weight: 1.2,
                negative: true,
            },
            Embedding {
                name: String::from("detailed"),
                weight: 0.8,
                negative: false,
            },
        ];
        // ComfyUI is told the listed name with its prefix.
        assert_eq!(
            with_embeddings("blurry, ", &chosen, true, true),
            r"blurry, embedding:sdxl\zPDXL-neg, (embedding:negativeXL_D:1.2)"
        );
        assert_eq!(
            with_embeddings("a fox", &chosen, false, true),
            "a fox, (embedding:detailed:0.8)"
        );
        // Forge reads the bare name of the file.
        assert_eq!(
            with_embeddings("", &chosen, true, false),
            "zPDXL-neg, (negativeXL_D:1.2)"
        );
        // One the text names already is left as the user wrote it.
        assert_eq!(
            with_embeddings(
                "zpdxl-neg, (embedding:negativeXL_D:0.5)",
                &chosen,
                true,
                true
            ),
            "zpdxl-neg, (embedding:negativeXL_D:0.5)"
        );
        // Nothing chosen for this prompt leaves it untouched.
        assert_eq!(
            with_embeddings("a fox, ", &chosen[..2], false, true),
            "a fox, "
        );
    }

    #[test]
    fn a_large_repaint_is_encoded_in_tiles() {
        let small = comfy_graph(&job(), "model.safetensors", Some("in.png"), false, false);
        assert_eq!(small["4"]["class_type"], "VAEEncode");
        assert_eq!(small["6"]["class_type"], "VAEDecode");
        assert!(small["4"]["inputs"].get("tile_size").is_none());
        let large = comfy_graph(&job(), "model.safetensors", Some("in.png"), false, true);
        assert_eq!(large["4"]["class_type"], "VAEEncodeTiled");
        assert_eq!(large["6"]["class_type"], "VAEDecodeTiled");
        for node in ["4", "6"] {
            assert_eq!(large[node]["inputs"]["tile_size"], 512);
            assert_eq!(large[node]["inputs"]["overlap"], 64);
            assert_eq!(large[node]["inputs"]["temporal_size"], 64);
            assert_eq!(large[node]["inputs"]["temporal_overlap"], 8);
        }
    }

    #[test]
    fn forge_reads_loras_from_the_prompt() {
        let loras = [
            Lora {
                name: String::from("sub/detail.safetensors"),
                weight: 0.8,
            },
            Lora {
                name: String::from("style_v1.5"),
                weight: 1.0,
            },
        ];
        assert_eq!(
            forge_prompt("a fox", &loras),
            "a fox <lora:detail:0.8> <lora:style_v1.5:1>"
        );
        assert_eq!(forge_prompt("a fox", &[]), "a fox");
    }

    #[test]
    fn a_template_takes_no_tuning() {
        let mut settings = AiSettings::default();
        assert!(takes_tuning(&settings, GenerationProvider::Comfy));
        assert!(takes_tuning(&settings, GenerationProvider::Forge));
        assert!(!takes_tuning(&settings, GenerationProvider::SdCpp));
        assert!(!takes_tuning(&settings, GenerationProvider::Cloud));
        assert!(!takes_tuning(&settings, GenerationProvider::Ideogram));
        assert!(!takes_tuning_with(
            &settings,
            GenerationProvider::Comfy,
            "my-flow"
        ));
        settings.generation.comfy_workflow = String::from("flow.json");
        assert!(!takes_tuning(&settings, GenerationProvider::Comfy));
        // The built-in graph can be asked for by name over a saved file.
        assert!(takes_tuning_with(
            &settings,
            GenerationProvider::Comfy,
            templates::BUILTIN
        ));
        settings.generation.comfy_template = String::from("my-flow");
        assert!(!takes_tuning(&settings, GenerationProvider::Comfy));
    }

    #[test]
    fn a_service_that_takes_one_picture_is_told_by_its_refusal() {
        let refusal = |status: u16| Error::new("httpStatus").with("status", status);
        assert!(refuses_pictures(&refusal(400)));
        assert!(refuses_pictures(&refusal(422)));
        assert!(!refuses_pictures(&refusal(401)));
        assert!(!refuses_pictures(&refusal(500)));
        assert!(!refuses_pictures(&Error::new("network")));
    }

    #[test]
    fn a_missing_reference_is_named() {
        let error = load_references(&[String::from("no-such-reference.png")]).unwrap_err();
        assert_eq!(error.code, "notFound");
        assert_eq!(error.params["path"], "no-such-reference.png");
        assert!(load_references(&[String::from("  ")]).unwrap().is_empty());
    }

    #[test]
    fn inpaint_graph_uses_the_mask() {
        let graph = comfy_graph(&job(), "model.safetensors", Some("in.png"), true, false);
        assert_eq!(graph["8"]["inputs"]["image"], "in.png");
        assert_eq!(graph["4"]["class_type"], "VAEEncode");
        assert_eq!(graph["9"]["class_type"], "SetLatentNoiseMask");
        assert_eq!(graph["5"]["inputs"]["latent_image"][0], "9");
        assert_eq!(graph["5"]["inputs"]["denoise"], 0.5);
    }

    #[test]
    fn names_are_encoded_for_addresses() {
        assert_eq!(percent_encode("a b/ч.png"), "a%20b%2F%D1%87.png");
    }

    #[test]
    fn cloud_needs_permission() {
        let mut settings = AiSettings::default();
        assert!(access(&settings, "http://127.0.0.1:8188").is_ok());
        let error = access(&settings, "https://api.example.com/v1").unwrap_err();
        assert_eq!(error.code, "cloudDisabled");
        settings.allow_cloud = true;
        assert!(access(&settings, "https://api.example.com/v1").is_ok());
        assert_eq!(access(&settings, "").unwrap_err().code, "badUrl");
    }

    #[test]
    fn provider_must_be_chosen() {
        let folder = tempfile::tempdir().unwrap();
        let paths = Paths::at(folder.path());
        let settings = AiSettings::default();
        let cancel = CancelToken::new();
        let mut request = GenerateRequest::default();
        let net = Net::new();
        let empty = generate(&net, &paths, &settings, &request, None, &cancel, &quiet).unwrap_err();
        assert_eq!(empty.code, "emptyPrompt");
        request.prompt = String::from("a fox");
        let unset = generate(&net, &paths, &settings, &request, None, &cancel, &quiet).unwrap_err();
        assert_eq!(unset.code, "providerNotSet");
        assert!(!leaves_computer(&settings));
        let mut body = json!({ "prompt": "a fox" });
        apply_forge_model(&mut body, "dream.safetensors");
        assert_eq!(
            body["override_settings"]["sd_model_checkpoint"],
            "dream.safetensors"
        );
        assert_eq!(body["override_settings_restore_afterwards"], false);
        apply_forge_model(&mut body, "");
        assert_eq!(
            body["override_settings"]["sd_model_checkpoint"],
            "dream.safetensors"
        );
    }

    #[test]
    fn holes_follow_the_mask() {
        let image = Image::new(2, 1, Depth::Eight, Color::rgb(10, 20, 30)).unwrap();
        let mask = Mask {
            width: 2,
            height: 1,
            data: vec![255, 0],
        };
        let bytes = png_with_holes(&Source {
            image: &image,
            mask: Some(&mask),
        })
        .unwrap();
        let back = decode_image(&bytes).unwrap();
        assert_eq!(back.pixel8(0, 0)[3], 0);
        assert_eq!(back.pixel8(1, 0), [10, 20, 30, 255]);
        let plain = decode_image(&mask_png(&mask).unwrap()).unwrap();
        assert_eq!(plain.pixel8(0, 0)[0], 255);
        assert_eq!(plain.pixel8(1, 0)[0], 0);
    }

    #[test]
    fn cloud_sizes_start_with_the_wanted_one() {
        assert_eq!(budget_size(512, 512), (1024, 1024));
        assert_eq!(budget_size(1024, 1024), (1024, 1024));
        assert_eq!(budget_size(1536, 1024), (1536, 1024));
        let (width, height) = budget_size(6000, 4000);
        assert_eq!((width % 16, height % 16), (0, 0));
        let area = u64::from(width) * u64::from(height);
        assert!((CLOUD_MIN_AREA..=CLOUD_MAX_AREA).contains(&area));
        assert!((f64::from(width) / f64::from(height) - 1.5).abs() < 0.05);
        let (width, height) = budget_size(300, 800);
        assert!(u64::from(width) * u64::from(height) >= CLOUD_MIN_AREA);
        assert!(height > width);

        assert_eq!(standard_size(1920, 1080), (1536, 1024));
        assert_eq!(standard_size(900, 1600), (1024, 1536));
        assert_eq!(standard_size(1000, 1100), (1024, 1024));

        assert_eq!(
            cloud_sizes(512, 512, true),
            [Some((512, 512)), Some((1024, 1024)), None]
        );
        assert_eq!(cloud_sizes(1024, 1024, true), [Some((1024, 1024)), None]);
        assert_eq!(cloud_sizes(2048, 1365, false), [Some((1536, 1024)), None]);
    }

    #[test]
    fn only_size_refusals_are_retried() {
        let refusal = Error::new("httpStatus")
            .with("status", 400)
            .detail("Invalid size '512x512'. Requested resolution is below the minimum.");
        assert!(refuses_size(&refusal));
        let key = Error::new("httpStatus")
            .with("status", 401)
            .detail("Missing bearer authentication in header");
        assert!(!refuses_size(&key));
        let busy = Error::new("httpStatus")
            .with("status", 400)
            .detail("The prompt was rejected");
        assert!(!refuses_size(&busy));
        assert!(!refuses_size(&Error::new("network").detail("size")));
    }

    #[test]
    fn uploads_are_reduced_and_carry_the_mask() {
        let image = Image::new(4096, 1024, Depth::Eight, Color::rgb(10, 20, 30)).unwrap();
        let mut mask = Mask {
            width: 4096,
            height: 1024,
            data: vec![0; 4096 * 1024],
        };
        mask.data[..4096 * 512].fill(255);
        let upload = Upload::of(&Source {
            image: &image,
            mask: Some(&mask),
        })
        .unwrap();
        let picture = decode_image(&upload.picture).unwrap();
        assert_eq!((picture.width(), picture.height()), (2048, 512));
        let holes = decode_image(&upload.mask.unwrap()).unwrap();
        assert_eq!((holes.width(), holes.height()), (2048, 512));
        assert_eq!(holes.pixel8(100, 10)[3], 0);
        assert_eq!(holes.pixel8(100, 500)[3], 255);

        let small = Image::new(8, 8, Depth::Eight, Color::WHITE).unwrap();
        let plain = Upload::of(&Source {
            image: &small,
            mask: None,
        })
        .unwrap();
        assert!(plain.mask.is_none());
        assert_eq!(decode_image(&plain.picture).unwrap().width(), 8);
    }

    #[test]
    fn generated_pictures_get_unique_names() {
        let folder = tempfile::tempdir().unwrap();
        let paths = Paths::at(folder.path());
        let image = Image::new(4, 4, Depth::Eight, Color::WHITE).unwrap();
        let first = save_generated(&paths, &[image.clone(), image.clone()], None).unwrap();
        let second = save_generated(&paths, &[image], None).unwrap();
        assert_eq!(first.len(), 2);
        assert!(first.iter().chain(&second).all(|path| path.is_file()));
        assert_ne!(first[0], second[0]);
    }
}
