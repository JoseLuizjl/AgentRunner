use std::collections::VecDeque;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProcessError {
    #[error("executable '{0}' was not found on PATH")]
    NotFound(String),
    #[error("failed to start '{program}': {source}")]
    Spawn {
        program: String,
        source: std::io::Error,
    },
    #[error("i/o error while running '{program}': {source}")]
    Io {
        program: String,
        source: std::io::Error,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Termination {
    Exited(Option<i32>),
    TimedOut,
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct CapturedOutput {
    pub termination: Termination,
    pub stdout: String,
    pub stderr: String,
    pub duration: Duration,
}

impl CapturedOutput {
    pub fn success(&self) -> bool {
        self.termination == Termination::Exited(Some(0))
    }

    pub fn exit_code(&self) -> Option<i32> {
        match self.termination {
            Termination::Exited(code) => code,
            _ => None,
        }
    }

    pub fn combined(&self) -> String {
        match (self.stdout.trim().is_empty(), self.stderr.trim().is_empty()) {
            (false, false) => format!("{}\n{}", self.stdout.trim_end(), self.stderr.trim_end()),
            (false, true) => self.stdout.clone(),
            _ => self.stderr.clone(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn new() -> Self {
        CancelFlag::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

pub struct ProcessSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub stdin: Option<String>,
    pub timeout: Option<Duration>,
    pub max_capture_bytes: usize,
}

impl ProcessSpec {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        ProcessSpec {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            stdin: None,
            timeout: None,
            max_capture_bytes: 256 * 1024,
        }
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    pub fn stdin(mut self, input: impl Into<String>) -> Self {
        self.stdin = Some(input.into());
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub fn shell(command: &str) -> Self {
        if cfg!(windows) {
            ProcessSpec::new("cmd").args(["/D", "/S", "/C", command])
        } else {
            ProcessSpec::new("sh").args(["-c", command])
        }
    }

    fn display(&self) -> String {
        self.program.display().to_string()
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.args);
        if let Some(cwd) = &self.cwd {
            command.current_dir(cwd);
        }
        for (key, value) in &self.env {
            command.env(key, value);
        }
        command
            .stdin(if self.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        isolate_process_group(&mut command);
        command
    }
}

#[cfg(unix)]
fn isolate_process_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

#[cfg(windows)]
fn isolate_process_group(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

pub fn kill_tree(child: &mut Child) {
    let pid = child.id().to_string();
    if cfg!(windows) {
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    } else {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{pid}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub fn process_is_alive(pid: u32) -> bool {
    if cfg!(windows) {
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .stderr(Stdio::null())
            .output()
            .map(|output| String::from_utf8_lossy(&output.stdout).contains(&format!("\"{pid}\"")))
            .unwrap_or(false)
    } else if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        let state = stat
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().next());
        !matches!(state, Some("Z" | "X"))
    } else {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
}

struct BoundedBuffer {
    lines: VecDeque<String>,
    bytes: usize,
    limit: usize,
    dropped: bool,
}

impl BoundedBuffer {
    fn new(limit: usize) -> Self {
        BoundedBuffer {
            lines: VecDeque::new(),
            bytes: 0,
            limit,
            dropped: false,
        }
    }

    fn push(&mut self, line: String) {
        self.bytes += line.len() + 1;
        self.lines.push_back(line);
        while self.bytes > self.limit && self.lines.len() > 1 {
            if let Some(removed) = self.lines.pop_front() {
                self.bytes -= removed.len() + 1;
                self.dropped = true;
            }
        }
    }

    fn into_string(self) -> String {
        let body = self.lines.into_iter().collect::<Vec<_>>().join("\n");
        if self.dropped {
            format!("[earlier output truncated]\n{body}")
        } else {
            body
        }
    }
}

type LineSink = Arc<Mutex<dyn FnMut(StreamKind, &str) + Send>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    Stdout,
    Stderr,
}

fn pump(
    reader: impl Read + Send + 'static,
    kind: StreamKind,
    limit: usize,
    sink: Option<LineSink>,
) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut buffer = BoundedBuffer::new(limit);
        let mut reader = BufReader::new(reader);
        let mut raw = Vec::new();
        loop {
            raw.clear();
            let cap = limit.max(1);
            match reader
                .by_ref()
                .take(cap as u64 + 1)
                .read_until(b'\n', &mut raw)
            {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if raw.len() > cap && !raw.ends_with(b"\n") {
                        // Skip the rest without treating a partial provider event as a complete line.
                        buffer.dropped = true;
                        if reader.skip_until(b'\n').is_err() {
                            break;
                        }
                        continue;
                    }
                    let line = String::from_utf8_lossy(&raw)
                        .trim_end_matches(['\n', '\r'])
                        .to_string();
                    if let Some(sink) = &sink
                        && let Ok(mut sink) = sink.lock()
                    {
                        sink(kind, &line);
                    }
                    buffer.push(line);
                }
            }
        }
        buffer.into_string()
    })
}

pub fn run(spec: &ProcessSpec) -> Result<CapturedOutput, ProcessError> {
    run_streaming(spec, None, &CancelFlag::new(), || {})
}

pub fn run_streaming(
    spec: &ProcessSpec,
    sink: Option<LineSink>,
    cancel: &CancelFlag,
    mut on_tick: impl FnMut(),
) -> Result<CapturedOutput, ProcessError> {
    let started = Instant::now();
    let mut child = spec.command().spawn().map_err(|source| {
        if source.kind() == std::io::ErrorKind::NotFound {
            ProcessError::NotFound(spec.display())
        } else {
            ProcessError::Spawn {
                program: spec.display(),
                source,
            }
        }
    })?;
    if let (Some(input), Some(mut stdin)) = (&spec.stdin, child.stdin.take()) {
        let input = input.clone();
        thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
        });
    }
    let stdout = child.stdout.take().map(|out| {
        pump(
            out,
            StreamKind::Stdout,
            spec.max_capture_bytes,
            sink.clone(),
        )
    });
    let stderr = child.stderr.take().map(|err| {
        pump(
            err,
            StreamKind::Stderr,
            spec.max_capture_bytes,
            sink.clone(),
        )
    });
    let mut last_tick = Instant::now();
    let termination = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Termination::Exited(exit_code(status)),
            Ok(None) => {}
            Err(source) => {
                kill_tree(&mut child);
                return Err(ProcessError::Io {
                    program: spec.display(),
                    source,
                });
            }
        }
        if cancel.is_cancelled() {
            kill_tree(&mut child);
            break Termination::Cancelled;
        }
        if spec.timeout.is_some_and(|limit| started.elapsed() >= limit) {
            kill_tree(&mut child);
            break Termination::TimedOut;
        }
        if last_tick.elapsed() >= Duration::from_secs(1) {
            on_tick();
            last_tick = Instant::now();
        }
        thread::sleep(Duration::from_millis(25));
    };
    let stdout = stdout
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let stderr = stderr
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    Ok(CapturedOutput {
        termination,
        stdout,
        stderr,
        duration: started.elapsed(),
    })
}

fn exit_code(status: ExitStatus) -> Option<i32> {
    status.code()
}

pub fn spawn_detached(
    program: &Path,
    args: &[String],
    log_file: &Path,
) -> Result<Child, ProcessError> {
    let display = program.display().to_string();
    stop_inheriting_std_handles();
    if let Some(parent) = log_file.parent() {
        std::fs::create_dir_all(parent).map_err(|source| ProcessError::Io {
            program: display.clone(),
            source,
        })?;
    }
    let open_log = || {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_file)
            .map_err(|source| ProcessError::Io {
                program: display.clone(),
                source,
            })
    };
    let build = |extra_flags: u32| -> Result<Command, ProcessError> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::from(open_log()?))
            .stderr(Stdio::from(open_log()?));
        detach(&mut command, extra_flags);
        Ok(command)
    };
    let spawned = build(BREAKAWAY_FROM_JOB)?.spawn().or_else(|_| {
        build(0)?.spawn().map_err(|source| ProcessError::Spawn {
            program: display.clone(),
            source,
        })
    })?;
    Ok(spawned)
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn stop_inheriting_std_handles() {
    // CreateProcess passes every inheritable handle to the child. A long-lived detached
    // process would otherwise keep the caller's stdout/stderr pipes open and make tools
    // that capture this command's output wait for EOF until the daemon exits.
    use windows_sys::Win32::Foundation::{
        HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
    };
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };
    for kind in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: GetStdHandle has no preconditions; SetHandleInformation only clears a flag
        // on a handle owned by this process and is skipped for null or invalid handles.
        unsafe {
            let handle = GetStdHandle(kind);
            if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
                SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

#[cfg(not(windows))]
fn stop_inheriting_std_handles() {}

#[cfg(windows)]
const BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
#[cfg(not(windows))]
const BREAKAWAY_FROM_JOB: u32 = 0;

#[cfg(windows)]
fn detach(command: &mut Command, extra_flags: u32) {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | extra_flags);
}

#[cfg(unix)]
fn detach(command: &mut Command, _extra_flags: u32) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

pub fn line_sink(callback: impl FnMut(StreamKind, &str) + Send + 'static) -> LineSink {
    Arc::new(Mutex::new(callback))
}

pub fn find_executable(name: impl AsRef<OsStr>) -> Option<PathBuf> {
    let name = name.as_ref();
    let candidate = Path::new(name);
    if candidate.components().count() > 1 {
        return candidate.is_file().then(|| candidate.to_path_buf());
    }
    let extensions: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
            .split(';')
            .filter(|ext| !ext.is_empty())
            .map(str::to_ascii_lowercase)
            .collect()
    } else {
        Vec::new()
    };
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        let base = directory.join(name);
        if cfg!(windows) {
            let has_extension = base
                .extension()
                .map(|ext| {
                    extensions.contains(&format!(".{}", ext.to_string_lossy().to_ascii_lowercase()))
                })
                .unwrap_or(false);
            if has_extension && base.is_file() {
                return Some(base);
            }
            for extension in &extensions {
                let with_extension =
                    directory.join(format!("{}{}", name.to_string_lossy(), extension));
                if with_extension.is_file() {
                    return Some(with_extension);
                }
            }
        } else if base.is_file() {
            return Some(base);
        }
    }
    None
}

pub fn resolve_program(name: &str) -> Result<PathBuf, ProcessError> {
    find_executable(name).ok_or_else(|| ProcessError::NotFound(name.to_string()))
}

pub fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_output_and_exit_code() {
        let output = run(&ProcessSpec::shell("echo hello && exit 3")).expect("run");
        assert_eq!(output.exit_code(), Some(3));
        assert!(output.stdout.contains("hello"));
    }

    #[test]
    fn times_out_long_commands() {
        let command = if cfg!(windows) {
            "ping -n 30 127.0.0.1 > NUL"
        } else {
            "sleep 30"
        };
        let started = Instant::now();
        let output =
            run(&ProcessSpec::shell(command).timeout(Duration::from_millis(500))).expect("run");
        assert_eq!(output.termination, Termination::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(15));
    }

    #[test]
    fn honours_cancellation() {
        let command = if cfg!(windows) {
            "ping -n 30 127.0.0.1 > NUL"
        } else {
            "sleep 30"
        };
        let cancel = CancelFlag::new();
        let trigger = cancel.clone();
        let mut ticks = 0;
        let output = run_streaming(&ProcessSpec::shell(command), None, &cancel, || {
            ticks += 1;
            trigger.cancel();
        })
        .expect("run");
        assert_eq!(output.termination, Termination::Cancelled);
        assert!(ticks >= 1);
    }

    #[test]
    fn skips_oversized_events_and_recovers_at_newline() {
        let input = std::io::Cursor::new(format!(
            "{}\nok\n{}",
            "x".repeat(100000),
            "y".repeat(100000)
        ));
        let output = pump(input, StreamKind::Stdout, 32, None)
            .join()
            .expect("test fixture");
        assert_eq!(output, "[earlier output truncated]\nok");
    }

    #[test]
    fn bounds_captured_output() {
        let mut buffer = BoundedBuffer::new(32);
        for index in 0..100 {
            buffer.push(format!("line {index}"));
        }
        let text = buffer.into_string();
        assert!(text.starts_with("[earlier output truncated]"));
        assert!(text.ends_with("line 99"));
    }

    #[test]
    fn streams_lines_to_sink() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let capture = seen.clone();
        let sink = line_sink(move |_, line| {
            if let Ok(mut lines) = capture.lock() {
                lines.push(line.to_string());
            }
        });
        run_streaming(
            &ProcessSpec::shell("echo one && echo two"),
            Some(sink),
            &CancelFlag::new(),
            || {},
        )
        .expect("run");
        let lines = seen.lock().expect("lock").clone();
        assert!(lines.iter().any(|line| line.trim() == "one"));
        assert!(lines.iter().any(|line| line.trim() == "two"));
    }

    #[test]
    fn detached_children_can_be_reaped() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (program, args) = if cfg!(windows) {
            ("cmd", vec!["/C".to_string(), "exit 0".to_string()])
        } else {
            ("sh", vec!["-c".to_string(), "exit 0".to_string()])
        };
        let program = find_executable(program).expect("shell");
        let mut child =
            spawn_detached(&program, &args, &dir.path().join("child.log")).expect("spawn");
        let pid = child.id();
        let deadline = Instant::now() + Duration::from_secs(20);
        while child.try_wait().expect("try_wait").is_none() {
            assert!(Instant::now() < deadline, "detached child did not exit");
            thread::sleep(Duration::from_millis(50));
        }
        assert!(!process_is_alive(pid));
    }

    #[test]
    fn missing_programs_are_reported() {
        assert!(find_executable("definitely-not-a-real-binary-xyz").is_none());
        assert!(matches!(
            run(&ProcessSpec::new("definitely-not-a-real-binary-xyz")),
            Err(ProcessError::NotFound(_))
        ));
    }
}
