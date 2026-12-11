//! Kits: the model files one kind of work needs, with the ComfyUI templates
//! that run them.
//!
//! A kit is installed with one button: its files go into the shared model
//! folders, each into the folder of its kind, and its templates go into the
//! library. A file that is already there is left alone. A repository that
//! asks for consent refuses the download until its terms are accepted on its
//! page; the error then names that page.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use pixelit_core::{CancelToken, Error, Result};
use pixelit_engine::Paths;

use crate::apps::release_is_newer;
use crate::config::{native_path, AppKind, LocalApps, ModelKind, ModelLibrary};
use crate::net::Net;
use crate::secrets;
use crate::templates::{self, Blueprint, Detour, Role, Slot};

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

struct Kit {
    id: &'static str,
    name: &'static str,
    /// The page of the models, where the terms are accepted.
    page: &'static str,
    /// The licence of the weights; empty when the page says it all.
    licence: &'static str,
    /// Whether the repository asks for consent before a download.
    gated: bool,
    /// The oldest ComfyUI that has the nodes of the templates.
    needs: &'static str,
    files: &'static [File],
    templates: fn() -> Vec<Blueprint<'static>>,
}

const IDEOGRAM_REPO: &str = "https://huggingface.co/ideogram-ai/Ideogram-4.6-dev-Comfy";

const IDEOGRAM: Kit = Kit {
    id: "ideogram46",
    name: "Ideogram 4.6",
    page: IDEOGRAM_REPO,
    licence: "https://huggingface.co/ideogram-ai/Ideogram-4.6-dev-Comfy/blob/main/model_licenses/LICENSE-IDEOGRAM-4-6-NON-COMMERCIAL",
    gated: true,
    needs: "0.48.0",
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
    templates: ideogram_templates,
};

const WAN: Kit = Kit {
    id: "wan22",
    name: "Wan 2.2 (5B)",
    page: "https://huggingface.co/Comfy-Org/Wan_2.2_ComfyUI_Repackaged",
    licence: "",
    gated: false,
    needs: "0.3.46",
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
        File {
            kind: ModelKind::Vaes,
            name: "wan2.2_vae.safetensors",
            url: "https://huggingface.co/Comfy-Org/Wan_2.2_ComfyUI_Repackaged/resolve/main/split_files/vae/wan2.2_vae.safetensors",
            bytes: 1_409_400_960,
            sha256: "e40321bd36b9709991dae2530eb4ac303dd168276980d3e9bc4b6e2b75fed156",
        },
    ],
    templates: wan_templates,
};

const KITS: [&Kit; 2] = [&IDEOGRAM, &WAN];

/// The templates a kit brings, for the tests of what runs them.
#[cfg(test)]
pub(crate) fn templates_of(id: &str) -> Vec<Blueprint<'static>> {
    KITS.iter()
        .find(|kit| kit.id == id)
        .map_or_default(|kit| (kit.templates)())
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
    pub gated: bool,
    /// The oldest ComfyUI the templates run on.
    pub needs: String,
    /// Whether the installed ComfyUI is known to be older than that.
    pub outdated: bool,
    pub files: Vec<FileState>,
    /// The templates of the kit, by the name the library keeps them under.
    pub templates: Vec<String>,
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

/// The file in one of the folders of its kind, when it has its whole size.
fn placed(models: &ModelLibrary, file: &File) -> Option<PathBuf> {
    models
        .of(file.kind)
        .iter()
        .map(|folder| Path::new(folder).join(file.name))
        .find(|path| {
            fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == file.bytes)
        })
}

fn state(paths: &Paths, apps: &LocalApps, kit: &Kit) -> KitState {
    let files: Vec<FileState> = kit
        .files
        .iter()
        .map(|file| FileState {
            name: file.name.to_owned(),
            kind: file.kind,
            bytes: file.bytes,
            path: placed(&apps.models, file).map_or_default(|path| native_path(&path)),
        })
        .collect();
    let templates: Vec<String> = (kit.templates)()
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
        gated: kit.gated,
        needs: kit.needs.to_owned(),
        outdated: release_is_newer(&apps.of(AppKind::Comfy).release, kit.needs),
        files,
        templates,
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
        if placed(&apps.models, file).is_none() {
            let folder = apps
                .models
                .of(file.kind)
                .first()
                .map(PathBuf::from)
                .ok_or_else(|| Error::new("noModelFolder"))?;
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
    for blueprint in (kit.templates)() {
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
        for blueprint in (kit.templates)() {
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
            for blueprint in (kit.templates)() {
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
