//! What ComfyUI says when a graph fails, turned into an error short enough
//! for one line. The whole answer travels with the error as `log`, so the
//! interface can offer it for copying and never prints it by itself.

use serde_json::Value;

use pixelit_core::Error;

use crate::config::ModelKind;

/// Most of an answer kept with an error.
const LOG_LIMIT: usize = 24 * 1024;

/// Longest line of the server shown to the user.
const LINE_LIMIT: usize = 240;

/// Where ComfyUI looks for the file one input of a loader names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Slot {
    /// The folder inside `models`.
    pub(crate) folder: &'static str,
    /// The kind the model search knows this folder as, when it knows it.
    pub(crate) kind: Option<ModelKind>,
}

// Wrapped, so every arm of `file_slot` reads the same way.
#[allow(clippy::unnecessary_wraps)]
const fn slot(folder: &'static str, kind: Option<ModelKind>) -> Option<Slot> {
    Some(Slot { folder, kind })
}

/// The folder behind an input that names a model file. `None` for an input
/// that takes something else: a number, a text, a picture.
pub(crate) fn file_slot(node: &str, input: &str) -> Option<Slot> {
    match (node, input) {
        (_, "ckpt_name") => slot("checkpoints", Some(ModelKind::Checkpoints)),
        (_, "vae_name") => slot("vae", Some(ModelKind::Vaes)),
        (_, "lora_name") => slot("loras", Some(ModelKind::Loras)),
        (_, "unet_name") => slot("diffusion_models", Some(ModelKind::Diffusion)),
        (_, "control_net_name") => slot("controlnet", Some(ModelKind::ControlNet)),
        ("CLIPVisionLoader", "clip_name") => slot("clip_vision", Some(ModelKind::ClipVision)),
        (
            "CLIPLoader" | "DualCLIPLoader" | "TripleCLIPLoader" | "QuadrupleCLIPLoader",
            "clip_name" | "clip_name1" | "clip_name2" | "clip_name3" | "clip_name4",
        ) => slot("text_encoders", Some(ModelKind::Clips)),
        ("UpscaleModelLoader", "model_name") => slot("upscale_models", Some(ModelKind::Upscale)),
        ("FrameInterpolationModelLoader", "model_name") => {
            slot("frame_interpolation", Some(ModelKind::Interpolation))
        }
        ("StyleModelLoader", "style_model_name") => slot("style_models", None),
        ("GLIGENLoader", "gligen_name") => slot("gligen", None),
        ("PhotoMakerLoader", "photomaker_model_name") => slot("photomaker", None),
        ("ModelPatchLoader", "name") => slot("model_patches", None),
        ("IPAdapterModelLoader", "ipadapter_file") => slot("ipadapter", None),
        ("LatentUpscaleModelLoader", "model_name") => slot("latent_upscale_models", None),
        ("AudioEncoderLoader", "audio_encoder_name") => slot("audio_encoders", None),
        _ => None,
    }
}

/// The first line of a text that says something, without the `ERROR:` a
/// node puts before it.
fn first_line(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let line = line.strip_prefix("ERROR:").map_or(line, str::trim);
    cut(line, LINE_LIMIT)
}

/// At most `limit` characters of a text.
fn cut(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(limit).collect();
    short.push('…');
    short
}

fn text_of<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or_default()
}

/// A value of an answer as a word of a sentence: a text without its quotes.
fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn pretty(value: &Value) -> String {
    cut(
        &serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string()),
        LOG_LIMIT,
    )
}

/// The record of a run as a text a person can read: the node, the exception
/// and the traceback, each on lines of its own.
fn execution_log(record: &Value) -> String {
    let mut log = format!(
        "{} (node {}): {}\n{}\n",
        text_of(record, "node_type"),
        shown(&record["node_id"]),
        text_of(record, "exception_type"),
        text_of(record, "exception_message").trim_end(),
    );
    for line in record["traceback"].as_array().into_iter().flatten() {
        log.push_str(line.as_str().unwrap_or_default());
    }
    cut(log.trim_end(), LOG_LIMIT)
}

/// The error of a run that stopped in a node. `messages` is the
/// `status.messages` list of its history record: a list of pairs, a name and
/// its data.
pub(crate) fn execution(messages: &Value) -> Error {
    let record = messages
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| entry[0].as_str() == Some("execution_error"))
        .map(|entry| &entry[1]);
    let Some(record) = record else {
        let interrupted = messages
            .as_array()
            .into_iter()
            .flatten()
            .any(|entry| entry[0].as_str() == Some("execution_interrupted"));
        if interrupted {
            return Error::cancelled();
        }
        return Error::new("comfyStopped").with("log", pretty(messages));
    };
    let node = text_of(record, "node_type");
    let message = text_of(record, "exception_message");
    let log = execution_log(record);
    // A checkpoint without a text encoder: a model that is loaded in parts.
    if message
        .to_ascii_lowercase()
        .contains("clip input is invalid")
    {
        return Error::new("comfyNoClip")
            .with("node", node)
            .with("log", log);
    }
    Error::new("comfyNode")
        .with("node", node)
        .with("message", first_line(message))
        .with("log", log)
}

/// The error of a graph ComfyUI did not queue. Its answer names the node and
/// the value it does not have.
pub(crate) fn refusal(status: u16, body: &[u8]) -> Error {
    let Ok(answer) = serde_json::from_slice::<Value>(body) else {
        let text = String::from_utf8_lossy(body);
        return Error::new("httpStatus")
            .with("status", status)
            .detail(cut(text.trim(), LINE_LIMIT));
    };
    let log = pretty(&answer);
    let nodes = answer["node_errors"].as_object();
    let problems = nodes.into_iter().flatten().flat_map(|(_, node)| {
        let class = text_of(node, "class_type");
        node["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .map(move |problem| (class, problem))
    });
    let mut first = None;
    for (class, problem) in problems {
        let input = text_of(&problem["extra_info"], "input_name");
        if text_of(problem, "type") == "value_not_in_list" {
            let value = shown(&problem["extra_info"]["received_value"]);
            return match file_slot(class, input) {
                Some(slot) => Error::new("comfyMissingFile")
                    .with("node", class)
                    .with("value", value)
                    .with("folder", format!("models/{}", slot.folder))
                    .with("kind", slot.kind.map_or("", ModelKind::name))
                    .with("log", log),
                None => Error::new("comfyMissingValue")
                    .with("node", class)
                    .with("input", input)
                    .with("value", value)
                    .with("log", log),
            };
        }
        if first.is_none() {
            first = Some((class, problem));
        }
    }
    if let Some((class, problem)) = first {
        let details = text_of(problem, "details");
        let message = if details.is_empty() {
            text_of(problem, "message").to_owned()
        } else {
            format!("{}: {details}", text_of(problem, "message"))
        };
        return Error::new("comfyNode")
            .with("node", class)
            .with("message", first_line(&message))
            .with("log", log);
    }
    let error = &answer["error"];
    if text_of(error, "type") == "missing_node_type" {
        let class = text_of(&error["extra_info"], "class_type");
        if !class.is_empty() {
            return Error::new("comfyMissingNode")
                .with("node", class)
                .with("log", log);
        }
    }
    // Older servers answer `{"error": "text"}`.
    let message = match error {
        Value::String(text) => text.clone(),
        other => text_of(other, "message").to_owned(),
    };
    Error::new("comfyRefused")
        .with("message", first_line(&message))
        .with("log", log)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_failed_node_is_named_with_the_first_line_of_what_it_said() {
        let messages = json!([
            ["execution_start", { "prompt_id": "a" }],
            ["execution_error", {
                "prompt_id": "a",
                "node_id": "5",
                "node_type": "KSampler",
                "exception_type": "RuntimeError",
                "exception_message": "\nCUDA out of memory. Tried to allocate 2.00 GiB\nmore text",
                "traceback": ["  File \"a.py\", line 1\n", "    raise RuntimeError\n"],
            }],
        ]);
        let error = execution(&messages);
        assert_eq!(error.code, "comfyNode");
        assert_eq!(error.params["node"], "KSampler");
        assert_eq!(
            error.params["message"],
            "CUDA out of memory. Tried to allocate 2.00 GiB"
        );
        let log = &error.params["log"];
        assert!(log.starts_with("KSampler (node 5): RuntimeError"));
        assert!(log.contains("more text") && log.contains("raise RuntimeError"));
    }

    #[test]
    fn a_checkpoint_without_a_text_encoder_has_its_own_error() {
        let messages = json!([["execution_error", {
            "node_id": "2",
            "node_type": "CLIPTextEncode",
            "exception_type": "RuntimeError",
            "exception_message": "ERROR: clip input is invalid: None\n\nIf the clip is from a checkpoint loader node your checkpoint does not contain a valid clip or text encoder model.",
            "traceback": [],
        }]]);
        let error = execution(&messages);
        assert_eq!(error.code, "comfyNoClip");
        assert_eq!(error.params["node"], "CLIPTextEncode");
        assert!(error.params["log"].contains("clip input is invalid"));
        assert!(!error.params.contains_key("message"));
    }

    #[test]
    fn a_run_without_an_error_record_keeps_its_log() {
        let stopped = execution(&json!([["execution_start", {}]]));
        assert_eq!(stopped.code, "comfyStopped");
        assert!(stopped.params["log"].contains("execution_start"));
        let interrupted = execution(&json!([["execution_interrupted", { "node_id": "5" }]]));
        assert!(interrupted.is_cancelled());
    }

    #[test]
    fn a_refused_graph_names_the_missing_file_and_its_folder() {
        let body = json!({
            "error": { "type": "prompt_outputs_failed_validation", "message": "Prompt outputs failed validation" },
            "node_errors": { "30": {
                "class_type": "CLIPLoader",
                "dependent_outputs": ["7"],
                "errors": [{
                    "type": "value_not_in_list",
                    "message": "Value not in list",
                    "details": "clip_name: 'qwen.safetensors' not in []",
                    "extra_info": { "input_name": "clip_name", "received_value": "qwen.safetensors" },
                }],
            } },
        });
        let error = refusal(400, body.to_string().as_bytes());
        assert_eq!(error.code, "comfyMissingFile");
        assert_eq!(error.params["node"], "CLIPLoader");
        assert_eq!(error.params["value"], "qwen.safetensors");
        assert_eq!(error.params["folder"], "models/text_encoders");
        assert_eq!(error.params["kind"], "clips");
        assert!(error.params["log"].contains("Value not in list"));
    }

    #[test]
    fn a_value_that_is_not_a_file_is_named_with_its_input() {
        let body = json!({
            "error": { "type": "prompt_outputs_failed_validation", "message": "failed" },
            "node_errors": { "5": {
                "class_type": "KSampler",
                "errors": [{
                    "type": "value_not_in_list",
                    "message": "Value not in list",
                    "extra_info": { "input_name": "sampler_name", "received_value": "dpm_fast_x" },
                }],
            } },
        });
        let error = refusal(400, body.to_string().as_bytes());
        assert_eq!(error.code, "comfyMissingValue");
        assert_eq!(error.params["input"], "sampler_name");
        assert_eq!(error.params["value"], "dpm_fast_x");
    }

    #[test]
    fn other_refusals_keep_the_words_of_the_server() {
        let body = json!({
            "error": { "type": "x", "message": "bad" },
            "node_errors": { "4": {
                "class_type": "EmptyLatentImage",
                "errors": [{
                    "type": "value_bigger_than_max",
                    "message": "Value 99999 bigger than max of 16384",
                    "details": "width",
                    "extra_info": { "input_name": "width" },
                }],
            } },
        });
        let error = refusal(400, body.to_string().as_bytes());
        assert_eq!(error.code, "comfyNode");
        assert_eq!(error.params["node"], "EmptyLatentImage");
        assert_eq!(
            error.params["message"],
            "Value 99999 bigger than max of 16384: width"
        );

        let missing = json!({
            "error": {
                "type": "missing_node_type",
                "message": "Node 'IPAdapter' not found.",
                "extra_info": { "node_id": "12", "class_type": "IPAdapter" },
            },
            "node_errors": {},
        });
        let error = refusal(400, missing.to_string().as_bytes());
        assert_eq!(error.code, "comfyMissingNode");
        assert_eq!(error.params["node"], "IPAdapter");

        let plain = refusal(400, br#"{"error":"no prompt","node_errors":[]}"#);
        assert_eq!(plain.code, "comfyRefused");
        assert_eq!(plain.params["message"], "no prompt");

        let html = refusal(502, b"<html>Bad Gateway</html>");
        assert_eq!(html.code, "httpStatus");
        assert_eq!(html.params["status"], "502");
    }

    #[test]
    fn loader_inputs_know_their_folders() {
        assert_eq!(
            file_slot("CheckpointLoaderSimple", "ckpt_name").map(|slot| slot.folder),
            Some("checkpoints")
        );
        assert_eq!(
            file_slot("UNETLoader", "unet_name").and_then(|slot| slot.kind),
            Some(ModelKind::Diffusion)
        );
        assert_eq!(
            file_slot("CLIPVisionLoader", "clip_name").map(|slot| slot.folder),
            Some("clip_vision")
        );
        assert_eq!(
            file_slot("DualCLIPLoader", "clip_name2").map(|slot| slot.folder),
            Some("text_encoders")
        );
        assert!(file_slot("KSampler", "sampler_name").is_none());
        assert!(file_slot("CLIPLoader", "type").is_none());
    }
}
