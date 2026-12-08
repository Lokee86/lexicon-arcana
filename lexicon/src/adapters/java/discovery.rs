use std::fs;
use std::path::{Path, PathBuf};

use crate::AdapterError;

const EXCLUDED_DIRECTORIES: &[&str] = &[
    ".arcana",
    ".bundle",
    ".cache",
    ".cantrip",
    ".ddocs",
    ".git",
    ".gradle",
    ".grimoire",
    ".homunculus",
    ".idea",
    ".incubus",
    ".lexicon",
    ".mvn",
    ".next",
    ".pitlord",
    ".ritual",
    ".warlock",
    ".workingtrees",
    ".worktrees",
    "bin",
    "build",
    "coverage",
    "dist",
    "generated",
    "generated-sources",
    "node_modules",
    "obj",
    "out",
    "packages",
    "target",
    "temp",
    "tmp",
    "vendor",
];

#[derive(Debug, Clone)]
pub(super) struct RepositorySource {
    pub(super) content: Vec<u8>,
    pub(super) path: String,
    pub(super) valid: bool,
}

#[derive(Debug, Clone)]
pub(super) struct RepositoryManifest {
    pub(super) content: Vec<u8>,
    pub(super) kind: &'static str,
    pub(super) path: String,
    pub(super) valid: bool,
}

#[derive(Debug, Clone)]
pub(super) struct RepositorySnapshot {
    pub(super) directories: Vec<String>,
    pub(super) manifests: Vec<RepositoryManifest>,
    pub(super) name: String,
    pub(super) sources: Vec<RepositorySource>,
}

pub(super) fn discover_repository(repository: &Path) -> Result<RepositorySnapshot, AdapterError> {
    let root = fs::canonicalize(repository).unwrap_or_else(|_| {
        if repository.is_absolute() {
            repository.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(repository))
                .unwrap_or_else(|_| repository.to_path_buf())
        }
    });
    let metadata = fs::metadata(&root)
        .map_err(|error| AdapterError::new(format!("stat repository: {error}")))?;
    if !metadata.is_dir() {
        return Err(AdapterError::new("repository path is not a directory"));
    }
    let name = root
        .file_name()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty() && *value != ".")
        .ok_or_else(|| AdapterError::new("repository has no directory name"))?
        .to_owned();

    let mut snapshot = RepositorySnapshot {
        directories: Vec::new(),
        manifests: Vec::new(),
        name,
        sources: Vec::new(),
    };
    walk_directory(&root, &root, &mut snapshot)?;
    snapshot.directories.sort();
    snapshot.sources.sort_by(|a, b| a.path.cmp(&b.path));
    snapshot.manifests.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(snapshot)
}

fn walk_directory(
    root: &Path,
    current: &Path,
    snapshot: &mut RepositorySnapshot,
) -> Result<(), AdapterError> {
    let entries = fs::read_dir(current)
        .map_err(|error| AdapterError::new(format!("scan repository: {error}")))?;
    let mut paths: Vec<(PathBuf, bool, String)> = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|error| AdapterError::new(format!("scan repository: {error}")))?;
        let file_type = entry
            .file_type()
            .map_err(|error| AdapterError::new(format!("scan repository: {error}")))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        paths.push((entry.path(), file_type.is_dir(), name));
    }
    paths.sort_by(|a, b| a.2.cmp(&b.2));

    for (path, is_dir, file_name) in paths {
        if is_dir {
            if is_excluded_directory(&file_name) {
                continue;
            }
            let relative = normalized_relative(root, &path)?;
            snapshot.directories.push(relative);
            walk_directory(root, &path, snapshot)?;
            continue;
        }
        let manifest = manifest_kind(&file_name);
        let is_java = Path::new(&file_name)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("java"));
        if !is_java && manifest.is_none() {
            continue;
        }
        let content = fs::read(&path)
            .map_err(|error| AdapterError::new(format!("read {}: {error}", path.display())))?;
        let relative = normalized_relative(root, &path)?;
        let valid = std::str::from_utf8(&content).is_ok() && !content.contains(&0);
        if let Some(kind) = manifest {
            snapshot.manifests.push(RepositoryManifest {
                content,
                kind,
                path: relative,
                valid,
            });
        } else {
            snapshot.sources.push(RepositorySource {
                content,
                path: relative,
                valid,
            });
        }
    }
    Ok(())
}

fn is_excluded_directory(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    EXCLUDED_DIRECTORIES.contains(&lower.as_str())
}

fn manifest_kind(name: &str) -> Option<&'static str> {
    match name {
        "pom.xml" => Some("maven"),
        "build.gradle" => Some("gradle-groovy"),
        "build.gradle.kts" => Some("gradle-kotlin"),
        _ => None,
    }
}

fn normalized_relative(root: &Path, absolute: &Path) -> Result<String, AdapterError> {
    let relative = absolute
        .strip_prefix(root)
        .map_err(|_| AdapterError::new(format!("path escapes repository: {}", absolute.display())))?
        .to_string_lossy()
        .replace('\\', "/");
    if relative.is_empty()
        || relative == "."
        || relative == ".."
        || relative.starts_with("../")
        || relative.starts_with('/')
    {
        return Err(AdapterError::new(format!(
            "path escapes repository: {}",
            absolute.display()
        )));
    }
    Ok(relative)
}

pub(super) fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(super) fn file_stem(path: &str) -> &str {
    let name = base_name(path);
    match name.rfind('.') {
        Some(dot) if dot > 0 => &name[..dot],
        _ => name,
    }
}

pub(super) fn parent_path(path: &str) -> &str {
    match path.rfind('/') {
        Some(slash) => &path[..slash],
        None => "",
    }
}
