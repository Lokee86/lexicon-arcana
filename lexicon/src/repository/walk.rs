use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use crate::languages::for_path;

use super::mirror_stat::{FileStamp, file_stamp};
use super::{IgnorePolicy, RepositoryError};

const MAX_WALK_WORKERS: usize = 8;

pub(crate) fn relevant_files(
    source_root: &Path,
    start: &Path,
    policy: &IgnorePolicy,
) -> Result<BTreeMap<PathBuf, PathBuf>, RepositoryError> {
    let entries = relevant_files_with_stamps(source_root, start, policy)?;
    Ok(entries
        .into_iter()
        .map(|(relative, (path, _))| (relative, path))
        .collect())
}

pub(crate) fn relevant_files_with_stamps(
    source_root: &Path,
    start: &Path,
    policy: &IgnorePolicy,
) -> Result<BTreeMap<PathBuf, (PathBuf, Option<FileStamp>)>, RepositoryError> {
    let entries = match fs::read_dir(start) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error.into()),
    };
    let mut entries = entries.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);

    let mut desired = BTreeMap::new();
    let mut subdirs = Vec::new();
    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if policy.ignored_direct_child(&path, name_str.as_ref(), file_type.is_dir()) {
            continue;
        }
        if file_type.is_dir() {
            subdirs.push(path);
            continue;
        }
        if file_type.is_symlink() || for_path(name_str.as_ref()).is_empty() {
            continue;
        }
        let stamp = entry.metadata().ok().and_then(|meta| file_stamp(&meta));
        let relative = path
            .strip_prefix(source_root)
            .map_err(|_| RepositoryError::new("source file escaped repository root"))?;
        desired.insert(relative.to_path_buf(), (path, stamp));
    }

    if subdirs.is_empty() {
        return Ok(desired);
    }

    let workers = subdirs
        .len()
        .min(
            thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(1),
        )
        .clamp(1, MAX_WALK_WORKERS);

    if workers == 1 {
        for directory in subdirs {
            walk(source_root, &directory, policy, &mut desired)?;
        }
        return Ok(desired);
    }

    let mut buckets = (0..workers).map(|_| Vec::new()).collect::<Vec<_>>();
    for (index, directory) in subdirs.into_iter().enumerate() {
        buckets[index % workers].push(directory);
    }

    let partials = thread::scope(|scope| {
        let handles = buckets
            .into_iter()
            .map(|bucket| {
                scope.spawn(move || {
                    let mut local = BTreeMap::new();
                    for directory in bucket {
                        walk(source_root, &directory, policy, &mut local)?;
                    }
                    Ok::<_, RepositoryError>(local)
                })
            })
            .collect::<Vec<_>>();

        let mut results = Vec::with_capacity(handles.len());
        for handle in handles {
            let local = handle
                .join()
                .map_err(|_| RepositoryError::new("source discovery worker panicked"))??;
            results.push(local);
        }
        Ok::<_, RepositoryError>(results)
    })?;

    for local in partials {
        desired.extend(local);
    }
    Ok(desired)
}

fn walk(
    source_root: &Path,
    directory: &Path,
    policy: &IgnorePolicy,
    desired: &mut BTreeMap<PathBuf, (PathBuf, Option<FileStamp>)>,
) -> Result<(), RepositoryError> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let mut entries = entries.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);

    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if policy.ignored_direct_child(&path, name_str.as_ref(), file_type.is_dir()) {
            continue;
        }
        if file_type.is_dir() {
            walk(source_root, &path, policy, desired)?;
            continue;
        }
        if file_type.is_symlink() || for_path(name_str.as_ref()).is_empty() {
            continue;
        }
        let stamp = entry.metadata().ok().and_then(|meta| file_stamp(&meta));
        let relative = path
            .strip_prefix(source_root)
            .map_err(|_| RepositoryError::new("source file escaped repository root"))?;
        desired.insert(relative.to_path_buf(), (path, stamp));
    }
    Ok(())
}
