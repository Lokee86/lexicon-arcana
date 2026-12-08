use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use crate::languages::for_path;

use super::mirror_copy::{copy_all, copy_one};
use super::mirror_stat::{
    FileStamp, MirrorStatCache, MirrorStatEntry, file_stamp, now_ns, path_stamp,
};
use super::walk::{relevant_files, relevant_files_with_stamps};
use super::{IgnorePolicy, RepositoryError};

const MAX_MIRROR_WALK_WORKERS: usize = 8;

#[derive(Debug, Clone)]
pub(crate) struct SyncSummary {
    pub(crate) present_languages: Vec<String>,
    pub(crate) clean_against_committed_head: bool,
    pub(crate) stat_entries: BTreeMap<PathBuf, MirrorStatEntry>,
}

#[derive(Debug, Clone)]
pub struct SourceMirror {
    root: PathBuf,
    stat_cache: Option<PathBuf>,
}

impl SourceMirror {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            stat_cache: None,
        }
    }

    pub(crate) fn with_stat_cache(mut self, path: impl Into<PathBuf>) -> Self {
        self.stat_cache = Some(path.into());
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn sync_all(&self, source: &Path) -> Result<(), RepositoryError> {
        self.sync_all_detailed(source, None, None).map(|_| ())
    }

    pub(crate) fn sync_all_detailed(
        &self,
        source: &Path,
        expected_committed_head: Option<&str>,
        git_index_stamp: Option<FileStamp>,
    ) -> Result<SyncSummary, RepositoryError> {
        let started = crate::perf::start();
        let source = absolute(source)?;
        let policy = IgnorePolicy::load(&source)?;

        // Run source discovery, mirror inventory, and stat-cache load concurrently.
        let discovery_started = crate::perf::start();
        let (discovered, mirror_scan, cached) = thread::scope(|scope| {
            let source_handle =
                scope.spawn(|| relevant_files_with_stamps(&source, &source, &policy));
            let mirror_handle = scope.spawn(|| scan_mirror_parallel(&self.root));
            let cache_handle =
                scope.spawn(|| self.stat_cache.as_deref().and_then(MirrorStatCache::load));

            let discovered = source_handle
                .join()
                .map_err(|_| RepositoryError::new("source discovery thread panicked"))??;
            let mirror_scan = mirror_handle
                .join()
                .map_err(|_| RepositoryError::new("mirror scan thread panicked"))??;
            let cached = cache_handle
                .join()
                .map_err(|_| RepositoryError::new("stat cache load thread panicked"))?;
            Ok::<_, RepositoryError>((discovered, mirror_scan, cached))
        })?;
        if let Some(discovery_started) = discovery_started {
            crate::perf::emit(
                "scan.source_discovery",
                discovery_started.elapsed(),
                &[("discovered_files", discovered.len() as u64)],
            );
        }

        let source_bytes = if started.is_some() {
            discovered
                .values()
                .filter_map(|(_, stamp)| stamp.map(|s| s.size))
                .sum::<u64>()
        } else {
            0
        };

        let mut present_languages = BTreeSet::new();
        for relative in discovered.keys() {
            present_languages.extend(for_path(relative.to_string_lossy().as_ref()));
        }

        let prune_started = crate::perf::start();
        let (mirror_stamps, mirror_dirs) = mirror_scan;
        let mut removed_files = 0usize;
        for relative in mirror_stamps.keys() {
            if !discovered.contains_key(relative) {
                fs::remove_file(self.root.join(relative))?;
                removed_files += 1;
            }
        }
        if removed_files > 0 {
            let mut dirs = mirror_dirs;
            dirs.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
            for directory in dirs {
                if fs::read_dir(&directory).is_ok_and(|mut entries| entries.next().is_none()) {
                    let _ = fs::remove_dir(&directory);
                }
            }
        }
        if let Some(prune_started) = prune_started {
            crate::perf::emit("scan.source_prune", prune_started.elapsed(), &[]);
        }

        let index_started = crate::perf::start();
        let mut indexed = BTreeSet::new();
        if let Some(cache) = cached.as_ref() {
            for (relative, (_, src_stamp)) in &discovered {
                if let (Some(src), Some(Some(dst))) = (src_stamp, mirror_stamps.get(relative))
                    && cache.is_entry_clean(relative, *src, *dst)
                {
                    indexed.insert(relative.clone());
                }
            }
        }
        let indexed_skips = indexed.len();
        if let Some(index_started) = index_started {
            crate::perf::emit(
                "scan.source_index",
                index_started.elapsed(),
                &[
                    (
                        "candidate_files",
                        discovered.len().saturating_sub(indexed_skips) as u64,
                    ),
                    ("indexed_skips", indexed_skips as u64),
                    ("index_unavailable", u64::from(cached.is_none())),
                ],
            );
        }

        let copy_started = crate::perf::start();
        let (copied_files, byte_equal_skips, candidate_source_bytes) =
            if indexed_skips == discovered.len() {
                (0, 0, 0)
            } else {
                let candidate_bytes = if copy_started.is_some() {
                    discovered
                        .iter()
                        .filter(|(relative, _)| !indexed.contains(*relative))
                        .filter_map(|(_, (_, stamp))| stamp.map(|s| s.size))
                        .sum::<u64>()
                } else {
                    0
                };
                let candidates: BTreeMap<PathBuf, PathBuf> = discovered
                    .iter()
                    .filter(|(relative, _)| !indexed.contains(*relative))
                    .map(|(relative, (path, _))| (relative.clone(), path.clone()))
                    .collect();
                let (copied, equal) = copy_all(&self.root, &candidates, None)?;
                (copied, equal, candidate_bytes)
            };
        if let Some(copy_started) = copy_started {
            crate::perf::emit(
                "scan.source_copy",
                copy_started.elapsed(),
                &[
                    (
                        "candidate_files",
                        discovered.len().saturating_sub(indexed_skips) as u64,
                    ),
                    ("candidate_source_bytes", candidate_source_bytes),
                    ("byte_equal_skips", byte_equal_skips as u64),
                    ("copied_files", copied_files as u64),
                ],
            );
        }

        let clean_against_committed_head = copied_files == 0
            && removed_files == 0
            && expected_committed_head.is_some_and(|head| {
                cached
                    .as_ref()
                    .is_some_and(|cache| cache.matches_committed_state(head, git_index_stamp))
            });

        // Skip rebuilding stat_entries on the proven-clean fast path.
        let mut stat_entries = BTreeMap::new();
        if self.stat_cache.is_some() && !clean_against_committed_head {
            for (relative, (_, src_stamp)) in &discovered {
                if indexed.contains(relative)
                    && let Some(entry) = cached.as_ref().and_then(|c| c.entries.get(relative))
                {
                    stat_entries.insert(relative.clone(), *entry);
                    continue;
                }
                let Some(src) = *src_stamp else {
                    continue;
                };
                let dst = if copied_files == 0 {
                    mirror_stamps
                        .get(relative)
                        .and_then(|value| *value)
                        .or_else(|| path_stamp(&self.root.join(relative)))
                } else {
                    path_stamp(&self.root.join(relative))
                };
                if let Some(dst) = dst {
                    stat_entries.insert(relative.clone(), MirrorStatEntry { src, dst });
                }
            }
            if copied_files > 0 || removed_files > 0 {
                let dirty_cache = MirrorStatCache {
                    recorded_at_ns: now_ns(),
                    committed_head: String::new(),
                    git_index: None,
                    entries: stat_entries.clone(),
                };
                if let Some(path) = self.stat_cache.as_deref() {
                    let _ = dirty_cache.save(path);
                }
            }
        }

        if let Some(started) = started {
            crate::perf::emit(
                "scan.source_inventory",
                started.elapsed(),
                &[
                    ("discovered_files", discovered.len() as u64),
                    ("source_bytes", source_bytes),
                    ("indexed_skips", indexed_skips as u64),
                    ("byte_equal_skips", byte_equal_skips as u64),
                    ("copied_files", copied_files as u64),
                ],
            );
        }
        Ok(SyncSummary {
            present_languages: present_languages.into_iter().collect(),
            clean_against_committed_head,
            stat_entries,
        })
    }

    pub(crate) fn save_committed_stat(
        &self,
        entries: BTreeMap<PathBuf, MirrorStatEntry>,
        committed_head: String,
        git_index: Option<FileStamp>,
    ) {
        let Some(path) = self.stat_cache.as_deref() else {
            return;
        };
        let cache = MirrorStatCache {
            recorded_at_ns: now_ns(),
            committed_head,
            git_index,
            entries,
        };
        let _ = cache.save(path);
    }

    pub(crate) fn invalidate_stat_cache(&self) {
        if let Some(path) = self.stat_cache.as_deref() {
            let _ = fs::remove_file(path);
        }
    }

    pub fn sync_paths(&self, source: &Path, paths: &[PathBuf]) -> Result<(), RepositoryError> {
        self.invalidate_stat_cache();
        let source = absolute(source)?;
        let policy = IgnorePolicy::load(&source)?;
        let mut paths = paths.to_vec();
        paths.sort();
        for path in paths {
            let absolute = if path.is_absolute() {
                clean(&path)
            } else {
                clean(&source.join(path))
            };
            let Ok(relative) = absolute.strip_prefix(&source) else {
                continue;
            };
            if relative.as_os_str().is_empty() || policy.ignored(&absolute, false) {
                continue;
            }
            let metadata = match fs::symlink_metadata(&absolute) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    let _ = fs::remove_dir_all(self.root.join(relative));
                    let _ = fs::remove_file(self.root.join(relative));
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            if policy.ignored(&absolute, metadata.is_dir()) {
                continue;
            }
            if metadata.is_dir() {
                self.sync_directory(&source, relative, &policy)?;
            } else if metadata.file_type().is_symlink()
                || for_path(relative.to_string_lossy().as_ref()).is_empty()
            {
                let _ = fs::remove_file(self.root.join(relative));
            } else {
                copy_one(&self.root, relative, &absolute)?;
            }
        }
        Ok(())
    }

    fn sync_directory(
        &self,
        source: &Path,
        relative: &Path,
        policy: &IgnorePolicy,
    ) -> Result<(), RepositoryError> {
        let desired = relevant_files(source, &source.join(relative), policy)?;
        copy_all(&self.root, &desired, None)?;
        self.remove_missing_under(relative, &desired)
    }

    fn remove_missing_under(
        &self,
        relative: &Path,
        desired: &BTreeMap<PathBuf, PathBuf>,
    ) -> Result<(), RepositoryError> {
        let mut directories = Vec::new();
        let mut stamps = BTreeMap::new();
        collect_mirror_tree(
            &self.root,
            &self.root.join(relative),
            &mut directories,
            &mut stamps,
        )?;
        for rel in stamps.keys() {
            if !desired.contains_key(rel) {
                fs::remove_file(self.root.join(rel))?;
            }
        }
        directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
        for directory in directories {
            if fs::read_dir(&directory).is_ok_and(|mut entries| entries.next().is_none()) {
                let _ = fs::remove_dir(&directory);
            }
        }
        Ok(())
    }
}

type MirrorScanResult = (BTreeMap<PathBuf, Option<FileStamp>>, Vec<PathBuf>);

fn scan_mirror_parallel(root: &Path) -> Result<MirrorScanResult, RepositoryError> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok((BTreeMap::new(), Vec::new()));
        }
        Err(error) => return Err(error.into()),
    };
    let mut stamps = BTreeMap::new();
    let mut top_dirs = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            top_dirs.push(path);
        } else if let Ok(relative) = path.strip_prefix(root) {
            let stamp = entry.metadata().ok().and_then(|meta| file_stamp(&meta));
            stamps.insert(relative.to_path_buf(), stamp);
        }
    }
    if top_dirs.is_empty() {
        return Ok((stamps, Vec::new()));
    }

    let workers = top_dirs
        .len()
        .min(
            thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(1),
        )
        .clamp(1, MAX_MIRROR_WALK_WORKERS);
    let mut dirs = top_dirs.clone();
    if workers == 1 {
        for dir in &top_dirs {
            collect_mirror_tree(root, dir, &mut dirs, &mut stamps)?;
        }
        return Ok((stamps, dirs));
    }

    let mut buckets = (0..workers).map(|_| Vec::new()).collect::<Vec<_>>();
    for (index, dir) in top_dirs.into_iter().enumerate() {
        buckets[index % workers].push(dir);
    }

    let partials = thread::scope(|scope| {
        let handles = buckets
            .into_iter()
            .map(|bucket| {
                scope.spawn(move || {
                    let mut local_stamps = BTreeMap::new();
                    let mut local_dirs = Vec::new();
                    for dir in bucket {
                        collect_mirror_tree(root, &dir, &mut local_dirs, &mut local_stamps)?;
                    }
                    Ok::<_, RepositoryError>((local_stamps, local_dirs))
                })
            })
            .collect::<Vec<_>>();
        let mut results = Vec::with_capacity(handles.len());
        for handle in handles {
            let result = handle
                .join()
                .map_err(|_| RepositoryError::new("mirror walk worker panicked"))??;
            results.push(result);
        }
        Ok::<_, RepositoryError>(results)
    })?;

    for (local_stamps, local_dirs) in partials {
        stamps.extend(local_stamps);
        dirs.extend(local_dirs);
    }
    Ok((stamps, dirs))
}

fn collect_mirror_tree(
    root: &Path,
    current: &Path,
    directories: &mut Vec<PathBuf>,
    stamps: &mut BTreeMap<PathBuf, Option<FileStamp>>,
) -> Result<(), RepositoryError> {
    let entries = match fs::read_dir(current) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            directories.push(path.clone());
            collect_mirror_tree(root, &path, directories, stamps)?;
        } else if let Ok(relative) = path.strip_prefix(root) {
            let stamp = entry.metadata().ok().and_then(|meta| file_stamp(&meta));
            stamps.insert(relative.to_path_buf(), stamp);
        }
    }
    Ok(())
}

fn absolute(path: &Path) -> Result<PathBuf, RepositoryError> {
    if path.is_absolute() {
        return Ok(clean(path));
    }
    std::env::current_dir()
        .map(|current| clean(&current.join(path)))
        .map_err(RepositoryError::from)
}

fn clean(path: &Path) -> PathBuf {
    crate::config::clean_path(path)
}
