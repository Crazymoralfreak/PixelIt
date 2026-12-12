//! Kits: the model files one kind of work needs, with what runs them: the
//! templates of ComfyUI or a recipe of the built-in video engine.
//!
//! A kit is installed with one button. The files of a ComfyUI kit go into
//! the shared model folders, each into the folder of its kind, and its
//! templates go into the library. The files of an engine kit go into the
//! folder of PixelIt, unless a shared folder of their kind has them. When
//! the user chose a folder for kits, the files of every kit go there, into
//! folders named as ComfyUI names them, and those folders join the library,
//! so ComfyUI and the engine read them without more setup. A file
//! that is already there is left alone. A repository that asks for consent
//! refuses the download until its terms are accepted on its page; the error
//! then names that page.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use pixelit_core::{CancelToken, Error, Result};
use pixelit_engine::Paths;

use crate::apps::{comfy_folder, comfy_folder_name, release_is_newer};
use crate::config::{native_path, AppKind, LocalApps, ModelKind};
use crate::net::Net;
use crate::secrets;
use crate::templates::{self, Blueprint, Detour, Role, Slot};
use crate::video::engine::{self, Input, Recipe};

/// The host whose key opens a repository that asks for consent.
pub const KEY_HOST: &str = "huggingface.co";

/// One file of a kit.
struct File {
    kind: ModelKind,
    name: &'static str,
    url: &'static str,
    bytes: u64,
    sha256: &'static str,
}

/// What runs the files of a kit.
enum Runner {
    /// Templates of ComfyUI, with the oldest ComfyUI that has their nodes.
    Comfy {
        needs: &'static str,
        templates: fn() -> Vec<Blueprint<'static>>,
    },
    /// A recipe of the built-in video engine.
    Engine(&'static Recipe),
}

struct Kit {
    id: &'static str,
    name: &'static str,
    /// The page of the models, where the terms are accepted.
    page: &'static str,
    /// The licence of the weights; empty when the page says it all.
    licence: &'static str,
    /// The name of that licence, for a kit that tells it on its card.
    terms: &'static str,
    /// Whether the repository asks for consent before a download.
    gated: bool,
    /// Video memory the kit is comfortable with, in gigabytes; zero when
    /// it is not told.
    memory_gb: u32,
    runner: Runner,
    files: &'static [File],
}

impl Kit {
    fn templates(&self) -> Vec<Blueprint<'static>> {
        match self.runner {
            Runner::Comfy { templates, .. } => templates(),
            Runner::Engine(_) => Vec::new(),
        }
    }

    /// The oldest ComfyUI the kit runs on; empty for a kit of the engine.
    const fn needs(&self) -> &'static str {
        match self.runner {
            Runner::Comfy { needs, .. } => needs,
            Runner::Engine(_) => "",
        }
    }

    const fn recipe(&self) -> Option<&'static Recipe> {
        match self.runner {
            Runner::Comfy { .. } => None,
            Runner::Engine(recipe) => Some(recipe),
        }
    }
}

const IDEOGRAM_REPO: &str = "https://huggingface.co/ideogram-ai/Ideogram-4.6-dev-Comfy";

const IDEOGRAM: Kit = Kit {
    id: "ideogram46",
    name: "Ideogram 4.6",
    page: IDEOGRAM_REPO,
    licence: "https://huggingface.co/ideogram-ai/Ideogram-4.6-dev-Comfy/blob/main/model_licenses/LICENSE-IDEOGRAM-4-6-NON-COMMERCIAL",
    terms: "",
    gated: true,
    memory_gb: 0,
    runner: Runner::Comfy {
        needs: "0.48.0",
        templates: ideogram_templates,
    },
    files: &[
        File {
            kind: ModelKind::Diffusion,
            name: "ideogram_4.6_int8_convrot.safetensors",
            url: "https://huggingface.co/ideogram-ai/Ideogram-4.6-dev-Comfy/resolve/main/diffusion_models/ideogram_4.6_int8_convrot.safetensors",
            bytes: 9_588_217_306,
            sha256: "065b12b2ccd96cf7a79a89d8bb8bd932e7fd756b24ed249c980d1a712042d5af",
        },
        File {
            kind: ModelKind::Clips,
            name: "qwen3vl_8b_int8_convrot.safetensors",
            url: "https://huggingface.co/ideogram-ai/Ideogram-4.6-dev-Comfy/resolve/main/text_encoders/qwen3vl_8b_int8_convrot.safetensors",
            bytes: 9_350_798_360,
            sha256: "8bfd0f6e12abf2d2d697ecc888e5e90b0d6741d6708f05799f53afa560452e8f",
        },
        File {
            kind: ModelKind::Loras,
            name: "qwen3vl_8b_ideogram_4.6_magic_prompt_lora_bf16.safetensors",
            url: "https://huggingface.co/ideogram-ai/Ideogram-4.6-dev-Comfy/resolve/main/loras/qwen3vl_8b_ideogram_4.6_magic_prompt_lora_bf16.safetensors",
            bytes: 840_052_936,
            sha256: "6619532aa6cd3ee869a5efeb7f808b35fbdf48c0e96e52bcba24fdcedf2670c0",
        },
        File {
            kind: ModelKind::Vaes,
            name: "flux2-vae.safetensors",
            url: "https://huggingface.co/ideogram-ai/Ideogram-4.6-dev-Comfy/resolve/main/vae/flux2-vae.safetensors",
            bytes: 336_211_292,
            sha256: "868fe7b343cc8f3a19dbcfcafbc3d5f888802be3f89bd81b65b3621a066ce8f3",
        },
    ],
};

/// The ComfyUI kit that brings templates for a clip from a text and from a
/// picture.
pub const VIDEO_KIT: &str = "wan22";

const WAN: Kit = Kit {
    id: VIDEO_KIT,
    name: "Wan 2.2 (5B)",
    page: "https://huggingface.co/Comfy-Org/Wan_2.2_ComfyUI_Repackaged",
    licence: "",
    terms: "",
    gated: false,
    memory_gb: 0,
    runner: Runner::Comfy {
        needs: "0.3.46",
        templates: wan_templates,
    },
    files: &[
        File {
            kind: ModelKind::Diffusion,
            name: "wan2.2_ti2v_5B_fp16.safetensors",
            url: "https://huggingface.co/Comfy-Org/Wan_2.2_ComfyUI_Repackaged/resolve/main/split_files/diffusion_models/wan2.2_ti2v_5B_fp16.safetensors",
            bytes: 9_999_658_848,
            sha256: "456f901338bd9eadbded3828b819109a9b68e8a525ca5cf8d0049a69fcfeca1e",
        },
        File {
            kind: ModelKind::Clips,
            name: "umt5_xxl_fp8_e4m3fn_scaled.safetensors",
            url: "https://huggingface.co/Comfy-Org/Wan_2.2_ComfyUI_Repackaged/resolve/main/split_files/text_encoders/umt5_xxl_fp8_e4m3fn_scaled.safetensors",
            bytes: 6_735_906_897,
            sha256: "c3355d30191f1f066b26d93fba017ae9809dce6c627dda5f6a66eaa651204f68",
        },
        WAN_VAE,
    ],
};

/// The picture decoder of Wan 2.2, which both kits of the model read.
const WAN_VAE: File = File {
    kind: ModelKind::Vaes,
    name: "wan2.2_vae.safetensors",
    url: "https://huggingface.co/Comfy-Org/Wan_2.2_ComfyUI_Repackaged/resolve/main/split_files/vae/wan2.2_vae.safetensors",
    bytes: 1_409_400_960,
    sha256: "e40321bd36b9709991dae2530eb4ac303dd168276980d3e9bc4b6e2b75fed156",
};

const WAN_ENGINE: Kit = Kit {
    id: engine::WAN.id,
    name: engine::WAN.name,
    page: "https://huggingface.co/QuantStack/Wan2.2-TI2V-5B-GGUF",
    licence: "https://www.apache.org/licenses/LICENSE-2.0",
    terms: "Apache 2.0",
    gated: false,
    memory_gb: 8,
    runner: Runner::Engine(&engine::WAN),
    files: &[
        File {
            kind: ModelKind::Diffusion,
            name: "Wan2.2-TI2V-5B-Q5_K_M.gguf",
            url: "https://huggingface.co/QuantStack/Wan2.2-TI2V-5B-GGUF/resolve/main/Wan2.2-TI2V-5B-Q5_K_M.gguf",
            bytes: 3_810_603_360,
            sha256: "4424633a876511b9be58a41119f7c9d762ea92b3cb74649cdb43cac850e42dba",
        },
        File {
            kind: ModelKind::Clips,
            name: "umt5-xxl-encoder-Q5_K_M.gguf",
            url: "https://huggingface.co/city96/umt5-xxl-encoder-gguf/resolve/main/umt5-xxl-encoder-Q5_K_M.gguf",
            bytes: 4_145_878_880,
            sha256: "eaea358bb438c5d211721a4feecc162000e3636e9cb96f51e216f1f44ebd12ce",
        },
        WAN_VAE,
    ],
};

const LTX_REPO: &str = "https://huggingface.co/unsloth/LTX-2.3-GGUF";

const LTX_ENGINE: Kit = Kit {
    id: engine::LTX.id,
    name: engine::LTX.name,
    page: LTX_REPO,
    licence: "https://github.com/Lightricks/LTX-2/blob/main/LICENSE",
    terms: "LTX-2 Community License",
    gated: false,
    memory_gb: 12,
    runner: Runner::Engine(&engine::LTX),
    files: &[
        File {
            kind: ModelKind::Diffusion,
            name: "ltx-2.3-22b-distilled-1.1-Q4_K_M.gguf",
            url: "https://huggingface.co/unsloth/LTX-2.3-GGUF/resolve/main/distilled-1.1/ltx-2.3-22b-distilled-1.1-Q4_K_M.gguf",
            bytes: 14_194_441_248,
            sha256: "5d09efdc0b8ec2054c44a05366cd7c6634ffa333b379b1f8baf018a78974b73d",
        },
        File {
            kind: ModelKind::Clips,
            name: "gemma-3-12b-it-qat-UD-Q4_K_XL.gguf",
            url: "https://huggingface.co/unsloth/gemma-3-12b-it-qat-GGUF/resolve/main/gemma-3-12b-it-qat-UD-Q4_K_XL.gguf",
            bytes: 7_432_229_248,
            sha256: "da98f81c86916ed1c76b3eeda56b25cb7b8352b01093e2edb8028110fe2cb53b",
        },
        File {
            kind: ModelKind::Clips,
            name: "ltx-2.3-22b-distilled_embeddings_connectors.safetensors",
            url: "https://huggingface.co/unsloth/LTX-2.3-GGUF/resolve/main/text_encoders/ltx-2.3-22b-distilled_embeddings_connectors.safetensors",
            bytes: 2_312_144_712,
            sha256: "c61cbb396e2a8175d8b2da51f0fdac885a4ccd22c9f64dafa5aa2c455dc8a507",
        },
        File {
            kind: ModelKind::Vaes,
            name: "ltx-2.3-22b-distilled_video_vae.safetensors",
            url: "https://huggingface.co/unsloth/LTX-2.3-GGUF/resolve/main/vae/ltx-2.3-22b-distilled_video_vae.safetensors",
            bytes: 1_452_256_522,
            sha256: "e68d6d8f8a42942ac9b862cc315beb3bc30805a8876c7ad63ba5bf7a2b8e168a",
        },
        File {
            kind: ModelKind::Vaes,
            name: "ltx-2.3-22b-distilled_audio_vae.safetensors",
            url: "https://huggingface.co/unsloth/LTX-2.3-GGUF/resolve/main/vae/ltx-2.3-22b-distilled_audio_vae.safetensors",
            bytes: 364_853_140,
            sha256: "3cd6a6eb8cb28f5ecc12f1f3126952b2a3d2b0b42ad3270e63cefafafe0d9b57",
        },
    ],
};

const H3_ENGINE: Kit = Kit {
    id: engine::H3.id,
    name: engine::H3.name,
    page: "https://huggingface.co/leejet/MiniMax-H3-GGUF",
    licence: "https://huggingface.co/MiniMaxAI/MiniMax-H3/blob/main/LICENSE",
    terms: "MiniMax H3 Community License",
    gated: false,
    memory_gb: 24,
    runner: Runner::Engine(&engine::H3),
    files: &[
        File {
            kind: ModelKind::Diffusion,
            name: "minimax_h3_fl2va_pruned-Q4_K_M.gguf",
            url: "https://huggingface.co/leejet/MiniMax-H3-GGUF/resolve/main/minimax_h3_fl2va_pruned-Q4_K_M.gguf",
            bytes: 11_420_663_904,
            sha256: "dd948e08ad0ba3c71bd42f368e283dd82e790f5122a63b276e22a3e0283d0c10",
        },
        File {
            kind: ModelKind::Clips,
            name: "qwen3vl_32b_minimax_h3-Q4_K_M.gguf",
            url: "https://huggingface.co/leejet/MiniMax-H3-GGUF/resolve/main/qwen3vl_32b_minimax_h3-Q4_K_M.gguf",
            bytes: 18_218_065_024,
            sha256: "11e6efe70a57ce7f4838c47bdbd1a1c4b8ce10e2b7747f1b065990b70f4b05fc",
        },
        File {
            kind: ModelKind::Vaes,
            name: "minimax_h3_video_vae_fp16.safetensors",
            url: "https://huggingface.co/Comfy-Org/MiniMax-H3/resolve/main/vae/minimax_h3_video_vae_fp16.safetensors",
            bytes: 5_207_808_496,
            sha256: "7c1f131492e7eddacaac9069a61b81bdd39de5cc96561e677c5eab1cdce5e522",
        },
        File {
            kind: ModelKind::Vaes,
            name: "minimax_h3_audio_vae_fp32.safetensors",
            url: "https://huggingface.co/Comfy-Org/MiniMax-H3/resolve/main/vae/minimax_h3_audio_vae_fp32.safetensors",
            bytes: 605_254_808,
            sha256: "8e505d95dd1561d47abd43d4238fd40d9bb1ae9e147ed0a4cba778d76ae4db48",
        },
    ],
};

/// The templates that make a clip better, by what they do to it.
pub const ENHANCE_SHARP: &str = "enhance-sharp";
pub const ENHANCE_SMOOTH: &str = "enhance-smooth";
pub const ENHANCE_BOTH: &str = "enhance-both";

/// The kit those templates come with.
pub const ENHANCE_KIT: &str = "video-enhance";

const SEEDVR_REPO: &str = "https://huggingface.co/Comfy-Org/SeedVR2";

/// SeedVR2 makes a clip sharper with the frames kept alike, RIFE draws the
/// frames between frames. Both have their nodes in ComfyUI itself.
const ENHANCE: Kit = Kit {
    id: ENHANCE_KIT,
    name: "Video Enhance (SeedVR2 3B, RIFE 4.26)",
    page: SEEDVR_REPO,
    licence: "https://www.apache.org/licenses/LICENSE-2.0",
    terms: "Apache 2.0 (SeedVR2), MIT (RIFE)",
    gated: false,
    memory_gb: 0,
    runner: Runner::Comfy {
        needs: "0.28.0",
        templates: enhance_templates,
    },
    files: &[
        File {
            kind: ModelKind::Diffusion,
            name: "seedvr2_3b_fp8_e4m3fn.safetensors",
            url: "https://huggingface.co/Comfy-Org/SeedVR2/resolve/main/diffusion_models/seedvr2_3b_fp8_e4m3fn.safetensors",
            bytes: 3_392_794_232,
            sha256: "a0226eaa2c3e6f47ae5ce83225120f16479da890ced1a3bc32b1a14619787914",
        },
        File {
            kind: ModelKind::Vaes,
            name: "seedvr2_ema_vae_fp16.safetensors",
            url: "https://huggingface.co/Comfy-Org/SeedVR2/resolve/main/vae/seedvr2_ema_vae_fp16.safetensors",
            bytes: 501_324_814,
            sha256: "20678548f420d98d26f11442d3528f8b8c94e57ee046ef93dbb7633da8612ca1",
        },
        File {
            kind: ModelKind::Interpolation,
            name: "rife_v4.26.safetensors",
            url: "https://huggingface.co/Comfy-Org/frame_interpolation/resolve/main/frame_interpolation/rife_v4.26.safetensors",
            bytes: 22_674_688,
            sha256: "151874592c877740e5db11522f4514df569eeafb0a0fcb2696f16e9e8d317c94",
        },
    ],
};

/// Every kit: those of the engine first, the lightest of them at the head.
const KITS: [&Kit; 6] = [
    &WAN_ENGINE,
    &LTX_ENGINE,
    &H3_ENGINE,
    &IDEOGRAM,
    &WAN,
    &ENHANCE,
];

/// The recipes of the engine, in the order of their kits.
pub(crate) fn recipes() -> impl Iterator<Item = &'static Recipe> {
    KITS.iter().filter_map(|kit| kit.recipe())
}

/// The files of a recipe, each with the parameter it goes to; `None` when
/// one of them is not in place.
pub(crate) fn recipe_files(
    paths: &Paths,
    apps: &LocalApps,
    recipe: &Recipe,
) -> Option<Vec<(Input, PathBuf)>> {
    let kit = KITS.iter().find(|kit| kit.id == recipe.id)?;
    recipe
        .inputs
        .iter()
        .map(|(input, name)| {
            let file = kit.files.iter().find(|file| file.name == *name)?;
            Some((*input, placed(paths, apps, kit, file)?))
        })
        .collect()
}

/// The templates a kit brings, for the tests of what runs them.
#[cfg(test)]
pub(crate) fn templates_of(id: &str) -> Vec<Blueprint<'static>> {
    KITS.iter()
        .find(|kit| kit.id == id)
        .map_or_default(|kit| kit.templates())
}

/// The step both sides of a picture stand on in these models.
const GRID: u32 = 32;

fn slot(role: Role, node: &str, input: &str) -> Slot {
    Slot {
        role,
        node: node.to_owned(),
        input: input.to_owned(),
    }
}

/// The reference pictures of an Ideogram graph: four `LoadImage` nodes.
fn ideogram_references() -> impl Iterator<Item = Slot> {
    ["21", "22", "23", "24"]
        .into_iter()
        .map(|node| slot(Role::Reference, node, "image"))
}

fn ideogram_templates() -> Vec<Blueprint<'static>> {
    // The rewriter and the sampler both take the seed.
    let common = [
        slot(Role::Prompt, "7", "prompt"),
        slot(Role::Seed, "7", "seed"),
        slot(Role::Seed, "11", "noise_seed"),
        slot(Role::Steps, "15", "steps"),
    ];
    let mut create = common.to_vec();
    for node in ["17", "15", "7"] {
        create.push(slot(Role::Width, node, "width"));
        create.push(slot(Role::Height, node, "height"));
    }
    create.extend(ideogram_references());
    let mut edit = common.to_vec();
    edit.push(slot(Role::Image, "55", "image"));
    edit.extend(ideogram_references());
    vec![
        Blueprint {
            id: "ideogram46",
            name: "Ideogram 4.6",
            kit: IDEOGRAM.id,
            text: include_str!("kits/ideogram46_create.json"),
            slots: Some(create),
            grid: GRID,
            // Without a reference the text alone guides the sampler.
            detours: vec![Detour {
                node: String::from("12"),
                input: String::from("conditioning"),
                from: String::from("9"),
                output: 0,
            }],
        },
        Blueprint {
            id: "ideogram46-edit",
            name: "Ideogram 4.6 Edit",
            kit: IDEOGRAM.id,
            text: include_str!("kits/ideogram46_edit.json"),
            slots: Some(edit),
            grid: GRID,
            detours: Vec::new(),
        },
    ]
}

fn wan_templates() -> Vec<Blueprint<'static>> {
    let common = [
        slot(Role::Prompt, "6", "text"),
        slot(Role::Negative, "7", "text"),
        slot(Role::Width, "55", "width"),
        slot(Role::Height, "55", "height"),
        slot(Role::Length, "55", "length"),
        slot(Role::Seed, "3", "seed"),
        slot(Role::Steps, "3", "steps"),
        slot(Role::Cfg, "3", "cfg"),
        slot(Role::Fps, "57", "fps"),
    ];
    let mut image = common.to_vec();
    image.push(slot(Role::Image, "56", "image"));
    vec![
        Blueprint {
            id: "wan22-text",
            name: "Wan 2.2 Text to Video",
            kit: WAN.id,
            text: include_str!("kits/wan22_text.json"),
            slots: Some(common.to_vec()),
            grid: GRID,
            detours: Vec::new(),
        },
        Blueprint {
            id: "wan22-image",
            name: "Wan 2.2 Image to Video",
            kit: WAN.id,
            text: include_str!("kits/wan22_image.json"),
            slots: Some(image),
            grid: GRID,
            detours: Vec::new(),
        },
    ]
}

fn enhance_templates() -> Vec<Blueprint<'static>> {
    // The clip is the only field of the form; the seed keeps a run its own.
    let sharp = vec![
        slot(Role::Video, "1", "file"),
        slot(Role::Seed, "10", "seed"),
    ];
    let smooth = vec![slot(Role::Video, "1", "file")];
    vec![
        Blueprint {
            id: ENHANCE_SHARP,
            name: "SeedVR2 Sharpness x2",
            kit: ENHANCE.id,
            text: include_str!("kits/enhance_sharp.json"),
            slots: Some(sharp.clone()),
            grid: 0,
            detours: Vec::new(),
        },
        Blueprint {
            id: ENHANCE_SMOOTH,
            name: "RIFE Smoothness x2",
            kit: ENHANCE.id,
            text: include_str!("kits/enhance_smooth.json"),
            slots: Some(smooth),
            grid: 0,
            detours: Vec::new(),
        },
        Blueprint {
            id: ENHANCE_BOTH,
            name: "SeedVR2 Sharpness x2, RIFE Smoothness x2",
            kit: ENHANCE.id,
            text: include_str!("kits/enhance_both.json"),
            slots: Some(sharp),
            grid: 0,
            detours: Vec::new(),
        },
    ]
}

/// One file of a kit as the interface shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileState {
    pub name: String,
    pub kind: ModelKind,
    pub bytes: u64,
    /// Where the file lies; empty when it has not been downloaded.
    pub path: String,
}

/// A kit as the interface shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KitState {
    pub id: String,
    pub name: String,
    pub page: String,
    pub licence: String,
    /// The name of the licence, when the kit tells it.
    pub terms: String,
    pub gated: bool,
    /// Whether the built-in engine runs the kit; ComfyUI runs the others.
    pub engine: bool,
    /// Whether the clips of the kit come with sound.
    pub sound: bool,
    /// Video memory the kit is comfortable with, in gigabytes; zero when
    /// it is not told.
    pub memory_gb: u32,
    /// The oldest ComfyUI the templates run on.
    pub needs: String,
    /// Whether the installed ComfyUI is known to be older than that.
    pub outdated: bool,
    pub files: Vec<FileState>,
    /// The templates of the kit, by the name the library keeps them under.
    pub templates: Vec<String>,
    /// The folder the files lie in; while some are missing, the folder they
    /// are downloaded into. Empty when there is no place for them yet.
    pub folder: String,
    /// How much is left to download.
    pub missing_bytes: u64,
    /// Every file is in place and every template is in the library.
    pub ready: bool,
}

fn kit(id: &str) -> Result<&'static Kit> {
    KITS.iter()
        .find(|kit| kit.id == id)
        .copied()
        .ok_or_else(|| Error::new("badArguments").with("name", id))
}

/// The shared folders of a kind: the ones the library names, then the
/// folder inside ComfyUI, which it reads without being told.
fn folders(apps: &LocalApps, kind: ModelKind) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = apps
        .models
        .of(kind)
        .iter()
        .filter(|folder| !folder.trim().is_empty())
        .map(PathBuf::from)
        .collect();
    let home = apps.of(AppKind::Comfy).home.trim();
    if !home.is_empty() {
        if let Some(own) = comfy_folder(Path::new(home), kind) {
            if !found.contains(&own) {
                found.push(own);
            }
        }
    }
    found
}

/// The folder of a kind inside the folder the user chose for kits. It has
/// the name ComfyUI gives the kind, so the chosen folder reads like the
/// `models` folder of ComfyUI.
fn chosen(apps: &LocalApps, kind: ModelKind) -> Option<PathBuf> {
    let home = apps.kits_home.trim();
    let name = comfy_folder_name(kind);
    (!home.is_empty() && !name.is_empty()).then(|| Path::new(home).join(name))
}

/// The file in one of the folders of its kind, when it has its whole size.
/// A file of an engine kit may also lie in the folder of PixelIt.
fn placed(paths: &Paths, apps: &LocalApps, kit: &Kit, file: &File) -> Option<PathBuf> {
    let own = kit.recipe().map(|_| engine::folder(paths));
    folders(apps, file.kind)
        .into_iter()
        .chain(chosen(apps, file.kind))
        .chain(own)
        .map(|folder| folder.join(file.name))
        .find(|path| {
            fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == file.bytes)
        })
}

/// The folder a missing file of a kit is downloaded into: the one the user
/// chose for kits, else the folder of PixelIt for a kit of the engine and
/// the first shared folder of the kind for a kit of ComfyUI.
fn home_of(paths: &Paths, apps: &LocalApps, kit: &Kit, file: &File) -> Result<PathBuf> {
    if let Some(folder) = chosen(apps, file.kind) {
        return Ok(folder);
    }
    if kit.recipe().is_some() {
        return Ok(engine::folder(paths));
    }
    folders(apps, file.kind)
        .into_iter()
        .next()
        .ok_or_else(|| Error::new("noModelFolder"))
}

/// The folder all of these lie in, or the first of them when they share
/// none.
fn shared(folders: &[PathBuf]) -> Option<PathBuf> {
    let first = folders.first()?;
    let common = first
        .ancestors()
        .find(|parent| folders.iter().all(|folder| folder.starts_with(parent)))
        .filter(|parent| parent.parent().is_some());
    Some(common.map_or_else(|| first.clone(), Path::to_path_buf))
}

/// Where a kit lies: the folder its files are in, and while some of them
/// are missing, the folder they are downloaded into. `None` when there is
/// no place for them yet.
fn place(paths: &Paths, apps: &LocalApps, kit: &Kit) -> Option<PathBuf> {
    let missing: Vec<&File> = kit
        .files
        .iter()
        .filter(|file| placed(paths, apps, kit, file).is_none())
        .collect();
    if missing.is_empty() {
        let found: Vec<PathBuf> = kit
            .files
            .iter()
            .filter_map(|file| placed(paths, apps, kit, file))
            .filter_map(|path| path.parent().map(Path::to_path_buf))
            .collect();
        return shared(&found);
    }
    let home = apps.kits_home.trim();
    if !home.is_empty() {
        return Some(PathBuf::from(home));
    }
    let homes: Vec<PathBuf> = missing
        .into_iter()
        .map(|file| home_of(paths, apps, kit, file))
        .collect::<Result<_>>()
        .ok()?;
    shared(&homes)
}

/// The folders the missing files of a kit go to that the library does not
/// name yet. ComfyUI and the engine read a folder once the library has it.
pub fn unlisted(paths: &Paths, apps: &LocalApps, id: &str) -> Result<Vec<(ModelKind, PathBuf)>> {
    let kit = kit(id)?;
    let mut found: Vec<(ModelKind, PathBuf)> = Vec::new();
    for file in kit.files {
        if placed(paths, apps, kit, file).is_some() {
            continue;
        }
        let Some(folder) = chosen(apps, file.kind) else {
            continue;
        };
        let known = folders(apps, file.kind).contains(&folder);
        if !known && !found.iter().any(|(_, seen)| *seen == folder) {
            found.push((file.kind, folder));
        }
    }
    Ok(found)
}

/// Writes folders into the library, each at the end of the list of its kind.
pub fn enlist(apps: &mut LocalApps, folders: &[(ModelKind, PathBuf)]) {
    for (kind, folder) in folders {
        let text = native_path(folder);
        let list = apps.models.of_mut(*kind);
        if !list.contains(&text) {
            list.push(text);
        }
    }
}

fn state(paths: &Paths, apps: &LocalApps, kit: &Kit) -> KitState {
    let files: Vec<FileState> = kit
        .files
        .iter()
        .map(|file| FileState {
            name: file.name.to_owned(),
            kind: file.kind,
            bytes: file.bytes,
            path: placed(paths, apps, kit, file).map_or_default(|path| native_path(&path)),
        })
        .collect();
    let templates: Vec<String> = kit
        .templates()
        .iter()
        .map(|blueprint| blueprint.id.to_owned())
        .collect();
    let missing_bytes = files
        .iter()
        .filter(|file| file.path.is_empty())
        .map(|file| file.bytes)
        .sum();
    let ready = missing_bytes == 0 && templates.iter().all(|id| templates::exists(paths, id));
    KitState {
        id: kit.id.to_owned(),
        name: kit.name.to_owned(),
        page: kit.page.to_owned(),
        licence: kit.licence.to_owned(),
        terms: kit.terms.to_owned(),
        gated: kit.gated,
        engine: kit.recipe().is_some(),
        sound: kit.recipe().is_some_and(|recipe| recipe.sound),
        memory_gb: kit.memory_gb,
        needs: kit.needs().to_owned(),
        outdated: kit.recipe().is_none()
            && release_is_newer(&apps.of(AppKind::Comfy).release, kit.needs()),
        files,
        templates,
        folder: place(paths, apps, kit).map_or_default(|folder| native_path(&folder)),
        missing_bytes,
        ready,
    }
}

/// Every kit, with what of it is already in place.
pub fn list(paths: &Paths, apps: &LocalApps) -> Vec<KitState> {
    KITS.iter().map(|kit| state(paths, apps, kit)).collect()
}

/// A refusal of a repository that asks for consent names its page instead
/// of the address of the file.
fn refusal(error: Error, kit: &Kit) -> Error {
    let refused = error.code == "httpStatus"
        && error
            .params
            .get("status")
            .is_some_and(|status| status == "401" || status == "403");
    if kit.gated && refused {
        Error::new("kitGated")
            .with("name", kit.name)
            .with("page", kit.page)
    } else {
        error
    }
}

/// Downloads the files of a kit that are missing and puts its templates
/// into the library. `progress` is told the bytes of the whole kit and the
/// file being downloaded.
pub fn install(
    net: &Net,
    paths: &Paths,
    apps: &LocalApps,
    id: &str,
    progress: &mut dyn FnMut(u64, u64, &str),
    cancel: &CancelToken,
) -> Result<KitState> {
    let kit = kit(id)?;
    let total: u64 = kit.files.iter().map(|file| file.bytes).sum();
    let key = secrets::get(KEY_HOST).filter(|key| !key.is_empty());
    let mut done = 0;
    for file in kit.files {
        cancel.check()?;
        if placed(paths, apps, kit, file).is_none() {
            let folder = home_of(paths, apps, kit, file)?;
            fs::create_dir_all(&folder)?;
            let mut report = |have: u64| progress(done + have.min(file.bytes), total, file.name);
            net.download_with_key(
                file.url,
                key.as_deref(),
                &folder.join(file.name),
                Some(file.bytes),
                Some(file.sha256),
                &mut report,
                cancel,
            )
            .map_err(|error| refusal(error, kit))?;
        }
        done += file.bytes;
        progress(done, total, file.name);
    }
    for blueprint in kit.templates() {
        templates::install(paths, &blueprint)?;
    }
    Ok(state(paths, apps, kit))
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::config::AiSettings;
    use crate::templates::{Output, Task, Values};

    fn values<'a>(image: Option<&'a str>, references: &'a [String]) -> Values<'a> {
        Values {
            prompt: "a poster",
            negative: "",
            image,
            references,
            video: None,
            width: 1000,
            height: 1530,
            seed: 7,
            steps: 0,
            cfg: 0.0,
            model: "",
            length: 0,
            fps: 0,
        }
    }

    fn installed(kit: &Kit) -> (tempfile::TempDir, Paths) {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        for blueprint in kit.templates() {
            templates::install(&paths, &blueprint).unwrap();
        }
        (home, paths)
    }

    fn loaded(paths: &Paths, id: &str) -> templates::Loaded {
        templates::chosen(paths, &AiSettings::default(), id)
            .unwrap()
            .unwrap()
    }

    /// Every wire of a graph leads to a node the graph has.
    fn wired(graph: &Value) {
        let nodes = graph.as_object().unwrap();
        for (id, node) in nodes {
            for (input, value) in node["inputs"].as_object().unwrap() {
                if let Some(source) = value.as_array().and_then(|link| link[0].as_str()) {
                    assert!(nodes.contains_key(source), "{id}.{input} leads to {source}");
                }
            }
        }
    }

    #[test]
    fn every_field_of_a_kit_names_an_input_of_its_graph() {
        for kit in KITS {
            let (_home, paths) = installed(kit);
            for blueprint in kit.templates() {
                let template = &loaded(&paths, blueprint.id).template;
                let named = blueprint.slots.as_ref().unwrap();
                let roles: Vec<Role> = named.iter().map(|slot| slot.role).collect();
                for role in roles {
                    assert!(template.has(role), "{} lost {role:?}", blueprint.id);
                }
                assert_eq!(template.kit, kit.id);
            }
        }
    }

    #[test]
    fn ideogram_without_references_is_guided_by_the_text_alone() {
        let (_home, paths) = installed(&IDEOGRAM);
        let create = loaded(&paths, "ideogram46");
        assert_eq!(create.template.task, Task::Create);
        assert_eq!(create.references(), 4);
        let graph = create.fill(&values(None, &[])).unwrap();
        wired(&graph);
        assert_eq!(graph["12"]["inputs"]["conditioning"][0], "9");
        assert!(graph.get("21").is_none() && graph.get("31").is_none());
        assert!(graph["7"]["inputs"].get("images.image1").is_none());
        // Both sides stand on the grid of the model, in every node that takes them.
        for node in ["7", "15", "17"] {
            assert_eq!(graph[node]["inputs"]["width"], 992);
            assert_eq!(graph[node]["inputs"]["height"], 1536);
        }
        assert_eq!(graph["7"]["inputs"]["prompt"], "a poster");
        assert_eq!(graph["7"]["inputs"]["seed"], 7);
        assert_eq!(graph["11"]["inputs"]["noise_seed"], 7);
        // The file keeps its own number of steps when the form names none.
        assert_eq!(graph["15"]["inputs"]["steps"], 12);
    }

    #[test]
    fn ideogram_references_reach_the_rewriter_and_the_latent() {
        let (_home, paths) = installed(&IDEOGRAM);
        let names = [String::from("a.png"), String::from("b.png")];
        let graph = loaded(&paths, "ideogram46")
            .fill(&values(None, &names))
            .unwrap();
        wired(&graph);
        assert_eq!(graph["12"]["inputs"]["conditioning"][0], "20");
        assert_eq!(graph["21"]["inputs"]["image"], "a.png");
        assert_eq!(graph["22"]["inputs"]["image"], "b.png");
        assert_eq!(graph["7"]["inputs"]["images.image2"][0], "22");
        assert_eq!(graph["20"]["inputs"]["images.image1"][0], "32");
        assert!(graph.get("23").is_none() && graph.get("33").is_none());
        assert!(graph["20"]["inputs"].get("images.image2").is_none());

        let edit = loaded(&paths, "ideogram46-edit");
        assert_eq!(edit.template.task, Task::Edit);
        assert!(edit.fill(&values(None, &[])).is_err());
        let graph = edit.fill(&values(Some("source.png"), &names[..1])).unwrap();
        wired(&graph);
        assert_eq!(graph["55"]["inputs"]["image"], "source.png");
        // The picture being edited comes first, then the references.
        assert_eq!(graph["7"]["inputs"]["images.image1"][0], "55");
        assert_eq!(graph["7"]["inputs"]["images.image2"][0], "21");
        assert_eq!(graph["59"]["inputs"]["images.image0"][0], "56");
        assert_eq!(graph["59"]["inputs"]["images.image1"][0], "31");
        assert!(graph["59"]["inputs"].get("images.image2").is_none());
        assert_eq!(graph["61"]["inputs"]["reference"][0], "55");
    }

    #[test]
    fn wan_templates_make_clips_from_a_text_and_from_a_picture() {
        let (_home, paths) = installed(&WAN);
        let text = loaded(&paths, "wan22-text");
        assert_eq!(text.template.output, Output::Video);
        assert_eq!(text.template.task, Task::TextVideo);
        assert_eq!(text.template.defaults.length, 121);
        assert_eq!(text.template.defaults.fps, 24);
        let mut asked = values(None, &[]);
        asked.length = 49;
        let graph = text.fill(&asked).unwrap();
        wired(&graph);
        assert_eq!(graph["55"]["inputs"]["length"], 49);
        assert_eq!(graph["55"]["inputs"]["width"], 992);
        assert_eq!(graph["6"]["inputs"]["text"], "a poster");

        let image = loaded(&paths, "wan22-image");
        assert_eq!(image.template.task, Task::ImageVideo);
        assert!(image.fill(&values(None, &[])).is_err());
        let graph = image.fill(&values(Some("start.png"), &[])).unwrap();
        wired(&graph);
        assert_eq!(graph["56"]["inputs"]["image"], "start.png");
        assert_eq!(graph["55"]["inputs"]["start_image"][0], "56");
    }

    #[test]
    fn an_engine_kit_has_every_file_its_recipe_names() {
        let mut seen = Vec::new();
        for recipe in recipes() {
            let kit = kit(recipe.id).unwrap();
            assert_eq!(kit.name, recipe.name);
            assert!(kit.templates().is_empty());
            assert!(!kit.licence.is_empty() && !kit.terms.is_empty());
            assert!(kit.memory_gb > 0);
            for (_, name) in recipe.inputs {
                assert!(
                    kit.files.iter().any(|file| file.name == *name),
                    "{} lacks {name}",
                    kit.id
                );
            }
            assert_eq!(kit.files.len(), recipe.inputs.len());
            for file in kit.files {
                assert!(file.url.ends_with(file.name), "{}", file.url);
                assert_eq!(file.sha256.len(), 64);
            }
            seen.push(recipe.id);
        }
        // The lightest kit is the one a quick setup takes.
        assert_eq!(seen, ["wan22-gguf", "ltx23-gguf", "minimax-h3-gguf"]);
    }

    #[test]
    fn engine_files_lie_in_the_folder_of_pixelit_or_in_a_shared_one() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let mut apps = LocalApps::default();
        let recipe = &engine::WAN;
        assert!(recipe_files(&paths, &apps, recipe).is_none());
        let own = engine::folder(&paths);
        fs::create_dir_all(&own).unwrap();
        let shared = home.path().join("comfy").join("vae");
        fs::create_dir_all(&shared).unwrap();
        apps.models.vaes.push(shared.display().to_string());
        // Files of the right size, written without their bytes.
        for file in WAN_ENGINE.files {
            let folder = if file.kind == ModelKind::Vaes {
                &shared
            } else {
                &own
            };
            let made = fs::File::create(folder.join(file.name)).unwrap();
            made.set_len(file.bytes).unwrap();
        }
        let files = recipe_files(&paths, &apps, recipe).unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!(files[0].0, Input::Diffusion);
        assert!(files[0].1.starts_with(&own));
        assert_eq!(files[2].0, Input::Vae);
        assert!(files[2].1.starts_with(&shared));
        let state = list(&paths, &apps)
            .into_iter()
            .find(|kit| kit.id == "wan22-gguf")
            .unwrap();
        assert!(state.ready && state.engine && !state.sound && !state.outdated);
        assert_eq!(state.missing_bytes, 0);
        assert_eq!(state.memory_gb, 8);
        assert_eq!(state.terms, "Apache 2.0");
        // A missing file of an engine kit goes to the folder of PixelIt,
        // whatever shared folders there are.
        assert_eq!(
            home_of(&paths, &apps, &WAN_ENGINE, &WAN_ENGINE.files[2]).unwrap(),
            own
        );
        assert_eq!(
            home_of(&paths, &LocalApps::default(), &WAN, &WAN.files[0])
                .unwrap_err()
                .code,
            "noModelFolder"
        );
    }

    #[test]
    fn enhance_templates_take_a_clip_and_no_text() {
        let (_home, paths) = installed(&ENHANCE);
        for (id, nodes) in [
            (ENHANCE_SHARP, &["SeedVR2Conditioning"][..]),
            (ENHANCE_SMOOTH, &["FrameInterpolate"][..]),
            (
                ENHANCE_BOTH,
                &["SeedVR2Conditioning", "FrameInterpolate"][..],
            ),
        ] {
            let loaded = loaded(&paths, id);
            assert_eq!(loaded.template.output, Output::Video);
            assert_eq!(loaded.template.task, Task::Enhance);
            // Without a clip there is nothing to make better.
            assert!(loaded.fill(&values(None, &[])).is_err());
            let mut asked = values(None, &[]);
            asked.video = Some("clip.mp4");
            let graph = loaded.fill(&asked).unwrap();
            wired(&graph);
            assert_eq!(graph["1"]["inputs"]["file"], "clip.mp4");
            let classes: Vec<&str> = graph
                .as_object()
                .unwrap()
                .values()
                .filter_map(|node| node["class_type"].as_str())
                .collect();
            for node in nodes {
                assert!(classes.contains(node), "{id} lacks {node}");
            }
        }
        let sharp = loaded(&paths, ENHANCE_SHARP);
        let mut asked = values(None, &[]);
        asked.video = Some("clip.mp4");
        assert_eq!(sharp.fill(&asked).unwrap()["10"]["inputs"]["seed"], 7);
    }

    #[test]
    fn a_kind_without_a_folder_lies_inside_comfyui() {
        let home = tempfile::tempdir().unwrap();
        let comfy = home.path().join("ComfyUI");
        fs::create_dir_all(&comfy).unwrap();
        fs::write(comfy.join("main.py"), b"").unwrap();
        fs::write(comfy.join("folder_paths.py"), b"").unwrap();
        let mut apps = LocalApps::default();
        comfy
            .display()
            .to_string()
            .clone_into(&mut apps.of_mut(AppKind::Comfy).home);
        let own = comfy.join("models").join("frame_interpolation");
        assert_eq!(
            folders(&apps, ModelKind::Interpolation),
            std::slice::from_ref(&own)
        );
        // A folder the library names comes first; ComfyUI still reads its own.
        let listed = home.path().join("shared");
        apps.models.interpolation.push(listed.display().to_string());
        assert_eq!(folders(&apps, ModelKind::Interpolation), [listed, own]);
    }

    #[test]
    fn a_chosen_folder_takes_the_files_of_every_kit() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let mut apps = LocalApps::default();
        let state = |apps: &LocalApps, id: &str| {
            list(&paths, apps)
                .into_iter()
                .find(|kit| kit.id == id)
                .unwrap()
        };
        // Without a choice an engine kit lies with PixelIt, and a ComfyUI
        // kit has no place until there is a ComfyUI or a shared folder.
        assert_eq!(
            state(&apps, "wan22-gguf").folder,
            native_path(&engine::folder(&paths))
        );
        assert_eq!(state(&apps, VIDEO_KIT).folder, "");

        let kits = home.path().join("kits");
        apps.kits_home = native_path(&kits);
        assert_eq!(
            home_of(&paths, &apps, &WAN_ENGINE, &WAN_ENGINE.files[0]).unwrap(),
            kits.join("diffusion_models")
        );
        assert_eq!(
            home_of(&paths, &apps, &WAN, &WAN.files[1]).unwrap(),
            kits.join("text_encoders")
        );
        assert_eq!(state(&apps, VIDEO_KIT).folder, native_path(&kits));

        // The folders join the library once, so ComfyUI is told of them.
        let fresh = unlisted(&paths, &apps, VIDEO_KIT).unwrap();
        assert_eq!(
            fresh,
            [
                (ModelKind::Diffusion, kits.join("diffusion_models")),
                (ModelKind::Clips, kits.join("text_encoders")),
                (ModelKind::Vaes, kits.join("vae")),
            ]
        );
        enlist(&mut apps, &fresh);
        enlist(&mut apps, &fresh);
        assert_eq!(apps.models.vaes, [native_path(&kits.join("vae"))]);
        assert!(unlisted(&paths, &apps, VIDEO_KIT).unwrap().is_empty());

        // Files of the right size, written without their bytes.
        for file in WAN.files {
            let folder = home_of(&paths, &apps, &WAN, file).unwrap();
            fs::create_dir_all(&folder).unwrap();
            let made = fs::File::create(folder.join(file.name)).unwrap();
            made.set_len(file.bytes).unwrap();
        }
        // A kit stays where it was downloaded when another folder is chosen.
        apps.kits_home = native_path(&home.path().join("other"));
        let wan = state(&apps, VIDEO_KIT);
        assert!(wan.files.iter().all(|file| !file.path.is_empty()));
        assert_eq!(wan.missing_bytes, 0);
        assert_eq!(wan.folder, native_path(&kits));
        // The VAE is the same file in the kit of the engine.
        let engine_kit = state(&apps, "wan22-gguf");
        assert!(engine_kit.files.iter().any(|file| !file.path.is_empty()));
        assert_eq!(engine_kit.folder, native_path(&home.path().join("other")));
    }

    #[test]
    fn folders_share_the_one_they_all_lie_in() {
        let root = Path::new(if cfg!(windows) {
            "D:\\models"
        } else {
            "/models"
        });
        assert_eq!(shared(&[]), None);
        assert_eq!(
            shared(&[root.join("vae"), root.join("text_encoders")]),
            Some(root.to_path_buf())
        );
        assert_eq!(shared(&[root.join("vae")]), Some(root.join("vae")));
        // Folders with nothing but a drive in common: the first stands for them.
        let apart = Path::new(if cfg!(windows) { "D:\\other" } else { "/other" });
        assert_eq!(
            shared(&[root.join("vae"), apart.join("vae")]),
            Some(root.join("vae"))
        );
    }

    #[test]
    fn a_file_counts_only_with_its_whole_size() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let folder = home.path().join("vae");
        fs::create_dir_all(&folder).unwrap();
        let mut apps = LocalApps::default();
        apps.models.vaes.push(folder.display().to_string());
        fs::write(folder.join("flux2-vae.safetensors"), b"part").unwrap();
        let found = list(&paths, &apps);
        let ideogram = found.iter().find(|kit| kit.id == "ideogram46").unwrap();
        assert!(ideogram.files.iter().all(|file| file.path.is_empty()));
        assert!(!ideogram.ready);
        assert!(ideogram.gated);
        assert_eq!(ideogram.templates, ["ideogram46", "ideogram46-edit"]);
    }

    #[test]
    fn a_refusal_of_a_closed_repository_names_its_page() {
        let refused = Error::new("httpStatus").with("status", "403");
        let error = refusal(refused.clone(), &IDEOGRAM);
        assert_eq!(error.code, "kitGated");
        assert_eq!(error.params["page"], IDEOGRAM.page);
        assert_eq!(refusal(refused, &WAN).code, "httpStatus");
        let other = Error::new("httpStatus").with("status", "500");
        assert_eq!(refusal(other, &IDEOGRAM).code, "httpStatus");
    }

    #[test]
    fn an_old_comfyui_is_told_apart() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let mut apps = LocalApps::default();
        apps.of_mut(AppKind::Comfy).release = String::from("v0.46.0");
        let found = list(&paths, &apps);
        assert!(
            found
                .iter()
                .find(|kit| kit.id == "ideogram46")
                .unwrap()
                .outdated
        );
        assert!(!found.iter().find(|kit| kit.id == "wan22").unwrap().outdated);
        apps.of_mut(AppKind::Comfy).release = String::new();
        assert!(list(&paths, &apps).iter().all(|kit| !kit.outdated));
    }
}
