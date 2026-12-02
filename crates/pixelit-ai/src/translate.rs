//! Translation of a prompt into English with the local M2M100 model.
//!
//! The encoder and the decoder are the quantized ONNX files from
//! `Xenova/m2m100_418M`. The source language token is put in front of the
//! text, and the decoder is started on the English token. Greedy decoding is
//! enough for a short prompt.

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::str::FromStr;

use pixelit_core::{Error, Result};
use serde_json::Value;
use tokenizers::Tokenizer;

use crate::worker::{ModelInfo, Tensor, Worker};

/// End of a sentence. The decoder is started on this token.
const EOS: i64 = 2;
/// The pad token is never emitted.
const PAD: i64 = 1;
/// `__en__`: every translation is into English.
const ENGLISH: i64 = 128_022;
const RUSSIAN: i64 = 128_077;
const JAPANESE: i64 = 128_046;
const KOREAN: i64 = 128_052;
const CHINESE: i64 = 128_102;
const POLISH: i64 = 128_073;
const TURKISH: i64 = 128_093;
const GERMAN: i64 = 128_020;
const SPANISH: i64 = 128_023;
const PORTUGUESE: i64 = 128_075;
const FRENCH: i64 = 128_028;
const UKRAINIAN: i64 = 128_094;
const MAX_SOURCE: usize = 192;
const MAX_NEW: usize = 96;

/// Text that is already written with Latin letters, so it is left as it is.
pub fn plain_english(text: &str) -> bool {
    let mut letter = false;
    for ch in text.chars() {
        if !ch.is_ascii() {
            return false;
        }
        if ch.is_ascii_alphabetic() {
            letter = true;
        }
    }
    letter
}

/// The M2M100 source-language token for a text.
pub fn source_token(text: &str) -> i64 {
    let mut cyrillic = false;
    let mut ukrainian = false;
    let mut kana = false;
    let mut hangul = false;
    let mut cjk = false;
    let mut polish = false;
    let mut german = false;
    let mut turkish = false;
    let mut spanish = false;
    let mut portuguese = false;
    let mut french = false;
    for ch in text.chars() {
        match ch {
            'і' | 'ї' | 'є' | 'ґ' | 'І' | 'Ї' | 'Є' | 'Ґ' => ukrainian = true,
            '\u{0400}'..='\u{04FF}' => cyrillic = true,
            '\u{3040}'..='\u{30FF}' => kana = true,
            '\u{AC00}'..='\u{D7AF}' => hangul = true,
            '\u{4E00}'..='\u{9FFF}' => cjk = true,
            'ą' | 'ć' | 'ę' | 'ł' | 'ń' | 'ś' | 'ź' | 'ż' | 'Ą' | 'Ć' | 'Ę' | 'Ł' | 'Ń' | 'Ś'
            | 'Ź' | 'Ż' => polish = true,
            'ß' | 'ä' | 'ö' | 'ü' | 'Ä' | 'Ö' | 'Ü' => german = true,
            'ğ' | 'Ğ' | 'ı' | 'İ' | 'ş' | 'Ş' => turkish = true,
            'ñ' | 'Ñ' | '¿' | '¡' => spanish = true,
            'ã' | 'õ' | 'Ã' | 'Õ' => portuguese = true,
            'à' | 'â' | 'ç' | 'è' | 'é' | 'ê' | 'ë' | 'î' | 'ï' | 'ô' | 'ù' | 'û' | 'œ' | 'À'
            | 'Â' | 'Ç' | 'È' | 'É' | 'Ê' | 'Ë' | 'Î' | 'Ï' | 'Ô' | 'Ù' | 'Û' => {
                french = true;
            }
            _ => {}
        }
    }
    if ukrainian {
        UKRAINIAN
    } else if cyrillic {
        RUSSIAN
    } else if kana {
        JAPANESE
    } else if hangul {
        KOREAN
    } else if cjk {
        CHINESE
    } else if polish {
        POLISH
    } else if turkish {
        TURKISH
    } else if german {
        GERMAN
    } else if spanish {
        SPANISH
    } else if portuguese {
        PORTUGUESE
    } else if french {
        FRENCH
    } else {
        ENGLISH
    }
}

/// Runs the installed model and returns the English text.
pub fn run(
    worker: &mut Worker,
    encoder_id: &str,
    encoder: &ModelInfo,
    decoder_id: &str,
    decoder: &ModelInfo,
    tokenizer_path: &Path,
    text: &str,
) -> Result<String> {
    let tokenizer = load_tokenizer(tokenizer_path)?;
    // The file's own template would mark every source as English.
    let encoding = tokenizer.encode(text.trim(), false).map_err(model_error)?;
    let mut ids = Vec::with_capacity(encoding.get_ids().len() + 2);
    ids.push(source_token(text));
    for id in encoding.get_ids() {
        if ids.len() + 1 >= MAX_SOURCE {
            break;
        }
        ids.push(i64::from(*id));
    }
    ids.push(EOS);
    let source = ids.len();
    let mask = vec![1_i64; source];
    let encoded = worker.run(
        encoder_id,
        &bind(
            encoder,
            &[
                (
                    "input_ids",
                    Tensor::integers("input_ids", &[1, source], &ids),
                ),
                (
                    "attention_mask",
                    Tensor::integers("attention_mask", &[1, source], &mask),
                ),
            ],
        )?,
    )?;
    let states = encoded
        .iter()
        .find(|tensor| tensor.name == "last_hidden_state")
        .or_else(|| encoded.first())
        .ok_or_else(|| Error::new("aiModelFailed").detail("the encoder returned nothing"))?;
    if states.data.is_empty() || states.data.len() % source != 0 {
        return Err(Error::new("aiModelFailed").detail("the encoder returned an unexpected size"));
    }
    let hidden = states.data.len() / source;
    let states = Tensor::new(
        "encoder_hidden_states",
        &[1, source, hidden],
        states.data.clone(),
    );
    let attention = Tensor::integers("encoder_attention_mask", &[1, source], &mask);

    // The first decoder token is the end mark, and the second is English,
    // which is the language the model is told to write.
    let mut tokens = vec![EOS, ENGLISH];
    let mut produced = Vec::new();
    for _ in 0..MAX_NEW {
        let step = tokens.len();
        let outputs = worker.run(
            decoder_id,
            &bind(
                decoder,
                &[
                    (
                        "input_ids",
                        Tensor::integers("input_ids", &[1, step], &tokens),
                    ),
                    ("encoder_hidden_states", states.clone()),
                    ("encoder_attention_mask", attention.clone()),
                ],
            )?,
        )?;
        let logits = outputs
            .iter()
            .find(|tensor| tensor.name == "logits")
            .or_else(|| outputs.first())
            .ok_or_else(|| Error::new("aiModelFailed").detail("the decoder returned nothing"))?;
        let next = argmax_last(logits)?;
        if next == EOS {
            break;
        }
        tokens.push(next);
        produced.push(next as u32);
    }
    if produced.is_empty() {
        return Ok(text.to_owned());
    }
    let english = tokenizer
        .decode(&produced, true)
        .map_err(model_error)?
        .trim()
        .to_owned();
    if english.is_empty() {
        Ok(text.to_owned())
    } else {
        Ok(english)
    }
}

/// The inputs a model lists, taken from the tensors this step prepared.
fn bind(info: &ModelInfo, made: &[(&str, Tensor)]) -> Result<Vec<Tensor>> {
    let mut inputs = Vec::with_capacity(info.inputs.len());
    for port in &info.inputs {
        let wanted = match port.name.as_str() {
            "decoder_input_ids" => "input_ids",
            "encoder_outputs" => "encoder_hidden_states",
            other => other,
        };
        let Some(tensor) = made.iter().find(|(name, _)| *name == wanted) else {
            return Err(Error::new("aiModelFailed").detail(format!(
                "the translation model has an unknown input: {}",
                port.name
            )));
        };
        let mut tensor = tensor.1.clone();
        tensor.name.clone_from(&port.name);
        inputs.push(tensor);
    }
    if inputs.is_empty() {
        return Err(Error::new("aiModelFailed").detail("the translation model has no inputs"));
    }
    Ok(inputs)
}

/// The most likely token at the last position, never the pad token.
fn argmax_last(logits: &Tensor) -> Result<i64> {
    let seq = logits.side(1).max(1);
    let vocab = logits.side(2);
    if vocab == 0 {
        return Err(Error::new("aiModelFailed").detail("the decoder returned no vocabulary"));
    }
    let start = (seq - 1) * vocab;
    let Some(row) = logits.data.get(start..start + vocab) else {
        return Err(Error::new("aiModelFailed").detail("the decoder returned too little data"));
    };
    let mut best = 0_usize;
    let mut score = f32::NEG_INFINITY;
    for (index, value) in row.iter().enumerate() {
        if index as i64 == PAD {
            continue;
        }
        if *value > score {
            score = *value;
            best = index;
        }
    }
    Ok(best as i64)
}

fn model_error(error: impl std::fmt::Display) -> Error {
    Error::new("aiModelFailed").detail(error.to_string())
}

/// Loads the tokenizer. The published M2M100 file lists merges whose pieces
/// are not in its vocabulary, and the tokenizer refuses the whole file.
/// Those merges are dropped once and the repaired file is kept beside it.
fn load_tokenizer(path: &Path) -> Result<Tokenizer> {
    let repaired = path.with_file_name("tokenizer.repaired.json");
    if let Ok(tokenizer) = Tokenizer::from_file(&repaired) {
        return Ok(tokenizer);
    }
    match Tokenizer::from_file(path) {
        Ok(tokenizer) => Ok(tokenizer),
        Err(error) if error.to_string().contains("out of vocabulary") => {
            let text = fs::read_to_string(path).map_err(model_error)?;
            let fixed = repair_merges(&text).map_err(model_error)?;
            let _ = fs::write(&repaired, &fixed);
            Tokenizer::from_str(&fixed).map_err(model_error)
        }
        Err(error) => Err(model_error(error)),
    }
}

/// Drops BPE merges that name a token the vocabulary does not have.
fn repair_merges(text: &str) -> std::result::Result<String, String> {
    let mut value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let model = value
        .get_mut("model")
        .ok_or_else(|| String::from("the tokenizer has no model"))?;
    let prefix = model
        .get("continuing_subword_prefix")
        .and_then(Value::as_str)
        .unwrap_or("")
        .len();
    let vocab: HashSet<String> = model
        .get("vocab")
        .and_then(Value::as_object)
        .ok_or_else(|| String::from("the tokenizer has no vocabulary"))?
        .keys()
        .cloned()
        .collect();
    let merges = model
        .get_mut("merges")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| String::from("the tokenizer has no merges"))?;
    merges.retain(|merge| merge_fits(merge, &vocab, prefix));
    serde_json::to_string(&value).map_err(|error| error.to_string())
}

/// Whether both pieces and their joined form are in the vocabulary.
fn merge_fits(merge: &Value, vocab: &HashSet<String>, prefix: usize) -> bool {
    let pair = match merge {
        Value::String(line) => {
            let mut parts = line.split(' ');
            match (parts.next(), parts.next(), parts.next()) {
                (Some(left), Some(right), None) => (left.to_owned(), right.to_owned()),
                _ => return false,
            }
        }
        Value::Array(pair) if pair.len() == 2 => match (pair[0].as_str(), pair[1].as_str()) {
            (Some(left), Some(right)) => (left.to_owned(), right.to_owned()),
            _ => return false,
        },
        _ => return false,
    };
    if !vocab.contains(&pair.0) || !vocab.contains(&pair.1) {
        return false;
    }
    let rest = pair.1.get(prefix..).unwrap_or("");
    vocab.contains(&format!("{}{rest}", pair.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin_text_is_left_alone() {
        assert!(plain_english("a red bicycle, studio light"));
        assert!(!plain_english("красный велосипед"));
        assert!(!plain_english("café"));
        assert!(!plain_english("123"));
        assert_eq!(source_token("ночной город"), RUSSIAN);
        assert_eq!(source_token("нічне місто"), UKRAINIAN);
        assert_eq!(source_token("夜の街"), JAPANESE);
        assert_eq!(source_token("夜景"), CHINESE);
        assert_eq!(source_token("a red bicycle"), ENGLISH);
    }

    #[test]
    fn a_merge_outside_the_vocabulary_is_dropped() {
        let broken = r#"{
            "model": {
                "type": "BPE",
                "vocab": { "a": 0, "b": 1, "ab": 2 },
                "merges": ["a b", "z z"]
            }
        }"#;
        let fixed = repair_merges(broken).unwrap();
        let value: Value = serde_json::from_str(&fixed).unwrap();
        let merges = value["model"]["merges"].as_array().unwrap();
        assert_eq!(merges.len(), 1);
        assert_eq!(merges[0], "a b");
        let tokenizer = Tokenizer::from_str(&fixed).unwrap();
        let encoded = tokenizer.encode("ab", false).unwrap();
        assert_eq!(encoded.get_ids(), &[2]);
    }
}
