//! Cuts a part out of a clip with what the system has: Media Foundation on
//! Windows, AVFoundation on a Mac. PixelIt carries no encoder of its own.

use std::path::Path;
#[cfg(target_os = "macos")]
use std::process::Command;

#[cfg(windows)]
use windows::core::HSTRING;
#[cfg(windows)]
use windows::Foundation::TimeSpan;
#[cfg(windows)]
use windows::Media::MediaProperties::{MediaEncodingProfile, VideoEncodingQuality};
#[cfg(windows)]
use windows::Media::Transcoding::MediaTranscoder;
#[cfg(windows)]
use windows::Storage::{CreationCollisionOption, StorageFile, StorageFolder};

use pixelit_core::{Error, Result};

/// A hundred nanoseconds, the unit of a `TimeSpan`, in a millisecond.
#[cfg(windows)]
const TICKS: u64 = 10_000;

fn failed(detail: impl std::fmt::Display) -> Error {
    Error::new("trimFailed").detail(detail)
}

/// Checks the part asked for: it starts before it ends. An end of zero is
/// the end of the clip.
fn check(start_ms: u64, end_ms: u64) -> Result<()> {
    if end_ms != 0 && end_ms <= start_ms {
        return Err(failed("the part is empty"));
    }
    Ok(())
}

/// Writes the part of `source` between two moments into `target`, an MP4
/// file. An end of zero keeps everything after the start.
#[cfg(windows)]
pub fn trim(source: &Path, target: &Path, start_ms: u64, end_ms: u64) -> Result<()> {
    check(start_ms, end_ms)?;
    let folder = target.parent().ok_or_else(|| failed("no folder"))?;
    let name = target.file_name().ok_or_else(|| failed("no file name"))?;
    let span = |milliseconds: u64| TimeSpan {
        Duration: i64::try_from(milliseconds.saturating_mul(TICKS)).unwrap_or(i64::MAX),
    };
    let run = || -> windows::core::Result<Option<String>> {
        let input =
            StorageFile::GetFileFromPathAsync(&HSTRING::from(source.as_os_str()))?.join()?;
        let home =
            StorageFolder::GetFolderFromPathAsync(&HSTRING::from(folder.as_os_str()))?.join()?;
        let output = home
            .CreateFileAsync(
                &HSTRING::from(name),
                CreationCollisionOption::ReplaceExisting,
            )?
            .join()?;
        // `Auto` keeps the size and the frame rate of the source.
        let profile = MediaEncodingProfile::CreateMp4(VideoEncodingQuality::Auto)?;
        let transcoder = MediaTranscoder::new()?;
        transcoder.SetTrimStartTime(span(start_ms))?;
        if end_ms != 0 {
            transcoder.SetTrimStopTime(span(end_ms))?;
        }
        let prepared = transcoder
            .PrepareFileTranscodeAsync(&input, &output, &profile)?
            .join()?;
        if !prepared.CanTranscode()? {
            return Ok(Some(format!("{:?}", prepared.FailureReason()?)));
        }
        prepared.TranscodeAsync()?.join()?;
        Ok(None)
    };
    let refusal = match run() {
        Ok(None) => return Ok(()),
        Ok(Some(reason)) => reason,
        Err(error) => error.message(),
    };
    let _ = std::fs::remove_file(target);
    Err(failed(refusal))
}

/// Writes the part of `source` between two moments into `target`, an MP4
/// file. An end of zero keeps everything after the start.
#[cfg(target_os = "macos")]
pub fn trim(source: &Path, target: &Path, start_ms: u64, end_ms: u64) -> Result<()> {
    check(start_ms, end_ms)?;
    let seconds = |milliseconds: u64| format!("{:.3}", milliseconds as f64 / 1000.0);
    let mut command = Command::new("/usr/bin/avconvert");
    command
        .arg("--source")
        .arg(source)
        .arg("--output")
        .arg(target)
        .args(["--preset", "PresetHighestQuality", "--replace"])
        .args(["--start", &seconds(start_ms)]);
    if end_ms != 0 {
        command.args(["--duration", &seconds(end_ms - start_ms)]);
    }
    let output = command.output().map_err(failed)?;
    if output.status.success() && target.is_file() {
        return Ok(());
    }
    let _ = std::fs::remove_file(target);
    let said = String::from_utf8_lossy(&output.stderr);
    Err(failed(said.trim().chars().take(400).collect::<String>()))
}

/// No system encoder is known here.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn trim(_source: &Path, _target: &Path, start_ms: u64, end_ms: u64) -> Result<()> {
    check(start_ms, end_ms)?;
    Err(failed("not available on this system"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_part_is_refused_before_the_system_is_asked() {
        let source = Path::new("missing.mp4");
        let target = Path::new("out.mp4");
        assert_eq!(
            trim(source, target, 2000, 1000).unwrap_err().code,
            "trimFailed"
        );
        assert_eq!(
            trim(source, target, 2000, 2000).unwrap_err().code,
            "trimFailed"
        );
        assert!(check(0, 0).is_ok());
        assert!(check(500, 0).is_ok());
    }

    #[test]
    fn a_missing_clip_is_an_error_and_leaves_no_file() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("out.mp4");
        let error = trim(&folder.path().join("missing.mp4"), &target, 0, 1000).unwrap_err();
        assert_eq!(error.code, "trimFailed");
        assert!(!target.exists());
    }
}
