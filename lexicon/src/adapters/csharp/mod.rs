mod fingerprint;
#[cfg(test)]
mod tests;

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
};

use crate::{AdapterError, AdapterMode, AdapterRequest, Analysis, LanguageAdapter};

pub const ADAPTER_VERSION: &str = "0.2.0";

const EXECUTABLE_ENVIRONMENT: &str = "LEXICON_CSHARP_ADAPTER";

#[derive(Debug, Clone)]
pub struct CSharpAdapter {
    executable: PathBuf,
}

impl CSharpAdapter {
    pub(crate) fn new(adapter_root: &Path) -> Self {
        let executable = std::env::var_os(EXECUTABLE_ENVIRONMENT)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| adapter_root.join("csharp").join(packaged_executable_name()));
        Self { executable }
    }

    pub fn with_executable(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
        }
    }

    fn verify_executable(&self) -> Result<(), AdapterError> {
        if !self.executable.is_file() {
            return Err(AdapterError::new(format!(
                "C# adapter executable not found: {}; build/install the packaged adapter or set {EXECUTABLE_ENVIRONMENT}",
                self.executable.display()
            )));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let metadata = std::fs::metadata(&self.executable).map_err(|error| {
                AdapterError::new(format!(
                    "inspect C# adapter executable {}: {error}",
                    self.executable.display()
                ))
            })?;
            if metadata.permissions().mode() & 0o111 == 0 {
                return Err(AdapterError::new(format!(
                    "C# adapter executable is not executable: {}; rebuild/reinstall the packaged adapter or set {EXECUTABLE_ENVIRONMENT}",
                    self.executable.display()
                )));
            }
        }
        Ok(())
    }

    fn command_arguments(&self, request: &AdapterRequest) -> Vec<OsString> {
        let mut arguments = vec![
            OsString::from("--repo"),
            request.repository.as_os_str().to_owned(),
            OsString::from("--output"),
            OsString::from("-"),
        ];
        if request.mode == AdapterMode::Incremental {
            for path in &request.changed_files {
                arguments.push(OsString::from("--changed-file"));
                arguments.push(OsString::from(normalize_path(path)));
            }
            for path in &request.removed_files {
                arguments.push(OsString::from("--removed-file"));
                arguments.push(OsString::from(normalize_path(path)));
            }
        }
        arguments
    }
}

pub(crate) fn verify_runtime_helper(adapter_root: &Path) -> Result<(), AdapterError> {
    CSharpAdapter::new(adapter_root).verify_executable()
}

impl LanguageAdapter for CSharpAdapter {
    fn implementation_version(&self) -> &'static str {
        ADAPTER_VERSION
    }

    fn implementation_fingerprint(&self) -> String {
        fingerprint::implementation_fingerprint(ADAPTER_VERSION)
    }

    fn analyze(&self, request: &AdapterRequest) -> Result<Analysis, AdapterError> {
        if request.language != "csharp" {
            return Err(AdapterError::new("C# adapter received another language"));
        }
        self.verify_executable()?;
        let output = Command::new(&self.executable)
            .args(self.command_arguments(request))
            .current_dir(&request.repository)
            .output()
            .map_err(|error| {
                AdapterError::new(format!("start C# adapter {:?}: {error}", self.executable))
            })?;
        if !output.status.success() {
            return Err(AdapterError::new(format!(
                "C# adapter exited with {}{}",
                output.status,
                stderr_suffix(&output.stderr)
            )));
        }
        let stdout = String::from_utf8(output.stdout).map_err(|error| {
            AdapterError::new(format!("C# adapter output is not UTF-8: {error}"))
        })?;
        decode_output(&stdout)
    }
}

fn packaged_executable_name() -> &'static str {
    if cfg!(windows) {
        "lexicon-csharp.exe"
    } else {
        "lexicon-csharp"
    }
}

fn decode_output(stdout: &str) -> Result<Analysis, AdapterError> {
    Analysis::parse_unvalidated(stdout)
        .map_err(|error| AdapterError::new(format!("decode C# adapter output: {error}")))
}

fn normalize_path(path: &str) -> String {
    path.replace('\\', "/")
}

fn stderr_suffix(stderr: &[u8]) -> String {
    if stderr.is_empty() {
        return String::new();
    }
    const LIMIT: usize = 16 * 1024;
    let start = stderr.len().saturating_sub(LIMIT);
    let text = String::from_utf8_lossy(&stderr[start..]);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        String::new()
    } else {
        format!(": {trimmed}")
    }
}
