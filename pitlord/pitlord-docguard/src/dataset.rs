use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use pitlord_core::PitlordError;
use pitlord_core::process::run_command_with_timeout;

use crate::model::{DATASET_SCHEMA_VERSION, Dataset};

const DEFAULT_DDOCS_TIMEOUT: Duration = Duration::from_secs(120);

/// Abstract codemap dataset provider (`ddocs` CLI subprocess or in-process `archivist` crate).
pub trait CodemapProvider {
    fn load_dataset(
        &self,
        repo: &Path,
        docs_root: Option<&Path>,
        arcana_override: Option<&Path>,
    ) -> Result<Dataset, PitlordError>;
}

/// Demon Docs (`ddocs codemaps export`) CLI codemap provider.
#[derive(Clone, Debug)]
pub struct DdocsCliProvider {
    pub command: Option<PathBuf>,
    pub timeout: Duration,
}

impl DdocsCliProvider {
    pub fn new(command: Option<PathBuf>, timeout: Duration) -> Self {
        Self { command, timeout }
    }
}

impl Default for DdocsCliProvider {
    fn default() -> Self {
        Self {
            command: None,
            timeout: DEFAULT_DDOCS_TIMEOUT,
        }
    }
}

impl CodemapProvider for DdocsCliProvider {
    fn load_dataset(
        &self,
        repo: &Path,
        docs_root: Option<&Path>,
        arcana_override: Option<&Path>,
    ) -> Result<Dataset, PitlordError> {
        load_dataset(
            repo,
            docs_root,
            self.command.as_deref(),
            arcana_override,
            self.timeout,
        )
    }
}

/// Decodes and validates a schema-1 Demon Docs codemap dataset JSON payload.
pub fn decode_dataset(bytes: &[u8]) -> Result<Dataset, PitlordError> {
    let dataset: Dataset = serde_json::from_slice(bytes)
        .map_err(|err| PitlordError::invalid(format!("decode ddocs codemap dataset: {err}")))?;
    if dataset.schema_version != DATASET_SCHEMA_VERSION {
        return Err(PitlordError::invalid(format!(
            "unsupported ddocs codemap dataset schema {}",
            dataset.schema_version
        )));
    }
    Ok(dataset)
}

/// Runs `ddocs codemaps export` and decodes the schema-1 codemap dataset.
pub fn load_dataset(
    repo: &Path,
    docs_root: Option<&Path>,
    command: Option<&Path>,
    arcana_override: Option<&Path>,
    timeout: Duration,
) -> Result<Dataset, PitlordError> {
    let resolved = resolve_ddocs_command(command)?;
    let resolved_str = resolved.to_string_lossy().into_owned();

    let mut args: Vec<String> = vec!["codemaps".to_owned(), "export".to_owned()];
    if let Some(root) = docs_root {
        let root_str = root.to_string_lossy();
        if !root_str.trim().is_empty() {
            args.push("--root".to_owned());
            args.push(root_str.into_owned());
        }
    }
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let cwd = if repo.as_os_str().is_empty() {
        None
    } else {
        Some(repo)
    };
    let arcana_env = arcana_override
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty());

    let output = match arcana_env {
        None => run_command_with_timeout(&resolved_str, &arg_refs, cwd, timeout)
            .map_err(|err| remap_ddocs_spawn_err(err))?,
        Some(arcana_cmd) => {
            run_ddocs_with_arcana_env(&resolved_str, &arg_refs, cwd, &arcana_cmd, timeout)?
        }
    };

    if !output.success {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let detail = if stderr.is_empty() {
            match output.status_code {
                Some(code) => format!("exit status {code}"),
                None => "terminated by signal".to_owned(),
            }
        } else {
            stderr
        };
        return Err(PitlordError::process(format!(
            "ddocs codemap export failed: {detail}"
        )));
    }

    decode_dataset(&output.stdout)
}

/// Resolves the `ddocs` executable using explicit override, exe-adjacent binary, or `PATH`.
pub fn resolve_ddocs_command(requested: Option<&Path>) -> Result<PathBuf, PitlordError> {
    if let Some(req) = requested {
        let trimmed = req.to_string_lossy().trim().to_owned();
        if !trimmed.is_empty() {
            if let Some(found) = find_executable(&trimmed) {
                return Ok(found);
            }
            return Err(PitlordError::process(format!(
                "Demon Docs executable \"{trimmed}\" was not found"
            )));
        }
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let candidate = dir.join(format!("ddocs{}", std::env::consts::EXE_SUFFIX));
        if candidate.is_file() {
            return Ok(candidate);
        }
    }

    if let Some(found) = find_executable("ddocs") {
        return Ok(found);
    }

    Err(PitlordError::process(
        "Demon Docs executable was not found; install ddocs or use --ddocs",
    ))
}

fn find_executable(name: &str) -> Option<PathBuf> {
    let path = Path::new(name);
    let has_separator = name.contains('/') || name.contains('\\');
    if has_separator {
        return check_file_with_pathext(path).map(absolutize);
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if let Some(found) = check_file_with_pathext(&dir.join(name)) {
                return Some(found);
            }
        }
    }
    check_file_with_pathext(path).map(absolutize)
}

fn check_file_with_pathext(candidate: &Path) -> Option<PathBuf> {
    if candidate.is_file() {
        return Some(candidate.to_path_buf());
    }
    if cfg!(windows) && candidate.extension().is_none() {
        let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned());
        let base = candidate.as_os_str().to_string_lossy();
        for ext in pathext.split(';').filter(|e| !e.is_empty()) {
            let with_ext = PathBuf::from(format!("{base}{ext}"));
            if with_ext.is_file() {
                return Some(with_ext);
            }
        }
    }
    None
}

fn absolutize(path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path
    }
}

fn remap_ddocs_spawn_err(err: PitlordError) -> PitlordError {
    match err {
        PitlordError::Process(msg) => PitlordError::process(format!("run ddocs codemap export: {msg}")),
        other => other,
    }
}

fn run_ddocs_with_arcana_env(
    program: &str,
    args: &[&str],
    cwd: Option<&Path>,
    arcana_command: &str,
    timeout: Duration,
) -> Result<pitlord_core::process::ProcessOutput, PitlordError> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env("DDOCS_ARCANA_COMMAND", arcana_command)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| PitlordError::process(format!("run ddocs codemap export: {e}")))?;

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut p) = stdout_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut p) = stderr_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_thread.join();
                    let _ = stderr_thread.join();
                    return Err(PitlordError::timeout(format!(
                        "{program} timed out after {}ms",
                        timeout.as_millis()
                    )));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                return Err(PitlordError::process(format!("run ddocs codemap export: {e}")));
            }
        }
    };

    let stdout = stdout_thread.join().unwrap_or_default();
    let stderr = stderr_thread.join().unwrap_or_default();
    Ok(pitlord_core::process::ProcessOutput {
        status_code: status.code(),
        success: status.success(),
        stdout,
        stderr,
    })
}
