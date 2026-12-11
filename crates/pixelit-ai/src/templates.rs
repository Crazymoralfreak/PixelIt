//! ComfyUI templates: graphs in the API format kept in the `workflows`
//! folder of the application's data.
//!
//! A template is the file ComfyUI wrote with "Export (API)", left as it was
//! written. Beside it lies a small file with the fields PixelIt fills before
//! a run: pairs of a node and one of its inputs, each with the role it plays.
//! The fields are found when the file is added and shown to the user, who can
//! change them.
//!
//! Files from before the library have `%prompt%` and the other marks in
//! their text. A mark is a field too: it is filled where it stands.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use pixelit_core::{Error, Result};
use pixelit_engine::store::{load_or_default, no_migration, save_json};
use pixelit_engine::Paths;

use crate::comfy_errors::file_slot;
use crate::config::{AiSettings, ModelKind};
use crate::net::Net;

/// The name a request uses for the graph built into PixelIt.
pub const BUILTIN: &str = "builtin";

/// The name of the file the old setting points at.
pub const FILE: &str = "file";

/// Version of the file that lies beside a template.
const VERSION: u32 = 1;

/// The ending of that file.
const FIELDS_SUFFIX: &str = ".fields.json";

/// Largest template file read.
const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Most references one template takes.
pub const MAX_REFERENCES: usize = 4;

/// What a field of a template is filled with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Prompt,
    Negative,
    /// The picture to change or to start a clip from.
    Image,
    /// A picture that shows what the result should look like.
    Reference,
    /// The clip to change.
    Video,
    Width,
    Height,
    Seed,
    Steps,
    Cfg,
    /// The checkpoint.
    Model,
    /// The number of frames.
    Length,
    /// Frames a second.
    Fps,
}

impl Role {
    /// The mark files from before the library use for this role.
    const fn mark(self) -> Option<&'static str> {
        match self {
            Self::Prompt => Some("%prompt%"),
            Self::Negative => Some("%negative%"),
            Self::Image => Some("%image%"),
            Self::Width => Some("%width%"),
            Self::Height => Some("%height%"),
            Self::Seed => Some("%seed%"),
            Self::Steps => Some("%steps%"),
            Self::Cfg => Some("%cfg%"),
            Self::Model => Some("%checkpoint%"),
            Self::Reference | Self::Video | Self::Length | Self::Fps => None,
        }
    }

    const MARKED: [Self; 9] = [
        Self::Prompt,
        Self::Negative,
        Self::Image,
        Self::Width,
        Self::Height,
        Self::Seed,
        Self::Steps,
        Self::Cfg,
        Self::Model,
    ];
}

/// One field: the input of a node and what goes into it. A field with an
/// empty node is a mark in the text of the file, named by `input`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Slot {
    pub role: Role,
    pub node: String,
    pub input: String,
}

/// What a template saves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Output {
    #[default]
    Image,
    Video,
}

/// What a template is for, told by its output and by what it takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Task {
    /// A picture from a text.
    Create,
    /// A picture from a picture.
    Edit,
    /// A clip from a text.
    TextVideo,
    /// A clip from a picture.
    ImageVideo,
    /// A clip from a clip.
    ClipVideo,
    /// A clip made better: it takes a clip and no text.
    Enhance,
}

/// Where a template came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    /// Added by the user.
    #[default]
    Library,
    /// Put into the library by a kit of models.
    Kit,
    /// The path of the old setting.
    File,
}

/// The numbers a template has in its own fields; zero for a field it lacks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Defaults {
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub cfg: f32,
    pub length: u32,
    pub fps: u32,
}

/// What lies beside a template file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Fields {
    name: String,
    output: Output,
    slots: Vec<Slot>,
    /// The kit that brought the template; empty for one the user added.
    kit: String,
    /// The step both sides of the picture are rounded to; zero keeps them.
    grid: u32,
    /// Wires laid when a run brings no reference.
    detours: Vec<Detour>,
}

/// A wire laid when a run brings no reference: the input is then fed from
/// another node, past the ones that only work with references.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Detour {
    pub node: String,
    pub input: String,
    pub from: String,
    pub output: u32,
}

/// The template a kit brings.
#[derive(Clone, Debug)]
pub struct Blueprint<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub kit: &'a str,
    /// The graph in the API format.
    pub text: &'a str,
    /// The fields; `None` leaves them to be found in the graph.
    pub slots: Option<Vec<Slot>>,
    pub grid: u32,
    pub detours: Vec<Detour>,
}

/// A template as the interface lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Template {
    pub id: String,
    pub name: String,
    pub origin: Origin,
    /// The kit that brought it; empty for one the user added.
    pub kit: String,
    pub output: Output,
    pub task: Task,
    /// The roles the template has fields for, each once.
    pub roles: Vec<Role>,
    /// How many references it takes.
    pub references: u32,
    pub defaults: Defaults,
    /// The file, for "show in folder".
    pub path: String,
}

impl Template {
    pub fn has(&self, role: Role) -> bool {
        self.roles.contains(&role)
    }
}

/// A template read for a run: its text and its fields.
#[derive(Clone, Debug)]
pub struct Loaded {
    pub template: Template,
    text: String,
    slots: Vec<Slot>,
    grid: u32,
    detours: Vec<Detour>,
}

/// A field found in a file, as the user is shown it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub role: Role,
    pub node: String,
    pub input: String,
    /// The class of the node, and the title the user gave it in ComfyUI.
    pub class: String,
    pub title: String,
    /// What the file has in this field now.
    pub value: String,
}

/// What a file looks like before it is added.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub name: String,
    pub output: Output,
    pub candidates: Vec<Candidate>,
}

/// What a run puts into the fields. A number of zero keeps what the file has.
#[derive(Clone, Copy, Debug)]
pub struct Values<'a> {
    pub prompt: &'a str,
    pub negative: &'a str,
    /// The name the server gave the uploaded picture.
    pub image: Option<&'a str>,
    pub references: &'a [String],
    pub video: Option<&'a str>,
    pub width: u32,
    pub height: u32,
    pub seed: u64,
    pub steps: u32,
    pub cfg: f32,
    /// Empty keeps the checkpoint of the file.
    pub model: &'a str,
    pub length: u32,
    pub fps: u32,
}

// ------------------------------------------------------------------ reading

fn folder(paths: &Paths) -> PathBuf {
    paths.workflows()
}

fn graph_path(paths: &Paths, id: &str) -> PathBuf {
    folder(paths).join(format!("{id}.json"))
}

fn fields_path(paths: &Paths, id: &str) -> PathBuf {
    folder(paths).join(format!("{id}{FIELDS_SUFFIX}"))
}

fn read_text(path: &Path) -> Result<String> {
    let size = fs::metadata(path)
        .map_err(|_| Error::new("notFound").with("path", path.display()))?
        .len();
    if size > MAX_BYTES {
        return Err(Error::new("fileTooLarge").with("path", path.display()));
    }
    let text = fs::read_to_string(path)?;
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

/// The marks that stand for a number, outside quotes.
const NUMBER_MARKS: [&str; 5] = ["%seed%", "%width%", "%height%", "%steps%", "%cfg%"];

/// The text with a number in place of every mark that stands for one, so
/// it parses as JSON. The marks of texts are inside strings already.
fn parsable(text: &str) -> String {
    let mut text = text.to_owned();
    for mark in NUMBER_MARKS {
        text = text.replace(mark, "0");
    }
    text
}

fn has_marks(text: &str) -> bool {
    Role::MARKED
        .iter()
        .filter_map(|role| role.mark())
        .any(|mark| text.contains(mark))
}

/// The graph of a file. A graph saved for the interface of ComfyUI is told
/// apart, since a server does not run it.
fn parse(text: &str) -> Result<Map<String, Value>> {
    let value: Value = serde_json::from_str(&parsable(text))
        .map_err(|error| Error::new("badWorkflow").detail(error))?;
    let Value::Object(graph) = value else {
        return Err(Error::new("badWorkflow"));
    };
    if graph.get("nodes").is_some_and(Value::is_array) && graph.contains_key("links") {
        return Err(Error::new("workflowUiFormat"));
    }
    let nodes = graph
        .values()
        .filter(|node| node["class_type"].is_string())
        .count();
    if nodes == 0 {
        return Err(Error::new("badWorkflow"));
    }
    Ok(graph)
}

/// The ids of the nodes, smaller numbers first.
fn ordered(graph: &Map<String, Value>) -> Vec<&str> {
    let mut ids: Vec<&str> = graph
        .iter()
        .filter(|(_, node)| node["class_type"].is_string())
        .map(|(id, _)| id.as_str())
        .collect();
    ids.sort_by(|a, b| match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(a), Ok(b)) => a.cmp(&b),
        _ => a.cmp(b),
    });
    ids
}

/// The node an input is wired to.
fn link(value: &Value) -> Option<&str> {
    let pair = value.as_array()?;
    if pair.len() == 2 && pair[1].is_u64() {
        pair[0].as_str()
    } else {
        None
    }
}

fn class_of<'a>(graph: &'a Map<String, Value>, id: &str) -> &'a str {
    graph
        .get(id)
        .and_then(|node| node["class_type"].as_str())
        .unwrap_or_default()
}

fn inputs_of<'a>(graph: &'a Map<String, Value>, id: &str) -> Option<&'a Map<String, Value>> {
    graph.get(id)?.get("inputs")?.as_object()
}

// ---------------------------------------------------------------- detection

/// Inputs that hold the words of a prompt.
const TEXT_INPUTS: [&str; 6] = ["text", "prompt", "t5xxl", "clip_l", "text_g", "text_l"];

/// Inputs of a node that only holds a text or a number for other nodes.
const VALUE_INPUTS: [&str; 5] = ["value", "text", "string", "prompt", "int"];

/// Nodes that save a clip.
const VIDEO_SAVERS: [&str; 5] = [
    "SaveVideo",
    "SaveWEBM",
    "SaveAnimatedWEBP",
    "SaveAnimatedPNG",
    "VHS_VideoCombine",
];

struct Finder<'a> {
    graph: &'a Map<String, Value>,
    found: Vec<Slot>,
}

impl Finder<'_> {
    fn add(&mut self, role: Role, node: &str, input: &str) {
        let taken = self
            .found
            .iter()
            .any(|slot| slot.node == node && slot.input == input);
        if !taken {
            self.found.push(Slot {
                role,
                node: node.to_owned(),
                input: input.to_owned(),
            });
        }
    }

    /// The fields with the words of one side of a sampler, reached through
    /// the nodes that pass a prompt on.
    fn texts(&mut self, start: &str, role: Role, seen: &mut HashSet<String>) {
        if !seen.insert(start.to_owned()) || seen.len() > 64 {
            return;
        }
        let Some(inputs) = inputs_of(self.graph, start) else {
            return;
        };
        let mut holds = false;
        for name in TEXT_INPUTS {
            match inputs.get(name) {
                Some(Value::String(_)) => {
                    self.add(role, start, name);
                    holds = true;
                }
                Some(wired) => {
                    // The words come from a node that holds a text for others.
                    if let Some(source) = link(wired) {
                        if let Some(input) = self.holder(source, false) {
                            self.add(role, source, input);
                            holds = true;
                        }
                    }
                }
                None => {}
            }
        }
        if holds {
            return;
        }
        let side = if role == Role::Negative {
            "negative"
        } else {
            "positive"
        };
        if let Some(next) = inputs.get(side).and_then(link) {
            self.texts(next, role, seen);
            return;
        }
        for (name, value) in inputs {
            let passes = name == "guider"
                || name.starts_with("conditioning")
                || (role == Role::Prompt && (name == "cond1" || name == "cond"));
            if let (true, Some(next)) = (passes, link(value)) {
                self.texts(next, role, seen);
            }
        }
    }

    /// The input of a node that holds one value for other nodes.
    fn holder(&self, node: &str, number: bool) -> Option<&'static str> {
        let inputs = inputs_of(self.graph, node)?;
        VALUE_INPUTS
            .into_iter()
            .chain(["seed", "noise_seed", "steps", "cfg"])
            .find(|name| match inputs.get(*name) {
                Some(Value::Number(_)) => number,
                Some(Value::String(_)) => !number,
                _ => false,
            })
    }

    /// A number of a sampler: in the sampler itself, or in the node one of
    /// `through` is wired to.
    fn number(&mut self, role: Role, sampler: &str, names: &[&str], through: &[&str]) {
        let Some(inputs) = inputs_of(self.graph, sampler) else {
            return;
        };
        for name in names {
            match inputs.get(*name) {
                Some(Value::Number(_)) => {
                    self.add(role, sampler, name);
                    return;
                }
                Some(wired) => {
                    if let Some(source) = link(wired) {
                        if let Some(input) = self.holder(source, true) {
                            self.add(role, source, input);
                            return;
                        }
                    }
                }
                None => {}
            }
        }
        for name in through {
            let Some(source) = inputs.get(*name).and_then(link) else {
                continue;
            };
            let Some(far) = inputs_of(self.graph, source) else {
                continue;
            };
            if let Some(input) = names
                .iter()
                .find(|input| far.get(**input).is_some_and(Value::is_number))
            {
                self.add(role, source, input);
                return;
            }
        }
    }
}

/// The fields of a graph, in the order the user reads them.
fn detect(graph: &Map<String, Value>, text: &str) -> Vec<Slot> {
    // A file with marks says itself where everything goes.
    if has_marks(text) {
        return Role::MARKED
            .iter()
            .filter_map(|role| {
                let mark = role.mark()?;
                text.contains(mark).then(|| Slot {
                    role: *role,
                    node: String::new(),
                    input: mark.to_owned(),
                })
            })
            .collect();
    }
    let mut finder = Finder {
        graph,
        found: Vec::new(),
    };
    let ids = ordered(graph);
    for id in &ids {
        let Some(inputs) = inputs_of(graph, id) else {
            continue;
        };
        let wired = |name: &str| inputs.get(name).and_then(link).is_some();
        let samples = (wired("positive") || wired("guider"))
            && ["latent_image", "seed", "noise_seed", "noise"]
                .iter()
                .any(|name| inputs.contains_key(*name));
        if !samples {
            continue;
        }
        finder.texts(id, Role::Prompt, &mut HashSet::new());
        finder.texts(id, Role::Negative, &mut HashSet::new());
        finder.number(Role::Seed, id, &["seed", "noise_seed"], &["noise"]);
        finder.number(Role::Steps, id, &["steps"], &["sigmas"]);
        finder.number(Role::Cfg, id, &["cfg"], &["guider"]);
    }
    // A graph without a negative prompt wires both sides to the same words.
    let prompts: Vec<(String, String)> = finder
        .found
        .iter()
        .filter(|slot| slot.role == Role::Prompt)
        .map(|slot| (slot.node.clone(), slot.input.clone()))
        .collect();
    finder.found.retain(|slot| {
        slot.role != Role::Negative || !prompts.contains(&(slot.node.clone(), slot.input.clone()))
    });
    let mut pictures = 0;
    let mut model = false;
    for id in &ids {
        let Some(inputs) = inputs_of(graph, id) else {
            continue;
        };
        let class = class_of(graph, id);
        let number = |name: &str| inputs.get(name).is_some_and(Value::is_number);
        let text = |name: &str| inputs.get(name).is_some_and(Value::is_string);
        if number("width")
            && number("height")
            && (inputs.contains_key("batch_size") || inputs.contains_key("length"))
        {
            finder.add(Role::Width, id, "width");
            finder.add(Role::Height, id, "height");
            if number("length") {
                finder.add(Role::Length, id, "length");
            }
        }
        for name in ["fps", "frame_rate"] {
            if number(name) {
                finder.add(Role::Fps, id, name);
            }
        }
        if class == "LoadImage" && text("image") {
            let role = if pictures == 0 {
                Role::Image
            } else {
                Role::Reference
            };
            pictures += 1;
            finder.add(role, id, "image");
        }
        if class == "LoadVideo" && text("file") {
            finder.add(Role::Video, id, "file");
        }
        if class == "VHS_LoadVideo" && text("video") {
            finder.add(Role::Video, id, "video");
        }
        if class == "CheckpointLoaderSimple" && text("ckpt_name") && !model {
            model = true;
            finder.add(Role::Model, id, "ckpt_name");
        }
    }
    let mut found = finder.found;
    found.sort_by_key(|slot| slot.role);
    found
}

fn output_of(graph: &Map<String, Value>) -> Output {
    let video = graph.values().any(|node| {
        node["class_type"]
            .as_str()
            .is_some_and(|class| VIDEO_SAVERS.contains(&class))
    });
    if video {
        Output::Video
    } else {
        Output::Image
    }
}

fn task_of(output: Output, slots: &[Slot]) -> Task {
    let has = |role: Role| slots.iter().any(|slot| slot.role == role);
    match output {
        Output::Image if has(Role::Image) => Task::Edit,
        Output::Image => Task::Create,
        Output::Video if has(Role::Video) && !has(Role::Prompt) => Task::Enhance,
        Output::Video if has(Role::Video) => Task::ClipVideo,
        Output::Video if has(Role::Image) => Task::ImageVideo,
        Output::Video => Task::TextVideo,
    }
}

fn shown(value: &Value) -> String {
    let text = match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let line = text.lines().next().unwrap_or_default();
    if line.chars().count() > 80 {
        let mut short: String = line.chars().take(80).collect();
        short.push('…');
        short
    } else {
        line.to_owned()
    }
}

fn candidate(graph: &Map<String, Value>, slot: &Slot) -> Candidate {
    let node = graph.get(&slot.node);
    Candidate {
        role: slot.role,
        node: slot.node.clone(),
        input: slot.input.clone(),
        class: class_of(graph, &slot.node).to_owned(),
        title: node
            .and_then(|node| node["_meta"]["title"].as_str())
            .unwrap_or_default()
            .to_owned(),
        value: node.map_or_default(|node| shown(&node["inputs"][slot.input.as_str()])),
    }
}

/// Keeps the fields that name an input the graph has, or a mark its text has.
fn valid(graph: &Map<String, Value>, text: &str, slots: Vec<Slot>) -> Vec<Slot> {
    let mut references = 0;
    slots
        .into_iter()
        .filter(|slot| {
            if slot.node.is_empty() {
                return slot.role.mark() == Some(slot.input.as_str()) && text.contains(&slot.input);
            }
            inputs_of(graph, &slot.node).is_some_and(|inputs| inputs.contains_key(&slot.input))
        })
        .filter(|slot| {
            if slot.role != Role::Reference {
                return true;
            }
            references += 1;
            references <= MAX_REFERENCES
        })
        .collect()
}

fn defaults_of(graph: &Map<String, Value>, slots: &[Slot]) -> Defaults {
    let number = |role: Role| -> f64 {
        slots
            .iter()
            .filter(|slot| slot.role == role && !slot.node.is_empty())
            .find_map(|slot| inputs_of(graph, &slot.node)?.get(&slot.input)?.as_f64())
            .unwrap_or(0.0)
    };
    let whole = |role: Role| number(role).clamp(0.0, f64::from(u32::MAX)) as u32;
    Defaults {
        width: whole(Role::Width),
        height: whole(Role::Height),
        steps: whole(Role::Steps),
        cfg: number(Role::Cfg) as f32,
        length: whole(Role::Length),
        fps: whole(Role::Fps),
    }
}

fn describe(
    id: &str,
    name: &str,
    origin: Origin,
    kit: &str,
    output: Output,
    graph: &Map<String, Value>,
    slots: &[Slot],
    path: &Path,
) -> Template {
    let mut roles: Vec<Role> = slots.iter().map(|slot| slot.role).collect();
    roles.sort();
    roles.dedup();
    Template {
        id: id.to_owned(),
        name: name.to_owned(),
        origin,
        kit: kit.to_owned(),
        output,
        task: task_of(output, slots),
        roles,
        references: slots
            .iter()
            .filter(|slot| slot.role == Role::Reference)
            .count() as u32,
        defaults: defaults_of(graph, slots),
        path: path.display().to_string(),
    }
}

// ------------------------------------------------------------------ library

/// What a file would be added as: its name, what it saves and its fields.
pub fn inspect(path: &Path) -> Result<Draft> {
    let text = read_text(path)?;
    let graph = parse(&text)?;
    let slots = detect(&graph, &text);
    Ok(Draft {
        name: path
            .file_stem()
            .map_or_default(|stem| stem.to_string_lossy().into_owned()),
        output: output_of(&graph),
        candidates: slots.iter().map(|slot| candidate(&graph, slot)).collect(),
    })
}

/// A name a file can have: letters, digits, dashes and underscores.
fn slug(name: &str) -> String {
    let mut slug = String::new();
    for letter in name.trim().chars() {
        if letter.is_alphanumeric() || letter == '_' {
            slug.extend(letter.to_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    let slug: String = slug.chars().take(48).collect();
    if slug.is_empty() || slug == BUILTIN || slug == FILE {
        String::from("template")
    } else {
        slug
    }
}

fn free_id(paths: &Paths, name: &str) -> String {
    let base = slug(name);
    let mut id = base.clone();
    let mut number = 2;
    while graph_path(paths, &id).exists() {
        id = format!("{base}-{number}");
        number += 1;
    }
    id
}

/// Puts a graph into the library under `id`, replacing what was there.
fn store(paths: &Paths, blueprint: &Blueprint<'_>, slots: Vec<Slot>) -> Result<Template> {
    let Blueprint { id, text, kit, .. } = *blueprint;
    let graph = parse(text)?;
    let slots = valid(&graph, text, slots);
    let output = output_of(&graph);
    let name = match blueprint.name.trim() {
        "" => id,
        name => name,
    };
    fs::create_dir_all(folder(paths))?;
    let path = graph_path(paths, id);
    fs::write(&path, text)?;
    save_json(
        &fields_path(paths, id),
        VERSION,
        &Fields {
            name: name.to_owned(),
            output,
            slots: slots.clone(),
            kit: kit.to_owned(),
            grid: blueprint.grid,
            detours: blueprint.detours.clone(),
        },
    )?;
    let origin = if kit.is_empty() {
        Origin::Library
    } else {
        Origin::Kit
    };
    Ok(describe(
        id, name, origin, kit, output, &graph, &slots, &path,
    ))
}

/// Adds a file to the library with the fields the user confirmed.
pub fn import(paths: &Paths, source: &Path, name: &str, slots: Vec<Slot>) -> Result<Template> {
    let text = read_text(source)?;
    let name = match name.trim() {
        "" => source
            .file_stem()
            .map_or_default(|stem| stem.to_string_lossy().into_owned()),
        name => name.to_owned(),
    };
    let id = free_id(paths, &name);
    let blueprint = Blueprint {
        id: &id,
        name: &name,
        kit: "",
        text: &text,
        slots: None,
        grid: 0,
        detours: Vec::new(),
    };
    store(paths, &blueprint, slots)
}

/// Puts the template of a kit into the library, with the fields the kit
/// names, or the ones the file itself shows when it names none. A copy the
/// kit put there before is replaced.
pub fn install(paths: &Paths, blueprint: &Blueprint<'_>) -> Result<Template> {
    let slots = match &blueprint.slots {
        Some(slots) => slots.clone(),
        None => detect(&parse(blueprint.text)?, blueprint.text),
    };
    store(paths, blueprint, slots)
}

/// Whether the library has a template under `id`.
pub fn exists(paths: &Paths, id: &str) -> bool {
    is_library_id(id) && graph_path(paths, id).is_file()
}

/// Removes a template from the library. The file of the old setting is not
/// in the library and stays where it is.
pub fn remove(paths: &Paths, id: &str) -> Result<bool> {
    if !is_library_id(id) {
        return Ok(false);
    }
    let path = graph_path(paths, id);
    let existed = path.is_file();
    if existed {
        fs::remove_file(&path)?;
    }
    let _ = fs::remove_file(fields_path(paths, id));
    Ok(existed)
}

fn is_library_id(id: &str) -> bool {
    !id.is_empty()
        && id != BUILTIN
        && id != FILE
        && id
            .chars()
            .all(|letter| letter.is_alphanumeric() || letter == '-' || letter == '_')
}

fn load_library(paths: &Paths, id: &str) -> Result<Loaded> {
    let path = graph_path(paths, id);
    if !is_library_id(id) || !path.is_file() {
        return Err(Error::new("templateMissing").with("name", id));
    }
    let text = read_text(&path)?;
    let graph = parse(&text)?;
    let fields_file = fields_path(paths, id);
    // A file dropped into the folder by hand has no fields beside it yet.
    let fields = if fields_file.is_file() {
        load_or_default::<Fields>(&fields_file, VERSION, no_migration)
    } else {
        Fields {
            name: id.to_owned(),
            output: output_of(&graph),
            slots: detect(&graph, &text),
            ..Fields::default()
        }
    };
    let slots = valid(&graph, &text, fields.slots);
    let output = output_of(&graph);
    let origin = if fields.kit.is_empty() {
        Origin::Library
    } else {
        Origin::Kit
    };
    let name = if fields.name.is_empty() {
        id
    } else {
        fields.name.as_str()
    };
    Ok(Loaded {
        template: describe(id, name, origin, &fields.kit, output, &graph, &slots, &path),
        text,
        slots,
        grid: fields.grid,
        detours: fields.detours,
    })
}

fn load_file(settings: &AiSettings) -> Result<Loaded> {
    let path = PathBuf::from(settings.generation.comfy_workflow.trim());
    if path.as_os_str().is_empty() {
        return Err(Error::new("templateMissing").with("name", FILE));
    }
    let text = read_text(&path)?;
    let graph = parse(&text)?;
    let slots = detect(&graph, &text);
    let output = output_of(&graph);
    let name = path
        .file_name()
        .map_or_default(|name| name.to_string_lossy().into_owned());
    Ok(Loaded {
        template: describe(FILE, &name, Origin::File, "", output, &graph, &slots, &path),
        text,
        slots,
        grid: 0,
        detours: Vec::new(),
    })
}

/// The name of the template a request runs: the one it asks for, or the one
/// of the settings. A saved path from before the library stands for itself.
pub fn chosen_id<'a>(settings: &'a AiSettings, asked: &'a str) -> &'a str {
    let asked = asked.trim();
    if !asked.is_empty() {
        return asked;
    }
    let saved = settings.generation.comfy_template.trim();
    if !saved.is_empty() {
        return saved;
    }
    if settings.generation.comfy_workflow.trim().is_empty() {
        BUILTIN
    } else {
        FILE
    }
}

/// The template a request runs; `None` is the graph built into PixelIt.
/// A template the settings name and the library no longer has is the
/// built-in graph too; one a request names itself must be there.
pub fn chosen(paths: &Paths, settings: &AiSettings, asked: &str) -> Result<Option<Loaded>> {
    match chosen_id(settings, asked) {
        BUILTIN => Ok(None),
        FILE => load_file(settings).map(Some),
        id if asked.trim().is_empty() && !exists(paths, id) => Ok(None),
        id => load_library(paths, id).map(Some),
    }
}

/// Every template: the library by name, then the file of the old setting.
/// A file that cannot be read is left out.
pub fn list(paths: &Paths, settings: &AiSettings) -> Vec<Template> {
    let mut found = Vec::new();
    if let Ok(entries) = fs::read_dir(folder(paths)) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(FIELDS_SUFFIX) {
                continue;
            }
            let Some(id) = name.strip_suffix(".json") else {
                continue;
            };
            if let Ok(loaded) = load_library(paths, id) {
                found.push(loaded.template);
            }
        }
    }
    found.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    if let Ok(loaded) = load_file(settings) {
        found.push(loaded.template);
    }
    found
}

// ------------------------------------------------------------------ filling

impl Loaded {
    /// How many references the template takes.
    pub fn references(&self) -> usize {
        self.template.references as usize
    }

    /// Whether the template makes a picture out of what a request brings:
    /// a picture to change, or nothing but words.
    pub fn fits_picture(&self, has_source: bool) -> bool {
        self.template.output == Output::Image && self.template.has(Role::Image) == has_source
    }

    /// Whether the model is a mark in the text, which needs a name in its
    /// place, rather than a field that can keep what the file has.
    pub(crate) fn marks_model(&self) -> bool {
        self.text.contains("%checkpoint%")
    }

    /// The graph with the fields filled.
    pub fn fill(&self, values: &Values<'_>) -> Result<Value> {
        let has = |role: Role| self.slots.iter().any(|slot| slot.role == role);
        if has(Role::Image) && values.image.is_none() {
            return Err(Error::new("templateNeedsImage").with("name", &self.template.name));
        }
        if has(Role::Video) && values.video.is_none() {
            return Err(Error::new("templateNeedsVideo").with("name", &self.template.name));
        }
        let mut graph: Value = serde_json::from_str(&self.marked(values))
            .map_err(|error| Error::new("badWorkflow").detail(error))?;
        let mut reference = 0;
        let mut unused = Vec::new();
        // A side is rounded to the step the model works in.
        let side = |value: u32| match self.grid {
            0 => value,
            grid => ((value + grid / 2) / grid).max(1) * grid,
        };
        for slot in self.slots.iter().filter(|slot| !slot.node.is_empty()) {
            let number = |value: u32| (value > 0).then(|| json!(value));
            let value = match slot.role {
                Role::Prompt => Some(json!(values.prompt)),
                Role::Negative => Some(json!(values.negative)),
                Role::Image => values.image.map(|name| json!(name)),
                Role::Reference => {
                    let name = values.references.get(reference);
                    reference += 1;
                    if name.is_none() {
                        // A field no picture came for leaves the graph.
                        unused.push(slot.node.clone());
                    }
                    name.map(|name| json!(name))
                }
                Role::Video => values.video.map(|name| json!(name)),
                Role::Width => number(values.width).map(|_| json!(side(values.width))),
                Role::Height => number(values.height).map(|_| json!(side(values.height))),
                Role::Seed => Some(json!(values.seed)),
                Role::Steps => number(values.steps),
                Role::Cfg => (values.cfg > 0.0).then(|| json!(values.cfg)),
                Role::Model => (!values.model.is_empty()).then(|| json!(values.model)),
                Role::Length => number(values.length),
                Role::Fps => number(values.fps),
            };
            if let Some(value) = value {
                graph[slot.node.as_str()]["inputs"][slot.input.as_str()] = value;
            }
        }
        if values.references.is_empty() {
            for detour in &self.detours {
                if graph[detour.node.as_str()]["inputs"].is_object() {
                    graph[detour.node.as_str()]["inputs"][detour.input.as_str()] =
                        json!([detour.from, detour.output]);
                }
            }
        }
        if let Some(nodes) = graph.as_object_mut() {
            cut(nodes, unused);
        }
        Ok(graph)
    }

    /// The text with its marks replaced. A text goes in as the inside of a
    /// JSON string, so quotes stay valid.
    fn marked(&self, values: &Values<'_>) -> String {
        if !has_marks(&self.text) {
            return self.text.clone();
        }
        let quoted = |text: &str| {
            let json = Value::String(text.to_owned()).to_string();
            json[1..json.len() - 1].to_owned()
        };
        self.text
            .replace("%prompt%", &quoted(values.prompt))
            .replace("%negative%", &quoted(values.negative))
            .replace("%image%", &quoted(values.image.unwrap_or_default()))
            .replace("%seed%", &values.seed.to_string())
            .replace("%width%", &values.width.to_string())
            .replace("%height%", &values.height.to_string())
            .replace("%steps%", &values.steps.to_string())
            .replace("%cfg%", &values.cfg.to_string())
            .replace("%checkpoint%", &quoted(values.model))
    }
}

/// Takes `unused` nodes out of a graph, with every wire that led from them.
/// A node that only passed such a picture on, and has no wire left, goes too.
fn cut(graph: &mut Map<String, Value>, unused: Vec<String>) {
    let mut gone: HashSet<String> = HashSet::new();
    let mut next = unused;
    while !next.is_empty() {
        for id in &next {
            graph.remove(id);
        }
        gone.extend(next.drain(..));
        for (id, node) in graph.iter_mut() {
            let Some(inputs) = node.get_mut("inputs").and_then(Value::as_object_mut) else {
                continue;
            };
            let before = inputs.len();
            inputs.retain(|_, value| link(value).is_none_or(|source| !gone.contains(source)));
            let lost = inputs.len() != before;
            let wired = inputs.values().any(|value| link(value).is_some());
            if lost && !wired {
                next.push(id.clone());
            }
        }
    }
}

// ----------------------------------------------------------------- checking

fn same_file(listed: &str, wanted: &str) -> bool {
    listed.replace('\\', "/") == wanted.replace('\\', "/")
}

/// What the server offers for one input of a node, required or optional.
fn choices(info: &Value, class: &str, input: &str) -> Vec<String> {
    for group in ["required", "optional"] {
        let entry = &info[class]["input"][group][input];
        let names: Vec<String> = entry[0]
            .as_array()
            .or_else(|| entry[1]["options"].as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        if !names.is_empty() {
            return names;
        }
    }
    Vec::new()
}

/// Compares the model files a graph names with what the server has, before
/// anything is uploaded. A server that does not answer is left to the run.
pub(crate) fn check(net: &Net, base: &str, key: Option<&str>, graph: &Value) -> Result<()> {
    let Some(nodes) = graph.as_object() else {
        return Ok(());
    };
    let mut known: BTreeMap<&str, Option<Value>> = BTreeMap::new();
    for id in ordered(nodes) {
        let class = class_of(nodes, id);
        let Some(inputs) = inputs_of(nodes, id) else {
            continue;
        };
        for (input, value) in inputs {
            let (Some(name), Some(slot)) = (value.as_str(), file_slot(class, input)) else {
                continue;
            };
            let info = known.entry(class).or_insert_with(|| {
                net.get_json(
                    &format!("{base}/object_info/{class}"),
                    key,
                    Some(Duration::from_secs(20)),
                )
                .ok()
            });
            let Some(info) = info else {
                return Ok(());
            };
            if info.get(class).is_none() {
                return Err(Error::new("comfyMissingNode").with("node", class));
            }
            let offered = choices(info, class, input);
            if offered.is_empty() || offered.iter().any(|listed| same_file(listed, name)) {
                continue;
            }
            return Err(Error::new("comfyMissingFile")
                .with("node", class)
                .with("value", name)
                .with("folder", format!("models/{}", slot.folder))
                .with("kind", slot.kind.map_or("", ModelKind::name)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: &str = r#"{
        "3": { "class_type": "KSampler", "inputs": {
            "seed": 5, "steps": 20, "cfg": 7.5, "sampler_name": "euler", "scheduler": "normal", "denoise": 1,
            "model": ["4", 0], "positive": ["6", 0], "negative": ["7", 0], "latent_image": ["5", 0] } },
        "4": { "class_type": "CheckpointLoaderSimple", "inputs": { "ckpt_name": "sdxl.safetensors" } },
        "5": { "class_type": "EmptyLatentImage", "inputs": { "width": 832, "height": 1216, "batch_size": 1 } },
        "6": { "class_type": "CLIPTextEncode", "inputs": { "text": "a fox", "clip": ["4", 1] },
               "_meta": { "title": "Positive" } },
        "7": { "class_type": "CLIPTextEncode", "inputs": { "text": "blur", "clip": ["4", 1] } },
        "8": { "class_type": "VAEDecode", "inputs": { "samples": ["3", 0], "vae": ["4", 2] } },
        "9": { "class_type": "SaveImage", "inputs": { "filename_prefix": "x", "images": ["8", 0] } }
    }"#;

    const VIDEO: &str = r#"{
        "1": { "class_type": "LoadImage", "inputs": { "image": "start.png" } },
        "2": { "class_type": "CLIPTextEncode", "inputs": { "text": "it moves", "clip": ["9", 0] } },
        "3": { "class_type": "CLIPTextEncode", "inputs": { "text": "static", "clip": ["9", 0] } },
        "4": { "class_type": "WanImageToVideo", "inputs": {
            "width": 1280, "height": 720, "length": 81, "batch_size": 1,
            "positive": ["2", 0], "negative": ["3", 0], "vae": ["10", 0], "start_image": ["1", 0] } },
        "5": { "class_type": "KSamplerAdvanced", "inputs": {
            "noise_seed": 1, "steps": 20, "cfg": 3.5, "add_noise": "enable",
            "model": ["11", 0], "positive": ["4", 0], "negative": ["4", 1], "latent_image": ["4", 2] } },
        "6": { "class_type": "VAEDecode", "inputs": { "samples": ["5", 0], "vae": ["10", 0] } },
        "7": { "class_type": "CreateVideo", "inputs": { "fps": 16, "images": ["6", 0] } },
        "8": { "class_type": "SaveVideo", "inputs": { "filename_prefix": "v", "video": ["7", 0] } },
        "9": { "class_type": "CLIPLoader", "inputs": { "clip_name": "umt5.safetensors", "type": "wan" } },
        "10": { "class_type": "VAELoader", "inputs": { "vae_name": "wan_vae.safetensors" } },
        "11": { "class_type": "UNETLoader", "inputs": { "unet_name": "wan_i2v.safetensors", "weight_dtype": "default" } }
    }"#;

    const CUSTOM: &str = r#"{
        "1": { "class_type": "RandomNoise", "inputs": { "noise_seed": 9 } },
        "2": { "class_type": "CLIPTextEncode", "inputs": { "text": ["12", 0], "clip": ["7", 0] } },
        "3": { "class_type": "FluxGuidance", "inputs": { "guidance": 3.5, "conditioning": ["2", 0] } },
        "4": { "class_type": "BasicGuider", "inputs": { "model": ["8", 0], "conditioning": ["3", 0] } },
        "5": { "class_type": "BasicScheduler", "inputs": { "steps": 28, "scheduler": "simple", "denoise": 1, "model": ["8", 0] } },
        "6": { "class_type": "SamplerCustomAdvanced", "inputs": {
            "noise": ["1", 0], "guider": ["4", 0], "sampler": ["9", 0], "sigmas": ["5", 0], "latent_image": ["10", 0] } },
        "10": { "class_type": "EmptySD3LatentImage", "inputs": { "width": 1024, "height": 1024, "batch_size": 1 } },
        "12": { "class_type": "PrimitiveStringMultiline", "inputs": { "value": "a cat" } },
        "13": { "class_type": "SaveImage", "inputs": { "filename_prefix": "x", "images": ["11", 0] } }
    }"#;

    fn of_kit<'a>(
        id: &'a str,
        name: &'a str,
        text: &'a str,
        slots: Option<Vec<Slot>>,
    ) -> Blueprint<'a> {
        Blueprint {
            id,
            name,
            kit: "kit",
            text,
            slots,
            grid: 0,
            detours: Vec::new(),
        }
    }

    fn slots_of(text: &str) -> Vec<Slot> {
        detect(&parse(text).unwrap(), text)
    }

    fn at(slots: &[Slot], role: Role) -> Vec<(&str, &str)> {
        slots
            .iter()
            .filter(|slot| slot.role == role)
            .map(|slot| (slot.node.as_str(), slot.input.as_str()))
            .collect()
    }

    fn values<'a>() -> Values<'a> {
        Values {
            prompt: "a \"red\" fox",
            negative: "fog",
            image: None,
            references: &[],
            video: None,
            width: 0,
            height: 0,
            seed: 42,
            steps: 0,
            cfg: 0.0,
            model: "",
            length: 0,
            fps: 0,
        }
    }

    #[test]
    fn the_fields_of_a_plain_graph_are_found_by_the_wires_of_its_sampler() {
        let slots = slots_of(PLAIN);
        assert_eq!(at(&slots, Role::Prompt), [("6", "text")]);
        assert_eq!(at(&slots, Role::Negative), [("7", "text")]);
        assert_eq!(at(&slots, Role::Seed), [("3", "seed")]);
        assert_eq!(at(&slots, Role::Steps), [("3", "steps")]);
        assert_eq!(at(&slots, Role::Cfg), [("3", "cfg")]);
        assert_eq!(at(&slots, Role::Width), [("5", "width")]);
        assert_eq!(at(&slots, Role::Height), [("5", "height")]);
        assert_eq!(at(&slots, Role::Model), [("4", "ckpt_name")]);
        assert!(at(&slots, Role::Image).is_empty());
        let graph = parse(PLAIN).unwrap();
        assert_eq!(output_of(&graph), Output::Image);
        assert_eq!(task_of(Output::Image, &slots), Task::Create);
        let defaults = defaults_of(&graph, &slots);
        assert_eq!(
            (defaults.width, defaults.height, defaults.steps),
            (832, 1216, 20)
        );
        assert!((defaults.cfg - 7.5).abs() < f32::EPSILON);
    }

    #[test]
    fn a_video_graph_is_told_by_its_save_node_and_its_picture() {
        let slots = slots_of(VIDEO);
        assert_eq!(at(&slots, Role::Prompt), [("2", "text")]);
        assert_eq!(at(&slots, Role::Negative), [("3", "text")]);
        assert_eq!(at(&slots, Role::Seed), [("5", "noise_seed")]);
        assert_eq!(at(&slots, Role::Image), [("1", "image")]);
        assert_eq!(at(&slots, Role::Length), [("4", "length")]);
        assert_eq!(at(&slots, Role::Fps), [("7", "fps")]);
        let graph = parse(VIDEO).unwrap();
        assert_eq!(output_of(&graph), Output::Video);
        assert_eq!(task_of(Output::Video, &slots), Task::ImageVideo);
        let defaults = defaults_of(&graph, &slots);
        assert_eq!((defaults.length, defaults.fps), (81, 16));
    }

    #[test]
    fn a_custom_sampler_is_followed_through_its_guider_and_its_holders() {
        let slots = slots_of(CUSTOM);
        assert_eq!(at(&slots, Role::Prompt), [("12", "value")]);
        assert!(at(&slots, Role::Negative).is_empty());
        assert_eq!(at(&slots, Role::Seed), [("1", "noise_seed")]);
        assert_eq!(at(&slots, Role::Steps), [("5", "steps")]);
    }

    #[test]
    fn a_graph_of_the_interface_is_told_apart() {
        let ui = r#"{"nodes":[{"id":1,"type":"KSampler"}],"links":[],"version":0.4}"#;
        assert_eq!(parse(ui).unwrap_err().code, "workflowUiFormat");
        assert_eq!(parse("[]").unwrap_err().code, "badWorkflow");
        assert_eq!(parse("{").unwrap_err().code, "badWorkflow");
        assert_eq!(parse(r#"{"a":1}"#).unwrap_err().code, "badWorkflow");
    }

    #[test]
    fn a_template_is_kept_filled_listed_and_removed() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let source = home.path().join("My Flow.json");
        fs::write(&source, PLAIN).unwrap();
        let draft = inspect(&source).unwrap();
        assert_eq!(draft.name, "My Flow");
        let prompt = draft
            .candidates
            .iter()
            .find(|candidate| candidate.role == Role::Prompt)
            .unwrap();
        assert_eq!(
            (prompt.title.as_str(), prompt.value.as_str()),
            ("Positive", "a fox")
        );

        // The user leaves the checkpoint of the file alone.
        let slots: Vec<Slot> = slots_of(PLAIN)
            .into_iter()
            .filter(|slot| slot.role != Role::Model)
            .collect();
        let template = import(&paths, &source, "", slots).unwrap();
        assert_eq!(template.id, "my-flow");
        assert!(!template.has(Role::Model));
        // The file stays as ComfyUI wrote it.
        assert_eq!(
            fs::read_to_string(graph_path(&paths, "my-flow")).unwrap(),
            PLAIN
        );

        let settings = AiSettings::default();
        let loaded = chosen(&paths, &settings, "my-flow").unwrap().unwrap();
        let graph = loaded
            .fill(&Values {
                width: 640,
                model: "other.safetensors",
                ..values()
            })
            .unwrap();
        assert_eq!(graph["6"]["inputs"]["text"], "a \"red\" fox");
        assert_eq!(graph["7"]["inputs"]["text"], "fog");
        assert_eq!(graph["3"]["inputs"]["seed"], 42);
        assert_eq!(graph["5"]["inputs"]["width"], 640);
        // A number of zero keeps what the file has.
        assert_eq!(graph["5"]["inputs"]["height"], 1216);
        assert_eq!(graph["3"]["inputs"]["steps"], 20);
        assert_eq!(graph["4"]["inputs"]["ckpt_name"], "sdxl.safetensors");

        assert_eq!(list(&paths, &settings).len(), 1);
        assert_eq!(
            import(&paths, &source, "", Vec::new()).unwrap().id,
            "my-flow-2"
        );
        assert!(remove(&paths, "my-flow").unwrap());
        assert!(!remove(&paths, "../my-flow").unwrap());
        assert_eq!(
            chosen(&paths, &settings, "my-flow").unwrap_err().code,
            "templateMissing"
        );
    }

    #[test]
    fn the_file_of_the_old_setting_is_a_template_filled_by_its_marks() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let path = home.path().join("flow.json");
        fs::write(
            &path,
            r#"{"1":{"class_type":"X","inputs":{"text":"best, %prompt%","seed":%seed%,"w":%width%,"ckpt":"%checkpoint%"}}}"#,
        )
        .unwrap();
        let mut settings = AiSettings::default();
        assert!(chosen(&paths, &settings, "").unwrap().is_none());
        settings.generation.comfy_workflow = path.display().to_string();
        assert_eq!(chosen_id(&settings, ""), FILE);
        assert_eq!(chosen_id(&settings, BUILTIN), BUILTIN);
        let loaded = chosen(&paths, &settings, "").unwrap().unwrap();
        assert_eq!(loaded.template.origin, Origin::File);
        assert!(loaded.template.has(Role::Model));
        assert!(!loaded.template.has(Role::Negative));
        let graph = loaded
            .fill(&Values {
                width: 512,
                model: "m.safetensors",
                ..values()
            })
            .unwrap();
        assert_eq!(graph["1"]["inputs"]["text"], "best, a \"red\" fox");
        assert_eq!(graph["1"]["inputs"]["seed"], 42);
        assert_eq!(graph["1"]["inputs"]["w"], 512);
        assert_eq!(graph["1"]["inputs"]["ckpt"], "m.safetensors");
        assert_eq!(list(&paths, &settings).len(), 1);

        settings.generation.comfy_template = String::from(BUILTIN);
        assert!(chosen(&paths, &settings, "").unwrap().is_none());
        // A template that was removed after the settings named it.
        settings.generation.comfy_template = String::from("gone");
        assert!(chosen(&paths, &settings, "").unwrap().is_none());
        assert_eq!(
            chosen(&paths, &settings, "gone").unwrap_err().code,
            "templateMissing"
        );
    }

    #[test]
    fn pictures_and_references_go_into_their_fields() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let text = r#"{
            "1": { "class_type": "LoadImage", "inputs": { "image": "a.png" } },
            "2": { "class_type": "LoadImage", "inputs": { "image": "b.png" } },
            "3": { "class_type": "LoadImage", "inputs": { "image": "c.png" } },
            "4": { "class_type": "ImageScale", "inputs": { "image": ["3", 0], "width": 64 } },
            "5": { "class_type": "Mix", "inputs": {
                "images.image0": ["1", 0], "images.image1": ["2", 0], "images.image2": ["4", 0] } },
            "9": { "class_type": "SaveImage", "inputs": { "images": ["5", 0] } }
        }"#;
        let template = install(&paths, &of_kit("kit-edit", "Edit", text, None)).unwrap();
        assert_eq!(template.origin, Origin::Kit);
        assert_eq!(template.task, Task::Edit);
        assert_eq!(template.references, 2);
        assert!(exists(&paths, "kit-edit"));
        assert!(!exists(&paths, "kit-other"));
        let loaded = chosen(&paths, &AiSettings::default(), "kit-edit")
            .unwrap()
            .unwrap();
        assert_eq!(
            loaded.fill(&values()).unwrap_err().code,
            "templateNeedsImage"
        );
        let one = [String::from("ref.png")];
        let graph = loaded
            .fill(&Values {
                image: Some("source.png"),
                references: &one,
                ..values()
            })
            .unwrap();
        assert_eq!(graph["1"]["inputs"]["image"], "source.png");
        assert_eq!(graph["2"]["inputs"]["image"], "ref.png");
        // A field no picture came for leaves the graph, with the node that
        // only passed its picture on and the wire that led from it.
        assert!(graph.get("3").is_none());
        assert!(graph.get("4").is_none());
        assert_eq!(graph["5"]["inputs"]["images.image1"][0], "2");
        assert!(graph["5"]["inputs"].get("images.image2").is_none());
        let alone = loaded
            .fill(&Values {
                image: Some("source.png"),
                ..values()
            })
            .unwrap();
        assert!(alone.get("2").is_none());
        assert_eq!(alone["5"]["inputs"]["images.image0"][0], "1");
        assert!(alone["5"]["inputs"].get("images.image1").is_none());
    }

    #[test]
    fn a_kit_names_the_fields_of_its_template() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let slots = vec![Slot {
            role: Role::Prompt,
            node: String::from("7"),
            input: String::from("text"),
        }];
        let template = install(&paths, &of_kit("kit-plain", "Plain", PLAIN, Some(slots))).unwrap();
        assert_eq!(template.roles, [Role::Prompt]);
        let loaded = chosen(&paths, &AiSettings::default(), "kit-plain")
            .unwrap()
            .unwrap();
        let graph = loaded.fill(&values()).unwrap();
        assert_eq!(graph["7"]["inputs"]["text"], "a \"red\" fox");
        assert_eq!(graph["6"]["inputs"]["text"], "a fox");
    }
}
