use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;

use atomicwrites::{AllowOverwrite, AtomicFile};
use sha2::{Digest, Sha256};

use crate::Change;
use crate::languages::for_path;
use crate::scan::python_config::project_analysis_config;

use super::mirror_stat::{FileStamp, RACY_WINDOW_NS, file_stamp, now_ns};
use super::walk::relevant_files_with_stamps;
use super::{IgnorePolicy, RepositoryError};

pub(crate) const SOURCE_STATE_FILE: &str = "source-state-v1";
const MAGIC: &[u8; 8] = b"LEXSRC01";
const MAX_HASH_WORKERS: usize = 16;
const HASH_CHUNK_SIZE: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourceStateEntry {
    pub(crate) stamp: FileStamp,
    pub(crate) content_id: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceState {
    pub(crate) recorded_at_ns: u128,
    pub(crate) state_digest: String,
    pub(crate) pyproject_config: String,
    pub(crate) entries: BTreeMap<String, SourceStateEntry>,
}

#[derive(Debug, Clone)]
pub(crate) struct SourceScan {
    pub(crate) state: SourceState,
    pub(crate) present_languages: Vec<String>,
    pub(crate) changes: Vec<Change>,
    pub(crate) clean_against_previous: bool,
    pub(crate) pyproject_config_unchanged: bool,
}

impl SourceState {
    pub(crate) fn load(path: &Path) -> Option<Self> {
        let data = fs::read(path).ok()?;
        decode(&data)
    }

    pub(crate) fn save(&self, path: &Path) -> Result<(), RepositoryError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let encoded = encode(self);
        AtomicFile::new(path, AllowOverwrite)
            .write(|file| file.write_all(&encoded))
            .map_err(|error| RepositoryError::new(format!("write source state: {error}")))?;
        Ok(())
    }

    pub(crate) fn scan(
        repository: &Path,
        previous: Option<&SourceState>,
    ) -> Result<SourceScan, RepositoryError> {
        let total_started = crate::perf::start();
        let repository = absolute(repository)?;
        let policy = IgnorePolicy::load(&repository)?;

        let discovery_started = crate::perf::start();
        let discovered = relevant_files_with_stamps(&repository, &repository, &policy)?;
        if let Some(discovery_started) = discovery_started {
            crate::perf::emit(
                "scan.source_discovery",
                discovery_started.elapsed(),
                &[("discovered_files", discovered.len() as u64)],
            );
        }

        let mut present_languages = BTreeSet::new();
        let mut entries = BTreeMap::new();
        let mut to_hash: Vec<(String, PathBuf, Option<FileStamp>)> = Vec::new();
        let mut stat_skips = 0_u64;

        for (relative, (full_path, stamp)) in discovered {
            let normalized = relative.to_string_lossy().replace('\\', "/");
            present_languages.extend(for_path(&normalized));
            if let (Some(prev), Some(current_stamp)) = (previous, stamp)
                && let Some(prev_entry) = prev.entries.get(&normalized)
                && prev_entry.stamp == current_stamp
                && current_stamp.mtime_ns.saturating_add(RACY_WINDOW_NS) <= prev.recorded_at_ns
            {
                entries.insert(normalized, *prev_entry);
                stat_skips += 1;
                continue;
            }
            to_hash.push((normalized, full_path, stamp));
        }

        let hash_started = crate::perf::start();
        let hashed_count = to_hash.len() as u64;
        let hashed = hash_files_parallel(&to_hash)?;
        for (normalized, entry) in hashed {
            entries.insert(normalized, entry);
        }
        if let Some(hash_started) = hash_started {
            crate::perf::emit(
                "scan.source_hash",
                hash_started.elapsed(),
                &[("hashed_files", hashed_count), ("stat_skips", stat_skips)],
            );
        }

        let pyproject_config = resolve_pyproject_config(&repository, &entries, previous);
        let state_digest = compute_state_digest(&entries);
        let state = SourceState {
            recorded_at_ns: now_ns(),
            state_digest,
            pyproject_config,
            entries,
        };

        let (changes, clean_against_previous, pyproject_config_unchanged) = match previous {
            Some(prev) => {
                let changes = if prev.state_digest == state.state_digest {
                    Vec::new()
                } else {
                    diff_entries(&prev.entries, &state.entries)
                };
                let clean = changes.is_empty();
                let py_unchanged = is_pyproject_modified(&changes)
                    && prev.pyproject_config == state.pyproject_config;
                (changes, clean, py_unchanged)
            }
            None => (Vec::new(), false, false),
        };

        if let Some(total_started) = total_started {
            crate::perf::emit(
                "scan.source_inventory",
                total_started.elapsed(),
                &[
                    ("discovered_files", state.entries.len() as u64),
                    ("stat_skips", stat_skips),
                    ("hashed_files", hashed_count),
                    ("changed_files", changes.len() as u64),
                ],
            );
        }

        Ok(SourceScan {
            state,
            present_languages: present_languages.into_iter().collect(),
            changes,
            clean_against_previous,
            pyproject_config_unchanged,
        })
    }

    pub(crate) fn language_hashes(&self, language: &str) -> BTreeMap<String, (String, u64)> {
        let mut out = BTreeMap::new();
        for (path, entry) in &self.entries {
            if for_path(path).iter().any(|candidate| candidate == language) {
                let mut hex = String::with_capacity(7 + 64);
                hex.push_str("sha256:");
                for byte in entry.content_id {
                    use std::fmt::Write;
                    let _ = write!(&mut hex, "{byte:02x}");
                }
                out.insert(path.clone(), (hex, entry.stamp.size));
            }
        }
        out
    }

    pub(crate) fn scan_paths(
        repository: &Path,
        previous: &SourceState,
        paths: &[PathBuf],
    ) -> Result<SourceScan, RepositoryError> {
        let repository = absolute(repository)?;
        let policy = IgnorePolicy::load(&repository)?;
        let mut entries = previous.entries.clone();

        let mut to_hash: Vec<(String, PathBuf, Option<FileStamp>)> = Vec::new();
        for raw in paths {
            let relative = relative_path(&repository, raw)?;
            if relative.as_os_str().is_empty() {
                continue;
            }
            let normalized = relative.to_string_lossy().replace('\\', "/");
            let full = repository.join(&relative);
            let metadata = match fs::symlink_metadata(&full) {
                Ok(meta) => meta,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    entries.remove(&normalized);
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            if metadata.file_type().is_dir() {
                // Directory events fall back to a full scan so nested additions/deletions
                // cannot be missed.
                return Self::scan(&repository, Some(previous));
            }
            if !metadata.file_type().is_file() || policy.ignored(&full, false) {
                entries.remove(&normalized);
                continue;
            }
            to_hash.push((normalized, full, file_stamp(&metadata)));
        }

        for (normalized, entry) in hash_files_parallel(&to_hash)? {
            entries.insert(normalized, entry);
        }

        let mut present_languages = BTreeSet::new();
        for path in entries.keys() {
            present_languages.extend(for_path(path));
        }

        let pyproject_config = resolve_pyproject_config(&repository, &entries, Some(previous));
        let state_digest = compute_state_digest(&entries);
        let state = SourceState {
            recorded_at_ns: now_ns(),
            state_digest,
            pyproject_config,
            entries,
        };
        let changes = if previous.state_digest == state.state_digest {
            Vec::new()
        } else {
            diff_entries(&previous.entries, &state.entries)
        };
        let clean_against_previous = changes.is_empty();
        let pyproject_config_unchanged =
            is_pyproject_modified(&changes) && previous.pyproject_config == state.pyproject_config;

        Ok(SourceScan {
            state,
            present_languages: present_languages.into_iter().collect(),
            changes,
            clean_against_previous,
            pyproject_config_unchanged,
        })
    }
}

fn is_pyproject_modified(changes: &[Change]) -> bool {
    changes
        .iter()
        .any(|change| change.status.starts_with('M') && change.new == "pyproject.toml")
}

fn resolve_pyproject_config(
    repository: &Path,
    entries: &BTreeMap<String, SourceStateEntry>,
    previous: Option<&SourceState>,
) -> String {
    let Some(current_entry) = entries.get("pyproject.toml") else {
        return String::new();
    };
    if let Some(prev) = previous
        && prev
            .entries
            .get("pyproject.toml")
            .is_some_and(|entry| entry.content_id == current_entry.content_id)
    {
        return prev.pyproject_config.clone();
    }
    fs::read(repository.join("pyproject.toml"))
        .map(|bytes| project_analysis_config(&bytes))
        .unwrap_or_default()
}

fn hash_files_parallel(
    items: &[(String, PathBuf, Option<FileStamp>)],
) -> Result<Vec<(String, SourceStateEntry)>, RepositoryError> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let workers = thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .min(MAX_HASH_WORKERS)
        .min(items.len())
        .max(1);
    if workers == 1 || items.len() <= HASH_CHUNK_SIZE {
        return items.iter().map(hash_one).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    thread::scope(|scope| {
        let handles = (0..workers)
            .map(|_| {
                let next = &next;
                scope.spawn(move || {
                    let mut local = Vec::new();
                    loop {
                        let start =
                            next.fetch_add(HASH_CHUNK_SIZE, std::sync::atomic::Ordering::Relaxed);
                        if start >= items.len() {
                            break;
                        }
                        let end = (start + HASH_CHUNK_SIZE).min(items.len());
                        for item in &items[start..end] {
                            local.push(hash_one(item)?);
                        }
                    }
                    Ok::<_, RepositoryError>(local)
                })
            })
            .collect::<Vec<_>>();
        let mut out = Vec::with_capacity(items.len());
        for handle in handles {
            let part = handle
                .join()
                .map_err(|_| RepositoryError::new("source hashing worker panicked"))??;
            out.extend(part);
        }
        Ok(out)
    })
}

fn hash_one(
    (normalized, path, stamp): &(String, PathBuf, Option<FileStamp>),
) -> Result<(String, SourceStateEntry), RepositoryError> {
    let bytes = fs::read(path)?;
    let actual_stamp = stamp
        .or_else(|| fs::symlink_metadata(path).ok().and_then(|m| file_stamp(&m)))
        .unwrap_or(FileStamp {
            size: bytes.len() as u64,
            mtime_ns: 0,
        });
    let digest: [u8; 32] = Sha256::digest(&bytes).into();
    Ok((
        normalized.clone(),
        SourceStateEntry {
            stamp: FileStamp {
                size: bytes.len() as u64,
                mtime_ns: actual_stamp.mtime_ns,
            },
            content_id: digest,
        },
    ))
}

fn compute_state_digest(entries: &BTreeMap<String, SourceStateEntry>) -> String {
    let mut hasher = Sha256::new();
    for (path, entry) in entries {
        hasher.update(path.as_bytes());
        hasher.update([0]);
        hasher.update(entry.content_id);
        hasher.update(b"\n");
    }
    format!("sha256:{:x}", hasher.finalize())
}

fn diff_entries(
    previous: &BTreeMap<String, SourceStateEntry>,
    current: &BTreeMap<String, SourceStateEntry>,
) -> Vec<Change> {
    let mut added: Vec<(&str, [u8; 32])> = Vec::new();
    let mut deleted: Vec<(&str, [u8; 32])> = Vec::new();
    let mut changes: Vec<Change> = Vec::new();

    for (path, cur) in current {
        match previous.get(path) {
            None => added.push((path.as_str(), cur.content_id)),
            Some(prev) if prev.content_id != cur.content_id => {
                changes.push(Change {
                    status: "M".into(),
                    old: String::new(),
                    new: path.clone(),
                });
            }
            Some(_) => {}
        }
    }
    for (path, prev) in previous {
        if !current.contains_key(path) {
            deleted.push((path.as_str(), prev.content_id));
        }
    }

    if !added.is_empty() && !deleted.is_empty() {
        let mut added_counts: HashMap<[u8; 32], usize> = HashMap::new();
        for (_, cid) in &added {
            *added_counts.entry(*cid).or_default() += 1;
        }
        let mut deleted_by_cid: HashMap<[u8; 32], Vec<&str>> = HashMap::new();
        for &(path, cid) in &deleted {
            deleted_by_cid.entry(cid).or_default().push(path);
        }
        let mut paired_deleted: BTreeSet<&str> = BTreeSet::new();
        let mut paired_added: BTreeSet<&str> = BTreeSet::new();
        for &(add_path, cid) in &added {
            if added_counts.get(&cid) == Some(&1)
                && let Some(del_paths) = deleted_by_cid.get(&cid)
                && del_paths.len() == 1
            {
                let del_path = del_paths[0];
                paired_deleted.insert(del_path);
                paired_added.insert(add_path);
                changes.push(Change {
                    status: "R100".into(),
                    old: del_path.to_owned(),
                    new: add_path.to_owned(),
                });
            }
        }
        for &(add_path, _) in &added {
            if !paired_added.contains(add_path) {
                changes.push(Change {
                    status: "A".into(),
                    old: String::new(),
                    new: add_path.to_owned(),
                });
            }
        }
        for &(del_path, _) in &deleted {
            if !paired_deleted.contains(del_path) {
                changes.push(Change {
                    status: "D".into(),
                    old: del_path.to_owned(),
                    new: String::new(),
                });
            }
        }
    } else {
        for &(add_path, _) in &added {
            changes.push(Change {
                status: "A".into(),
                old: String::new(),
                new: add_path.to_owned(),
            });
        }
        for &(del_path, _) in &deleted {
            changes.push(Change {
                status: "D".into(),
                old: del_path.to_owned(),
                new: String::new(),
            });
        }
    }

    changes.sort_by(|left, right| {
        left.new
            .cmp(&right.new)
            .then_with(|| left.old.cmp(&right.old))
            .then_with(|| left.status.cmp(&right.status))
    });
    changes
}

fn encode(state: &SourceState) -> Vec<u8> {
    let mut out = Vec::with_capacity(128 + state.entries.len() * 88);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&state.recorded_at_ns.to_le_bytes());
    write_str(&mut out, &state.state_digest);
    write_str(&mut out, &state.pyproject_config);
    out.extend_from_slice(&(state.entries.len() as u32).to_le_bytes());
    for (path, entry) in &state.entries {
        write_str(&mut out, path);
        out.extend_from_slice(&entry.stamp.size.to_le_bytes());
        out.extend_from_slice(&entry.stamp.mtime_ns.to_le_bytes());
        out.extend_from_slice(&entry.content_id);
    }
    out
}

fn decode(data: &[u8]) -> Option<SourceState> {
    let mut cursor = 0;
    if data.get(0..8)? != MAGIC {
        return None;
    }
    cursor += 8;
    let recorded_at_ns = read_u128(data, &mut cursor)?;
    let state_digest = read_str(data, &mut cursor)?;
    let pyproject_config = read_str(data, &mut cursor)?;
    let count = read_u32(data, &mut cursor)? as usize;
    let mut entries = BTreeMap::new();
    for _ in 0..count {
        let path = read_str(data, &mut cursor)?;
        let size = read_u64(data, &mut cursor)?;
        let mtime_ns = read_u128(data, &mut cursor)?;
        let slice = data.get(cursor..cursor + 32)?;
        cursor += 32;
        let mut content_id = [0u8; 32];
        content_id.copy_from_slice(slice);
        entries.insert(
            path,
            SourceStateEntry {
                stamp: FileStamp { size, mtime_ns },
                content_id,
            },
        );
    }
    if cursor != data.len() {
        return None;
    }
    Some(SourceState {
        recorded_at_ns,
        state_digest,
        pyproject_config,
        entries,
    })
}

fn write_str(out: &mut Vec<u8>, value: &str) {
    let bytes = value.as_bytes();
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}

fn read_str(data: &[u8], cursor: &mut usize) -> Option<String> {
    let len = read_u32(data, cursor)? as usize;
    let slice = data.get(*cursor..*cursor + len)?;
    *cursor += len;
    String::from_utf8(slice.to_vec()).ok()
}

fn read_u32(data: &[u8], cursor: &mut usize) -> Option<u32> {
    let slice = data.get(*cursor..*cursor + 4)?;
    *cursor += 4;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

fn read_u64(data: &[u8], cursor: &mut usize) -> Option<u64> {
    let slice = data.get(*cursor..*cursor + 8)?;
    *cursor += 8;
    Some(u64::from_le_bytes(slice.try_into().ok()?))
}

fn read_u128(data: &[u8], cursor: &mut usize) -> Option<u128> {
    let slice = data.get(*cursor..*cursor + 16)?;
    *cursor += 16;
    Some(u128::from_le_bytes(slice.try_into().ok()?))
}

fn absolute(path: &Path) -> Result<PathBuf, RepositoryError> {
    if path.is_absolute() {
        return Ok(crate::config::clean_path(path));
    }
    Ok(crate::config::clean_path(
        &std::env::current_dir()?.join(path),
    ))
}

fn relative_path(root: &Path, path: &Path) -> Result<PathBuf, RepositoryError> {
    if path.is_absolute() {
        let cleaned = crate::config::clean_path(path);
        cleaned
            .strip_prefix(root)
            .map(Path::to_path_buf)
            .map_err(|_| {
                RepositoryError::new(format!(
                    "path {} is outside repository {}",
                    path.display(),
                    root.display()
                ))
            })
    } else {
        Ok(crate::config::clean_path(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_encode_decode_preserves_source_state() {
        let mut entries = BTreeMap::new();
        entries.insert(
            "src/a.py".into(),
            SourceStateEntry {
                stamp: FileStamp {
                    size: 42,
                    mtime_ns: 1_700_000_000_000_000_000,
                },
                content_id: [0xAB; 32],
            },
        );
        let state = SourceState {
            recorded_at_ns: 1_700_000_005_000_000_000,
            state_digest: compute_state_digest(&entries),
            pyproject_config: "[project]\nname = \"demo\"\n".into(),
            entries,
        };
        let encoded = encode(&state);
        let decoded = decode(&encoded).expect("decode source state");
        assert_eq!(decoded, state);
    }

    #[test]
    fn diff_detects_add_modify_delete_and_unique_rename() {
        let mut prev = BTreeMap::new();
        prev.insert(
            "keep.py".into(),
            SourceStateEntry {
                stamp: FileStamp {
                    size: 1,
                    mtime_ns: 1,
                },
                content_id: [1; 32],
            },
        );
        prev.insert(
            "mod.py".into(),
            SourceStateEntry {
                stamp: FileStamp {
                    size: 1,
                    mtime_ns: 1,
                },
                content_id: [2; 32],
            },
        );
        prev.insert(
            "old_name.py".into(),
            SourceStateEntry {
                stamp: FileStamp {
                    size: 1,
                    mtime_ns: 1,
                },
                content_id: [3; 32],
            },
        );
        prev.insert(
            "gone.py".into(),
            SourceStateEntry {
                stamp: FileStamp {
                    size: 1,
                    mtime_ns: 1,
                },
                content_id: [4; 32],
            },
        );

        let mut cur = BTreeMap::new();
        cur.insert("keep.py".into(), prev["keep.py"]);
        cur.insert(
            "mod.py".into(),
            SourceStateEntry {
                stamp: FileStamp {
                    size: 2,
                    mtime_ns: 2,
                },
                content_id: [20; 32],
            },
        );
        cur.insert("new_name.py".into(), prev["old_name.py"]);
        cur.insert(
            "added.py".into(),
            SourceStateEntry {
                stamp: FileStamp {
                    size: 3,
                    mtime_ns: 3,
                },
                content_id: [5; 32],
            },
        );

        let changes = diff_entries(&prev, &cur);
        assert!(changes.contains(&Change {
            status: "M".into(),
            old: String::new(),
            new: "mod.py".into(),
        }));
        assert!(changes.contains(&Change {
            status: "R100".into(),
            old: "old_name.py".into(),
            new: "new_name.py".into(),
        }));
        assert!(changes.contains(&Change {
            status: "A".into(),
            old: String::new(),
            new: "added.py".into(),
        }));
        assert!(changes.contains(&Change {
            status: "D".into(),
            old: "gone.py".into(),
            new: String::new(),
        }));
        assert_eq!(changes.len(), 4);
    }
}
