//! Runs a program of a component to its end: without a console window, with
//! what it prints kept in a file, and stopped when the job is cancelled.

use std::fs::{self, File};
use std::io::{self, Read as _, Seek as _, SeekFrom};
#[cfg(windows)]
use std::os::windows::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use pixelit_core::CancelToken;

/// Keeps a program from opening a console window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// How often a running program is looked at.
const PAUSE: Duration = Duration::from_millis(200);

/// The end of a log that is read for the step and for the reason of a
/// failure.
const TAIL_BYTES: u64 = 8 * 1024;

/// How a program ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Success,
    Failure,
    TimedOut,
    Cancelled,
}

/// Runs `command` until it ends, the job is cancelled or `timeout` passes.
/// Everything the program prints goes into `log`; `watch` is called while
/// the program runs, so the caller can read how far it is.
pub fn run(
    mut command: Command,
    log: &Path,
    timeout: Duration,
    cancel: &CancelToken,
    watch: &mut dyn FnMut(),
) -> io::Result<End> {
    let output = File::create(log)?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::from(output.try_clone()?))
        .stderr(Stdio::from(output));
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    let mut child = command.spawn()?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(if status.success() {
                End::Success
            } else {
                End::Failure
            });
        }
        watch();
        let cancelled = cancel.is_cancelled();
        if cancelled || started.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(if cancelled {
                End::Cancelled
            } else {
                End::TimedOut
            });
        }
        thread::sleep(PAUSE);
    }
}

/// The end of a log as text: at most `TAIL_BYTES` of it. A line a progress
/// bar redraws with carriage returns is kept whole.
pub fn tail_text(log: &Path) -> String {
    let Ok(mut file) = File::open(log) else {
        return String::new();
    };
    let size = file.metadata().map_or(0, |meta| meta.len());
    if file
        .seek(SeekFrom::Start(size.saturating_sub(TAIL_BYTES)))
        .is_err()
    {
        return String::new();
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return String::new();
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// A whole log as text.
pub fn text(log: &Path) -> String {
    fs::read(log).map_or_default(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// The last `count` lines of a log that say something.
pub fn tail(log: &Path, count: usize) -> String {
    let text = tail_text(log);
    let lines: Vec<&str> = text
        .split(['\n', '\r'])
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty())
        .collect();
    lines[lines.len().saturating_sub(count)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command of the system shell.
    fn shell(line: &str) -> Command {
        if cfg!(windows) {
            let mut command = Command::new("cmd");
            command.args(["/C", line]);
            command
        } else {
            let mut command = Command::new("sh");
            command.args(["-c", line]);
            command
        }
    }

    #[test]
    fn a_program_runs_to_its_end_and_its_words_are_kept() {
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("log.txt");
        let cancel = CancelToken::new();
        let mut looks = 0;
        let end = run(
            shell("echo first&& echo second"),
            &log,
            Duration::from_secs(30),
            &cancel,
            &mut || looks += 1,
        )
        .unwrap();
        assert_eq!(end, End::Success);
        assert_eq!(tail(&log, 1), "second");
        assert_eq!(tail(&log, 5), "first\nsecond");

        let end = run(
            shell("exit 3"),
            &log,
            Duration::from_secs(30),
            &cancel,
            &mut || {},
        )
        .unwrap();
        assert_eq!(end, End::Failure);
    }

    /// A program that does nothing for half a minute.
    fn waiter() -> Command {
        if cfg!(windows) {
            let mut command = Command::new("ping");
            command.args(["-n", "30", "127.0.0.1"]);
            command
        } else {
            let mut command = Command::new("sleep");
            command.arg("30");
            command
        }
    }

    #[test]
    fn a_cancelled_job_stops_its_program() {
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("log.txt");
        let cancel = CancelToken::new();
        let started = Instant::now();
        let end = run(
            waiter(),
            &log,
            Duration::from_secs(60),
            &cancel,
            &mut || cancel.cancel(),
        )
        .unwrap();
        assert_eq!(end, End::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(20));

        let end = run(
            waiter(),
            &log,
            Duration::from_millis(300),
            &CancelToken::new(),
            &mut || {},
        )
        .unwrap();
        assert_eq!(end, End::TimedOut);
    }

    #[test]
    fn a_redrawn_line_is_read_by_its_last_state() {
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("log.txt");
        fs::write(&log, "loading\n  1/20 - 2.0s/it\r  2/20 - 2.0s/it\r\n\n").unwrap();
        assert_eq!(tail(&log, 1), "  2/20 - 2.0s/it");
        assert_eq!(tail(&folder.path().join("absent.txt"), 3), "");
    }
}
