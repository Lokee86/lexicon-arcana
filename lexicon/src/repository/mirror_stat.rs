use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use atomicwrites::{AllowOverwrite, AtomicFile};

const MAGIC: &[u8; 8] = b"LEXSTAT1";
pub(crate) const RACY_WINDOW_NS: u128 = 2_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileStamp {
    pub(crate) size: u64,
    pub(crate) mtime_ns: u128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MirrorStatEntry {
    pub(crate) src: FileStamp,
    pub(crate) dst: FileStamp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MirrorStatCache {
    pub(crate) recorded_at_ns: u128,
    pub(crate) committed_head: String,
    pub(crate) git_index: Option<FileStamp>,
    pub(crate) entries: BTreeMap<PathBuf, MirrorStatEntry>,
}

impl MirrorStatCache {
    pub(crate) fn load(path: &Path) -> Option<Self> {
        let data = fs::read(path).ok()?;
        decode(&data)
    }

    pub(crate) fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let encoded = encode(self);
        AtomicFile::new(path, AllowOverwrite)
            .write(|file| file.write_all(&encoded))
            .map_err(std::io::Error::other)?;
        Ok(())
    }

    pub(crate) fn is_entry_clean(&self, relative: &Path, src: FileStamp, dst: FileStamp) -> bool {
        let Some(entry) = self.entries.get(relative) else {
            return false;
        };
        if entry.src != src || entry.dst != dst {
            return false;
        }
        // Racy-stat guard: edits occurring within RACY_WINDOW_NS of the last
        // recorded scan timestamp fall back to byte comparison.
        src.mtime_ns.saturating_add(RACY_WINDOW_NS) <= self.recorded_at_ns
            && dst.mtime_ns.saturating_add(RACY_WINDOW_NS) <= self.recorded_at_ns
    }

    pub(crate) fn matches_committed_state(
        &self,
        expected_head: &str,
        current_git_index: Option<FileStamp>,
    ) -> bool {
        !expected_head.is_empty()
            && self.committed_head == expected_head
            && current_git_index.is_some()
            && self.git_index == current_git_index
    }
}

pub(crate) fn now_ns() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos())
}

pub(crate) fn file_stamp(metadata: &fs::Metadata) -> Option<FileStamp> {
    let modified = metadata.modified().ok()?;
    let mtime_ns = modified.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    Some(FileStamp {
        size: metadata.len(),
        mtime_ns,
    })
}

pub(crate) fn path_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() {
        return None;
    }
    file_stamp(&metadata)
}

fn encode(cache: &MirrorStatCache) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + cache.entries.len() * 80);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&cache.recorded_at_ns.to_le_bytes());
    let head = cache.committed_head.as_bytes();
    out.extend_from_slice(&(head.len() as u32).to_le_bytes());
    out.extend_from_slice(head);
    match cache.git_index {
        Some(stamp) => {
            out.push(1);
            out.extend_from_slice(&stamp.size.to_le_bytes());
            out.extend_from_slice(&stamp.mtime_ns.to_le_bytes());
        }
        None => out.push(0),
    }
    out.extend_from_slice(&(cache.entries.len() as u32).to_le_bytes());
    for (relative, entry) in &cache.entries {
        let normalized = relative.to_string_lossy().replace('\\', "/");
        let bytes = normalized.as_bytes();
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(bytes);
        out.extend_from_slice(&entry.src.size.to_le_bytes());
        out.extend_from_slice(&entry.src.mtime_ns.to_le_bytes());
        out.extend_from_slice(&entry.dst.size.to_le_bytes());
        out.extend_from_slice(&entry.dst.mtime_ns.to_le_bytes());
    }
    out
}

fn decode(data: &[u8]) -> Option<MirrorStatCache> {
    let mut cursor = 0usize;
    if data.get(cursor..cursor + MAGIC.len())? != MAGIC {
        return None;
    }
    cursor += MAGIC.len();
    let recorded_at_ns = read_u128(data, &mut cursor)?;
    let head_len = read_u32(data, &mut cursor)? as usize;
    let committed_head = std::str::from_utf8(read_slice(data, &mut cursor, head_len)?)
        .ok()?
        .to_owned();
    let has_index = *read_slice(data, &mut cursor, 1)?.first()?;
    let git_index = match has_index {
        0 => None,
        1 => Some(FileStamp {
            size: read_u64(data, &mut cursor)?,
            mtime_ns: read_u128(data, &mut cursor)?,
        }),
        _ => return None,
    };
    let count = read_u32(data, &mut cursor)? as usize;
    let mut entries = BTreeMap::new();
    for _ in 0..count {
        let path_len = read_u32(data, &mut cursor)? as usize;
        let rel = std::str::from_utf8(read_slice(data, &mut cursor, path_len)?).ok()?;
        let src = FileStamp {
            size: read_u64(data, &mut cursor)?,
            mtime_ns: read_u128(data, &mut cursor)?,
        };
        let dst = FileStamp {
            size: read_u64(data, &mut cursor)?,
            mtime_ns: read_u128(data, &mut cursor)?,
        };
        entries.insert(PathBuf::from(rel), MirrorStatEntry { src, dst });
    }
    if cursor != data.len() {
        return None;
    }
    Some(MirrorStatCache {
        recorded_at_ns,
        committed_head,
        git_index,
        entries,
    })
}

fn read_slice<'a>(data: &'a [u8], cursor: &mut usize, len: usize) -> Option<&'a [u8]> {
    let end = cursor.checked_add(len)?;
    let slice = data.get(*cursor..end)?;
    *cursor = end;
    Some(slice)
}

fn read_u32(data: &[u8], cursor: &mut usize) -> Option<u32> {
    let bytes: [u8; 4] = read_slice(data, cursor, 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_u64(data: &[u8], cursor: &mut usize) -> Option<u64> {
    let bytes: [u8; 8] = read_slice(data, cursor, 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(bytes))
}

fn read_u128(data: &[u8], cursor: &mut usize) -> Option<u128> {
    let bytes: [u8; 16] = read_slice(data, cursor, 16)?.try_into().ok()?;
    Some(u128::from_le_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_racy_guard() {
        let mut entries = BTreeMap::new();
        let src = FileStamp {
            size: 42,
            mtime_ns: 10_000_000_000,
        };
        let dst = FileStamp {
            size: 42,
            mtime_ns: 10_500_000_000,
        };
        entries.insert(PathBuf::from("src/lib.rs"), MirrorStatEntry { src, dst });

        let cache = MirrorStatCache {
            recorded_at_ns: 15_000_000_000,
            committed_head: "0123456789abcdef0123456789abcdef01234567".into(),
            git_index: Some(FileStamp {
                size: 128,
                mtime_ns: 14_000_000_000,
            }),
            entries,
        };
        let decoded = decode(&encode(&cache)).expect("decode");
        assert_eq!(decoded, cache);
        assert!(decoded.is_entry_clean(Path::new("src/lib.rs"), src, dst));

        // Within racy window -> must NOT skip.
        let racy = MirrorStatCache {
            recorded_at_ns: dst.mtime_ns + RACY_WINDOW_NS - 1,
            ..cache
        };
        assert!(!racy.is_entry_clean(Path::new("src/lib.rs"), src, dst));
    }
}
