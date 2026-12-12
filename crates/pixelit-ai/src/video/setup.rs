//! Local video in one step: the build of the engine for the video card,
//! FFmpeg and the lightest kit of models, installed as one piece of work.

use serde::Serialize;

use pixelit_core::{CancelToken, Result};
use pixelit_engine::Paths;

use super::media;
use crate::catalog::{self, Kind};
use crate::config::AiSettings;
use crate::hardware::Hardware;
use crate::install;
use crate::kits;
use crate::net::Net;

/// What local video still needs on this computer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Setup {
    /// The build of the engine to install; empty when one is installed.
    pub engine: String,
    /// Whether FFmpeg is still to be installed.
    pub media: bool,
    /// The kit of models to install; empty when a model is in place.
    pub kit: String,
    /// The name of that kit.
    pub kit_name: String,
    /// What is left to download.
    pub bytes: u64,
    /// Whether a clip on this computer is expected to take very long.
    pub slow: bool,
}

impl Setup {
    /// Whether everything is in place.
    pub fn done(&self) -> bool {
        self.engine.is_empty() && !self.media && self.kit.is_empty()
    }
}

/// What a setup would install now.
pub fn plan(paths: &Paths, settings: &AiSettings, hardware: &Hardware) -> Setup {
    let mut setup = Setup {
        slow: hardware.advice().slow_generation,
        ..Setup::default()
    };
    if install::installed_of(paths, Kind::Generator).is_empty() {
        let build = hardware.video_engine();
        setup.bytes += install::install_size(paths, build).unwrap_or(0);
        build.clone_into(&mut setup.engine);
    }
    if !media::ready(paths) {
        setup.media = true;
        setup.bytes += install::install_size(paths, catalog::FFMPEG).unwrap_or(0);
    }
    let kits: Vec<kits::KitState> = kits::list(paths, &settings.apps)
        .into_iter()
        .filter(|kit| kit.engine)
        .collect();
    if !kits.iter().any(|kit| kit.ready) {
        // The first kit of the engine is the lightest one.
        if let Some(kit) = kits.into_iter().next() {
            setup.bytes += kit.missing_bytes;
            setup.kit = kit.id;
            setup.kit_name = kit.name;
        }
    }
    setup
}

/// Installs what `plan` names. `progress` is told the bytes of the whole
/// setup and what is being downloaded.
pub fn run(
    net: &Net,
    paths: &Paths,
    settings: &AiSettings,
    hardware: &Hardware,
    progress: &mut dyn FnMut(u64, u64, &str),
    cancel: &CancelToken,
) -> Result<()> {
    let setup = plan(paths, settings, hardware);
    let total = setup.bytes;
    let mut before = 0u64;
    let components = [
        (!setup.engine.is_empty()).then_some(setup.engine.as_str()),
        setup.media.then_some(catalog::FFMPEG),
    ];
    for id in components.into_iter().flatten() {
        cancel.check()?;
        let size = install::install_size(paths, id)?;
        let name = catalog::find(id).map_or(id, |entry| entry.name);
        let mut report = |done: u64, _whole: u64| progress(before + done.min(size), total, name);
        install::install(net, paths, id, &mut report, cancel)?;
        before += size;
        progress(before, total, name);
    }
    if !setup.kit.is_empty() {
        let mut report =
            |done: u64, _whole: u64, file: &str| progress((before + done).min(total), total, file);
        kits::install(net, paths, &settings.apps, &setup.kit, &mut report, cancel)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::Gpu;

    fn card(vendor: u32, memory_mb: u64) -> Hardware {
        Hardware {
            gpus: vec![Gpu {
                index: 0,
                name: String::from("Card"),
                vendor,
                memory_mb,
            }],
            // Apple Silicon looks at system memory, not at a named card.
            ram_mb: 16 * 1024,
            ..Hardware::default()
        }
    }

    #[test]
    fn an_empty_computer_gets_the_engine_ffmpeg_and_the_lightest_kit() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        let settings = AiSettings::default();
        let hardware = card(0x10de, 16 * 1024);
        let setup = plan(&paths, &settings, &hardware);
        assert!(!setup.done());
        assert_eq!(setup.engine, hardware.video_engine());
        assert!(setup.media);
        assert_eq!(setup.kit, "wan22-gguf");
        assert_eq!(setup.kit_name, "Wan 2.2 (5B) GGUF");
        let models: u64 = 3_810_603_360 + 4_145_878_880 + 1_409_400_960;
        let programs = install::install_size(&paths, &setup.engine).unwrap()
            + install::install_size(&paths, catalog::FFMPEG).unwrap();
        assert_eq!(setup.bytes, models + programs);
        assert!(!setup.slow);
        // Without a video card the setup tells that clips will be slow.
        assert!(plan(&paths, &settings, &Hardware::default()).slow);
    }

    #[test]
    fn the_build_of_the_engine_follows_the_video_card() {
        let nvidia = card(0x10de, 12 * 1024).video_engine();
        let other = card(0x1002, 12 * 1024).video_engine();
        let none = Hardware::default().video_engine();
        if cfg!(windows) {
            assert_eq!(nvidia, "sdcpp-cuda");
            assert_eq!(other, "sdcpp-vulkan");
            assert_eq!(none, "sdcpp-cpu");
            // A small card of NVIDIA runs the lighter build.
            assert_eq!(card(0x10de, 2 * 1024).video_engine(), "sdcpp-vulkan");
            for id in [nvidia, other, none] {
                assert!(catalog::find(id).is_some_and(catalog::Entry::is_available));
            }
        }
    }
}
