// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Bounded, shell-free child-process runner shared by all external backends.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::error::FmathError;

/// Description of one child process invocation.
#[derive(Debug, Clone)]
pub struct RunSpec {
    /// Executable path or bare name.
    pub program: PathBuf,
    /// Arguments passed verbatim (never through a shell).
    pub args: Vec<String>,
    /// Optional working directory.
    pub cwd: Option<PathBuf>,
    /// Additional environment variables.
    pub env: Vec<(String, String)>,
    /// Optional bytes written to stdin before closing it.
    pub stdin_data: Option<Vec<u8>>,
    /// Wall-clock timeout in milliseconds.
    pub timeout_ms: u64,
    /// Maximum captured bytes per stream.
    pub max_output_bytes: usize,
}

impl RunSpec {
    /// Render the command as an argument vector for transcripts.
    #[must_use]
    pub fn command_line(&self) -> Vec<String> {
        let mut parts = vec![self.program.to_string_lossy().into_owned()];
        parts.extend(self.args.iter().cloned());
        parts
    }
}

/// Result of a bounded process run.
#[derive(Debug, Clone)]
pub struct RunOutput {
    /// Exit code when the process exited normally.
    pub exit_code: Option<i32>,
    /// Whether the wall-clock timeout fired and the process was killed.
    pub timed_out: bool,
    /// Captured standard output (bounded, lossy UTF-8).
    pub stdout: String,
    /// Captured standard error (bounded, lossy UTF-8).
    pub stderr: String,
    /// Whether either stream was truncated at the cap.
    pub truncated: bool,
    /// Elapsed wall-clock milliseconds.
    pub duration_ms: u64,
}

fn read_limited<R: Read>(mut reader: R, limit: usize) -> (Vec<u8>, bool) {
    let mut output = Vec::new();
    let mut buffer = [0u8; 8192];
    let mut truncated = false;
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                if output.len() < limit {
                    let take = (limit - output.len()).min(count);
                    output.extend_from_slice(&buffer[..take]);
                    if take < count {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    (output, truncated)
}

/// Run a child process without a shell, with a strict timeout and bounded output.
///
/// # Errors
///
/// Returns [`FmathError::Spawn`] when the process cannot be started and
/// [`FmathError::LimitExceeded`] when the spec is malformed.
pub fn run_bounded(spec: &RunSpec) -> Result<RunOutput, FmathError> {
    if spec.timeout_ms == 0 {
        return Err(FmathError::LimitExceeded(
            "timeout_ms must be greater than zero".to_string(),
        ));
    }
    if spec.max_output_bytes == 0 {
        return Err(FmathError::LimitExceeded(
            "max_output_bytes must be greater than zero".to_string(),
        ));
    }
    let mut command = Command::new(&spec.program);
    command
        .args(&spec.args)
        .stdin(if spec.stdin_data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Scrub ambient environment variables so child tools never inherit API keys
    // or unrelated secrets. Only loader/toolchain/home variables are preserved.
    // `ComSpec` and `PATHEXT` are kept on Windows because starting a `.cmd`
    // tool through `CreateProcess` resolves `cmd.exe` from `ComSpec`, and
    // `USERPROFILE` is the Windows counterpart of `HOME`.
    {
        command.env_clear();
        for key in [
            "PATH",
            "HOME",
            "SystemRoot",
            "ComSpec",
            "PATHEXT",
            "USERPROFILE",
            "TMPDIR",
            "TMP",
            "TEMP",
            "LANG",
            "LC_ALL",
            "LD_LIBRARY_PATH",
            "DYLD_LIBRARY_PATH",
            "ELAN_HOME",
            "ELAN_TOOLCHAIN",
            "LAKE_HOME",
            "LAKE_CACHE_DIR",
            "LEAN_PATH",
            "LEAN_SRC_PATH",
            "XDG_CACHE_HOME",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
    }
    if let Some(cwd) = &spec.cwd {
        command.current_dir(cwd);
    }
    for (key, value) in &spec.env {
        command.env(key, value);
    }
    let started = Instant::now();
    let mut child = command.spawn().map_err(|error| FmathError::Spawn {
        program: spec.program.to_string_lossy().into_owned(),
        message: error.to_string(),
    })?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdin = child.stdin.take();
    let limit = spec.max_output_bytes;
    let (stdout_tx, stdout_rx) = std::sync::mpsc::channel();
    let stdout_handle = std::thread::spawn(move || {
        let out = stdout
            .map(|pipe| read_limited(pipe, limit))
            .unwrap_or_default();
        let _ = stdout_tx.send(out);
    });
    let (stderr_tx, stderr_rx) = std::sync::mpsc::channel();
    let stderr_handle = std::thread::spawn(move || {
        let out = stderr
            .map(|pipe| read_limited(pipe, limit))
            .unwrap_or_default();
        let _ = stderr_tx.send(out);
    });
    let stdin_bytes = spec.stdin_data.clone();
    let stdin_handle = std::thread::spawn(move || {
        if let (Some(mut pipe), Some(data)) = (stdin, stdin_bytes) {
            let _ = pipe.write_all(&data);
            let _ = pipe.flush();
        }
    });
    let timeout = Duration::from_millis(spec.timeout_ms);
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if started.elapsed() >= timeout {
                    timed_out = true;
                    let _ = child.kill();
                    break child.wait().ok();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => {
                let _ = child.kill();
                break child.wait().ok();
            }
        }
    };
    let drain_wait = if timed_out {
        Duration::from_secs(2)
    } else {
        Duration::from_secs(5)
    };
    let (stdout_bytes, stdout_truncated) = stdout_rx.recv_timeout(drain_wait).unwrap_or_default();
    let (stderr_bytes, stderr_truncated) = stderr_rx.recv_timeout(drain_wait).unwrap_or_default();
    if !timed_out {
        let _ = stdout_handle.join();
        let _ = stderr_handle.join();
        let _ = stdin_handle.join();
    }
    Ok(RunOutput {
        exit_code: if timed_out {
            None
        } else {
            status.and_then(|value| value.code())
        },
        timed_out,
        stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
        stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
        truncated: stdout_truncated || stderr_truncated,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    })
}

/// Find a bare executable name on `PATH`.
///
/// Executables carry the platform executable suffix (for example `.exe` on
/// Windows), so the bare name and the suffixed spelling are both probed.
#[must_use]
pub fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        for candidate_name in executable_names(name) {
            let candidate = directory.join(candidate_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Candidate file names for `name`: the bare name and the name with the
/// platform executable suffix appended.
fn executable_names(name: &str) -> Vec<String> {
    let mut names = vec![name.to_string()];
    let suffix = std::env::consts::EXE_SUFFIX;
    if !suffix.is_empty() {
        names.push(format!("{name}{suffix}"));
    }
    names
}

/// Read a bounded text file.
///
/// # Errors
///
/// Returns an I/O or limit error.
pub fn read_text_bounded(path: &std::path::Path, limit: usize) -> Result<String, FmathError> {
    let metadata = std::fs::metadata(path).map_err(|error| FmathError::Io(error.to_string()))?;
    let len = usize::try_from(metadata.len()).unwrap_or(usize::MAX);
    if len > limit {
        return Err(FmathError::LimitExceeded(format!(
            "{} is {len} bytes, above the {limit} byte limit",
            path.display()
        )));
    }
    std::fs::read_to_string(path).map_err(|error| FmathError::Io(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn captures_output_and_honors_timeout() {
        let echo = RunSpec {
            program: PathBuf::from("sh"),
            args: vec![
                "-c".to_string(),
                "printf hello; printf err >&2; exit 3".to_string(),
            ],
            cwd: None,
            env: vec![],
            stdin_data: None,
            timeout_ms: 2_000,
            max_output_bytes: 1024,
        };
        let output = run_bounded(&echo).expect("run");
        assert_eq!(output.stdout, "hello");
        assert_eq!(output.stderr, "err");
        assert_eq!(output.exit_code, Some(3));
        assert!(!output.timed_out);

        let slow = RunSpec {
            program: PathBuf::from("sleep"),
            args: vec!["5".to_string()],
            cwd: None,
            env: vec![],
            stdin_data: None,
            timeout_ms: 50,
            max_output_bytes: 1024,
        };
        let output = run_bounded(&slow).expect("run");
        assert!(output.timed_out);
        assert!(output.duration_ms < 2_000);
    }

    #[test]
    fn missing_program_is_a_typed_error() {
        let spec = RunSpec {
            program: PathBuf::from("fmath-definitely-not-installed"),
            args: vec![],
            cwd: None,
            env: vec![],
            stdin_data: None,
            timeout_ms: 100,
            max_output_bytes: 128,
        };
        assert!(matches!(run_bounded(&spec), Err(FmathError::Spawn { .. })));
    }
}
