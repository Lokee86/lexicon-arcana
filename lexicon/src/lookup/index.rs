use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::path::PathBuf;

use atomicwrites::{AllowOverwrite, AtomicFile};

use crate::{NodeRecord, SourceSpan, Store};

use super::query::{is_local_noise_kind, match_rank_fields};
use super::{FindFilter, LookupNode};

const MAGIC: &[u8; 8] = b"LEXLKP02";

pub(super) fn find_in_cached_index(
    store: &Store,
    snapshot_id: &str,
    query: &str,
    filter: &FindFilter,
    limit: usize,
) -> Option<Vec<LookupNode>> {
    let query = query.trim();
    if query.is_empty() || limit == 0 {
        return Some(Vec::new());
    }
    let path = index_path(store, snapshot_id)?;
    let data = fs::read(path).ok()?;
    search_encoded(&data, snapshot_id, query, filter, limit)
}

pub(super) fn save_cached_nodes(
    store: &Store,
    snapshot_id: &str,
    nodes: &BTreeMap<String, LookupNode>,
) {
    let Some(path) = index_path(store, snapshot_id) else {
        return;
    };
    if let Some(parent) = path.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return;
    }
    let encoded = encode(snapshot_id, nodes);
    let _ = AtomicFile::new(path, AllowOverwrite).write(|file| file.write_all(&encoded));
}

fn index_path(store: &Store, snapshot_id: &str) -> Option<PathBuf> {
    let hex = snapshot_id.strip_prefix("sha256:")?;
    if hex.is_empty() || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some(store.root().join("lookup-index").join(format!("{hex}.bin")))
}

fn encode(snapshot_id: &str, nodes: &BTreeMap<String, LookupNode>) -> Vec<u8> {
    let mut lang_table: Vec<&str> = Vec::new();
    let mut lang_ids: HashMap<&str, u16> = HashMap::new();
    let mut kind_table: Vec<&str> = Vec::new();
    let mut kind_ids: HashMap<&str, u16> = HashMap::new();

    for entry in nodes.values() {
        if !lang_ids.contains_key(entry.language.as_str()) {
            let idx = lang_table.len() as u16;
            lang_table.push(entry.language.as_str());
            lang_ids.insert(entry.language.as_str(), idx);
        }
        if !kind_ids.contains_key(entry.node.kind.as_str()) {
            let idx = kind_table.len() as u16;
            kind_table.push(entry.node.kind.as_str());
            kind_ids.insert(entry.node.kind.as_str(), idx);
        }
    }

    let mut out = Vec::with_capacity(128 + nodes.len() * 120);
    out.extend_from_slice(MAGIC);
    write_str(&mut out, snapshot_id);
    out.extend_from_slice(&(lang_table.len() as u16).to_le_bytes());
    for lang in &lang_table {
        write_str(&mut out, lang);
    }
    out.extend_from_slice(&(kind_table.len() as u16).to_le_bytes());
    for kind in &kind_table {
        write_str(&mut out, kind);
    }
    out.extend_from_slice(&(nodes.len() as u32).to_le_bytes());

    for entry in nodes.values() {
        let node = &entry.node;
        out.extend_from_slice(&lang_ids[entry.language.as_str()].to_le_bytes());
        out.extend_from_slice(&kind_ids[node.kind.as_str()].to_le_bytes());
        write_str(&mut out, &node.id);
        write_str(&mut out, &node.name);
        write_str(&mut out, &node.qualified_name);
        write_str(&mut out, &node.path);
        write_opt_str(&mut out, node.owner.as_deref());
        match &node.span {
            Some(span) => {
                if span.path == node.path {
                    out.push(2);
                } else {
                    out.push(1);
                    write_str(&mut out, &span.path);
                }
                out.extend_from_slice(&span.start_line.to_le_bytes());
                out.extend_from_slice(&span.start_column.to_le_bytes());
                out.extend_from_slice(&span.end_line.to_le_bytes());
                out.extend_from_slice(&span.end_column.to_le_bytes());
            }
            None => out.push(0),
        }
    }
    out
}

fn search_encoded(
    data: &[u8],
    expected_snapshot: &str,
    query: &str,
    filter: &FindFilter,
    limit: usize,
) -> Option<Vec<LookupNode>> {
    let mut cursor = 0usize;
    if data.get(cursor..cursor + MAGIC.len())? != MAGIC {
        return None;
    }
    cursor += MAGIC.len();
    let stored_snapshot = read_str(data, &mut cursor)?;
    if stored_snapshot != expected_snapshot {
        return None;
    }

    let lang_count = read_u16(data, &mut cursor)? as usize;
    let mut langs = Vec::with_capacity(lang_count);
    for _ in 0..lang_count {
        langs.push(read_str(data, &mut cursor)?);
    }
    let kind_count = read_u16(data, &mut cursor)? as usize;
    let mut kinds = Vec::with_capacity(kind_count);
    for _ in 0..kind_count {
        kinds.push(read_str(data, &mut cursor)?);
    }

    let lower = query.to_lowercase();
    let lang_filter = filter.language.as_deref().map(str::to_lowercase);
    let kind_filter = filter.kind.as_deref().map(str::to_lowercase);
    let path_filter = filter
        .path
        .as_deref()
        .map(|value| value.replace('\\', "/").to_lowercase());
    let include_locals =
        filter.include_locals || matches!(kind_filter.as_deref(), Some("variable" | "parameter"));

    let lang_allowed: Vec<bool> = langs
        .iter()
        .map(|lang| {
            lang_filter
                .as_deref()
                .is_none_or(|wanted| lang.eq_ignore_ascii_case(wanted))
        })
        .collect();
    let kind_allowed: Vec<bool> = kinds
        .iter()
        .map(|kind| {
            if !include_locals && is_local_noise_kind(kind) {
                return false;
            }
            kind_filter
                .as_deref()
                .is_none_or(|wanted| kind.eq_ignore_ascii_case(wanted))
        })
        .collect();

    let count = read_u32(data, &mut cursor)? as usize;
    let mut matches: Vec<((u8, u8), LookupNode)> = Vec::new();
    for _ in 0..count {
        let lang_idx = read_u16(data, &mut cursor)? as usize;
        let kind_idx = read_u16(data, &mut cursor)? as usize;
        let id = read_str(data, &mut cursor)?;
        let name = read_str(data, &mut cursor)?;
        let qname = read_str(data, &mut cursor)?;
        let path = read_str(data, &mut cursor)?;
        let owner = read_opt_str_ref(data, &mut cursor)?;
        let span_tag = read_u8(data, &mut cursor)?;
        let span_fields = match span_tag {
            0 => None,
            1 => {
                let span_path = read_str(data, &mut cursor)?;
                let sl = read_u64(data, &mut cursor)?;
                let sc = read_u64(data, &mut cursor)?;
                let el = read_u64(data, &mut cursor)?;
                let ec = read_u64(data, &mut cursor)?;
                Some((span_path, sl, sc, el, ec))
            }
            2 => {
                let sl = read_u64(data, &mut cursor)?;
                let sc = read_u64(data, &mut cursor)?;
                let el = read_u64(data, &mut cursor)?;
                let ec = read_u64(data, &mut cursor)?;
                Some((path, sl, sc, el, ec))
            }
            _ => return None,
        };

        if !*lang_allowed.get(lang_idx)? || !*kind_allowed.get(kind_idx)? {
            continue;
        }
        if let Some(wanted_path) = path_filter.as_deref()
            && !contains_ascii_case_insensitive_path(path, wanted_path)
        {
            continue;
        }
        let kind = kinds[kind_idx];
        let Some(rank) = match_rank_fields(qname, name, path, kind, query, &lower) else {
            continue;
        };
        let span = span_fields.map(|(sp, sl, sc, el, ec)| SourceSpan {
            path: sp.to_owned(),
            start_line: sl,
            start_column: sc,
            end_line: el,
            end_column: ec,
        });
        matches.push((
            rank,
            LookupNode {
                language: langs[lang_idx].to_owned(),
                node: NodeRecord {
                    attributes: None,
                    content_id: None,
                    id: id.to_owned(),
                    kind: kind.to_owned(),
                    name: name.to_owned(),
                    owner: owner.map(str::to_owned),
                    path: path.to_owned(),
                    qualified_name: qname.to_owned(),
                    span,
                },
            },
        ));
    }
    if cursor != data.len() {
        return None;
    }

    matches.sort_by(|(left_rank, left), (right_rank, right)| {
        left_rank
            .cmp(right_rank)
            .then_with(|| left.node.qualified_name.cmp(&right.node.qualified_name))
            .then_with(|| left.node.path.cmp(&right.node.path))
            .then_with(|| left.node.id.cmp(&right.node.id))
    });
    Some(
        matches
            .into_iter()
            .take(limit)
            .map(|(_, node)| node)
            .collect(),
    )
}

fn contains_ascii_case_insensitive_path(path: &str, wanted_lower: &str) -> bool {
    if path.is_ascii() && wanted_lower.is_ascii() {
        let needle = wanted_lower.as_bytes();
        let hay = path.as_bytes();
        if needle.is_empty() {
            return true;
        }
        if needle.len() > hay.len() {
            return false;
        }
        return hay.windows(needle.len()).any(|window| {
            window.iter().zip(needle).all(|(&h, &n)| {
                let norm = if h == b'\\' {
                    b'/'
                } else {
                    h.to_ascii_lowercase()
                };
                norm == n
            })
        });
    }
    path.replace('\\', "/")
        .to_lowercase()
        .contains(wanted_lower)
}

fn write_str(out: &mut Vec<u8>, value: &str) {
    let bytes = value.as_bytes();
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}

fn write_opt_str(out: &mut Vec<u8>, value: Option<&str>) {
    match value {
        Some(text) => {
            out.push(1);
            write_str(out, text);
        }
        None => out.push(0),
    }
}

fn read_slice<'a>(data: &'a [u8], cursor: &mut usize, len: usize) -> Option<&'a [u8]> {
    let end = cursor.checked_add(len)?;
    let slice = data.get(*cursor..end)?;
    *cursor = end;
    Some(slice)
}

fn read_u8(data: &[u8], cursor: &mut usize) -> Option<u8> {
    Some(*read_slice(data, cursor, 1)?.first()?)
}

fn read_u16(data: &[u8], cursor: &mut usize) -> Option<u16> {
    let bytes: [u8; 2] = read_slice(data, cursor, 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn read_u32(data: &[u8], cursor: &mut usize) -> Option<u32> {
    let bytes: [u8; 4] = read_slice(data, cursor, 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_u64(data: &[u8], cursor: &mut usize) -> Option<u64> {
    let bytes: [u8; 8] = read_slice(data, cursor, 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(bytes))
}

fn read_str<'a>(data: &'a [u8], cursor: &mut usize) -> Option<&'a str> {
    let len = read_u32(data, cursor)? as usize;
    std::str::from_utf8(read_slice(data, cursor, len)?).ok()
}

fn read_opt_str_ref<'a>(data: &'a [u8], cursor: &mut usize) -> Option<Option<&'a str>> {
    match read_u8(data, cursor)? {
        0 => Some(None),
        1 => Some(Some(read_str(data, cursor)?)),
        _ => None,
    }
}
