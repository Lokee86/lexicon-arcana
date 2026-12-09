use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use crate::SourceFile;
use crate::languages::for_path;
use crate::repository::IgnorePolicy;

const MAX_SOURCE_READ_WORKERS: usize = 16;

pub(crate) fn language_present(source_root: &Path, language: &str) -> Result<bool, std::io::Error> {
    let root = absolute_root(source_root)?;
    let policy = load_policy(&root)?;
    let mut paths = Vec::new();
    collect_paths(&root, &root, &policy, language, &mut paths)?;
    Ok(!paths.is_empty())
}

pub(crate) fn language_sources(
    source_root: &Path,
    language: &str,
) -> Result<Vec<SourceFile>, std::io::Error> {
    let root = absolute_root(source_root)?;
    let policy = load_policy(&root)?;
    let mut paths = Vec::new();
    collect_paths(&root, &root, &policy, language, &mut paths)?;
    paths.sort();
    read_sources_parallel(&root, &paths)
}

pub(crate) fn selected_sources(
    source_root: &Path,
    paths: &[String],
) -> Result<Vec<SourceFile>, std::io::Error> {
    let paths: Vec<String> = paths
        .iter()
        .filter(|path| !path.is_empty())
        .map(|path| path.replace('\\', "/"))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    read_sources_parallel(source_root, &paths)
}

fn absolute_root(source_root: &Path) -> Result<PathBuf, std::io::Error> {
    if source_root.is_absolute() {
        Ok(crate::config::clean_path(source_root))
    } else {
        Ok(crate::config::clean_path(
            &std::env::current_dir()?.join(source_root),
        ))
    }
}

fn load_policy(source_root: &Path) -> Result<IgnorePolicy, std::io::Error> {
    IgnorePolicy::load(source_root).map_err(|error| std::io::Error::other(error.to_string()))
}

fn collect_paths(
    source_root: &Path,
    current: &Path,
    policy: &IgnorePolicy,
    language: &str,
    paths: &mut Vec<String>,
) -> Result<(), std::io::Error> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if file_type.is_dir() {
            if policy.ignored_direct_child(&path, &name, true) {
                continue;
            }
            collect_paths(source_root, &path, policy, language, paths)?;
            continue;
        }
        if !file_type.is_file() || policy.ignored_direct_child(&path, &name, false) {
            continue;
        }
        let relative = path
            .strip_prefix(source_root)
            .expect("walked path must remain beneath source root");
        let normalized = relative.to_string_lossy().replace('\\', "/");
        if for_path(&normalized)
            .iter()
            .any(|candidate| candidate == language)
        {
            paths.push(normalized);
        }
    }
    Ok(())
}

fn read_sources_parallel(
    source_root: &Path,
    paths: &[String],
) -> Result<Vec<SourceFile>, std::io::Error> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let workers = thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .min(MAX_SOURCE_READ_WORKERS)
        .min(paths.len())
        .max(1);
    if workers == 1 || paths.len() < 32 {
        return paths
            .iter()
            .map(|path| read_source(source_root, path))
            .collect();
    }
    let chunk_size = paths.len().div_ceil(workers);
    thread::scope(|scope| {
        let handles = paths
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .map(|path| read_source(source_root, path))
                        .collect::<Result<Vec<_>, std::io::Error>>()
                })
            })
            .collect::<Vec<_>>();
        let mut out = Vec::with_capacity(paths.len());
        for handle in handles {
            out.extend(
                handle
                    .join()
                    .map_err(|_| std::io::Error::other("source reader worker panicked"))??,
            );
        }
        Ok(out)
    })
}

fn read_source(root: &Path, path: &str) -> Result<SourceFile, std::io::Error> {
    Ok(SourceFile {
        path: path.to_owned(),
        content: fs::read(root.join(path_from_slash(path)))?,
    })
}

fn path_from_slash(value: &str) -> PathBuf {
    value.split('/').collect()
}
