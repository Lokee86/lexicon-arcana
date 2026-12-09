use std::collections::BTreeMap;
use std::thread;

use sha2::{Digest, Sha256};

use crate::{LanguageEntry, ScanExecutionError, Store};

use super::model::is_callable;
use super::{Library, Node};

const MAX_NODE_LOAD_WORKERS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileNodeSignatures {
    pub(crate) identity: String,
    pub(crate) callable_spans: String,
}

pub(crate) fn library_from_entry_with_signatures(
    store: &Store,
    entry: &LanguageEntry,
) -> Result<(Library, BTreeMap<String, FileNodeSignatures>), ScanExecutionError> {
    let files = entry.files.as_deref().unwrap_or_default();
    let mut objects: Vec<(&str, Option<&str>)> = files
        .iter()
        .map(|file| (file.object_id.as_str(), Some(file.path.as_str())))
        .collect();
    if !entry.shared_object_id.is_empty() {
        objects.push((&entry.shared_object_id, None));
    }
    let loaded = load_nodes_per_object(store, &objects)?;
    let mut signatures = BTreeMap::new();
    let total_nodes = loaded.iter().map(|(nodes, _)| nodes.len()).sum();
    let mut nodes = Vec::with_capacity(total_nodes);
    for ((_, path), (object_nodes, sig)) in objects.into_iter().zip(loaded) {
        if let (Some(path), Some(sig)) = (path, sig) {
            signatures.insert(path.to_owned(), sig);
        }
        nodes.extend(object_nodes);
    }
    Ok((
        Library {
            language: entry.language.clone(),
            repository: entry.repository.clone(),
            nodes,
        },
        signatures,
    ))
}

pub(crate) fn load_single_object_nodes(
    store: &Store,
    object_id: &str,
) -> Result<Vec<Node>, ScanExecutionError> {
    load_object_nodes(store, object_id)
}

/// Deterministic digests of interstack-relevant node fields for a file object:
/// - `identity`: `(id, kind, name, qualified_name, path)` for all nodes
/// - `callable_spans`: `(id, kind, path, start_line, start_column, end_line, end_column)`
///   for all callable nodes with spans (used by `SourceIndex::owner_at`)
pub(crate) fn node_signatures(nodes: &[Node]) -> FileNodeSignatures {
    let mut entries: Vec<(&str, &str, &str, &str, &str)> = nodes
        .iter()
        .map(|node| {
            (
                node.id.as_str(),
                node.kind.as_str(),
                node.name.as_str(),
                node.qualified_name.as_str(),
                node.path.as_str(),
            )
        })
        .collect();
    entries.sort_unstable();
    let mut hasher = Sha256::new();
    for (id, kind, name, qname, path) in entries {
        hasher.update(id.as_bytes());
        hasher.update([0]);
        hasher.update(kind.as_bytes());
        hasher.update([0]);
        hasher.update(name.as_bytes());
        hasher.update([0]);
        hasher.update(qname.as_bytes());
        hasher.update([0]);
        hasher.update(path.as_bytes());
        hasher.update([1]);
    }
    let identity = format!("sha256:{:x}", hasher.finalize());

    let mut span_entries: Vec<(&str, &str, &str, u64, u64, u64, u64)> = nodes
        .iter()
        .filter_map(|node| {
            let span = node.span.as_ref()?;
            is_callable(&node.kind).then_some((
                node.id.as_str(),
                node.kind.as_str(),
                node.path.as_str(),
                span.start_line,
                span.start_column,
                span.end_line,
                span.end_column,
            ))
        })
        .collect();
    span_entries.sort_unstable();
    let mut span_hasher = Sha256::new();
    for (id, kind, path, sl, sc, el, ec) in span_entries {
        span_hasher.update(id.as_bytes());
        span_hasher.update([0]);
        span_hasher.update(kind.as_bytes());
        span_hasher.update([0]);
        span_hasher.update(path.as_bytes());
        span_hasher.update([0]);
        span_hasher.update(sl.to_le_bytes());
        span_hasher.update(sc.to_le_bytes());
        span_hasher.update(el.to_le_bytes());
        span_hasher.update(ec.to_le_bytes());
        span_hasher.update([1]);
    }
    let callable_spans = format!("sha256:{:x}", span_hasher.finalize());

    FileNodeSignatures {
        identity,
        callable_spans,
    }
}

type LoadedObjectNodes = (Vec<Node>, Option<FileNodeSignatures>);

fn load_nodes_per_object(
    store: &Store,
    objects: &[(&str, Option<&str>)],
) -> Result<Vec<LoadedObjectNodes>, ScanExecutionError> {
    if objects.is_empty() {
        return Ok(Vec::new());
    }
    let workers = objects
        .len()
        .min(
            thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(1),
        )
        .clamp(1, MAX_NODE_LOAD_WORKERS);
    if workers == 1 {
        return objects
            .iter()
            .map(|(object_id, path)| {
                let nodes = load_object_nodes(store, object_id)?;
                let sig = path.map(|_| node_signatures(&nodes));
                Ok((nodes, sig))
            })
            .collect();
    }

    let mut buckets = (0..workers).map(|_| Vec::new()).collect::<Vec<_>>();
    for (index, &(object_id, path)) in objects.iter().enumerate() {
        buckets[index % workers].push((index, object_id, path.is_some()));
    }

    thread::scope(|scope| {
        let handles = buckets
            .into_iter()
            .map(|bucket| {
                scope.spawn(move || {
                    bucket
                        .into_iter()
                        .map(|(index, object_id, want_sig)| {
                            let nodes = load_object_nodes(store, object_id)?;
                            let sig = want_sig.then(|| node_signatures(&nodes));
                            Ok((index, nodes, sig))
                        })
                        .collect::<Result<Vec<_>, ScanExecutionError>>()
                })
            })
            .collect::<Vec<_>>();

        let mut ordered = (0..objects.len())
            .map(|_| None)
            .collect::<Vec<Option<(Vec<Node>, Option<FileNodeSignatures>)>>>();
        for handle in handles {
            let completed = handle
                .join()
                .map_err(|_| ScanExecutionError::new("Interstack node loader panicked"))??;
            for (index, nodes, sig) in completed {
                ordered[index] = Some((nodes, sig));
            }
        }

        ordered
            .into_iter()
            .map(|item| {
                item.ok_or_else(|| ScanExecutionError::new("Interstack node load missing result"))
            })
            .collect()
    })
}

fn load_object_nodes(store: &Store, object_id: &str) -> Result<Vec<Node>, ScanExecutionError> {
    let (_, loaded) = store.load_node_facts(object_id)?;
    Ok(loaded.into_iter().map(Node::from).collect())
}
