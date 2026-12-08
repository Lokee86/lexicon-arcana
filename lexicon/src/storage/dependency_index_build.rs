use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::FactRecord;

use super::analysis::RecordGroups;
use super::dependency_index_model::{FileTopology, IndexRoot, VERSION, language_signature, shard};
use super::dependency_index_parts::{file_records, shared_nodes};
use super::{LanguageEntry, StorageError, Store};

const MAX_BUILD_WORKERS: usize = 8;

impl Store {
    pub(super) fn index_full_language(
        &self,
        entry: &LanguageEntry,
        groups: &RecordGroups<'_>,
    ) -> Result<String, StorageError> {
        self.index_from_records(entry, &groups.owned, &shared_nodes(&groups.shared))
    }

    pub(super) fn index_from_records(
        &self,
        entry: &LanguageEntry,
        groups: &BTreeMap<String, Vec<&FactRecord>>,
        shared: &BTreeMap<String, BTreeSet<String>>,
    ) -> Result<String, StorageError> {
        let started = crate::perf::start();
        let known_paths: Vec<&str> = entry
            .files
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        let known: HashSet<&str> = known_paths.iter().copied().collect();

        // Extract per-file topologies in parallel across known files.
        let file_topologies: Vec<(&str, FileTopology)> = {
            let workers = std::thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(1)
                .min(MAX_BUILD_WORKERS)
                .min(known_paths.len())
                .max(1);
            if workers <= 1 {
                known_paths
                    .iter()
                    .map(|&path| {
                        let data = groups
                            .get(path)
                            .map_or_else(FileTopology::default, |records| file_records(records));
                        (path, data)
                    })
                    .collect()
            } else {
                let chunk_size = known_paths.len().div_ceil(workers);
                std::thread::scope(|scope| {
                    let handles = known_paths
                        .chunks(chunk_size)
                        .map(|chunk| {
                            scope.spawn(move || {
                                chunk
                                    .iter()
                                    .map(|&path| {
                                        let data = groups
                                            .get(path)
                                            .map_or_else(FileTopology::default, |records| {
                                                file_records(records)
                                            });
                                        (path, data)
                                    })
                                    .collect::<Vec<_>>()
                            })
                        })
                        .collect::<Vec<_>>();
                    let mut out = Vec::with_capacity(known_paths.len());
                    for handle in handles {
                        out.extend(handle.join().map_err(|_| {
                            StorageError::Materialization(
                                "dependency-index topology builder panicked".into(),
                            )
                        })?);
                    }
                    Ok::<_, StorageError>(out)
                })?
            }
        };

        let mut topology = HashMap::<String, FileTopology>::with_capacity(file_topologies.len());
        let mut ownership = HashMap::<String, String>::with_capacity(
            file_topologies
                .iter()
                .map(|(_, data)| data.nodes.len())
                .sum(),
        );
        for (path, data) in file_topologies {
            for id in &data.nodes {
                ownership.insert(id.clone(), path.to_owned());
            }
            topology.insert(path.to_owned(), data);
        }
        for (path, ids) in shared {
            if known.contains(path.as_str()) {
                for id in ids {
                    ownership.insert(id.clone(), path.clone());
                }
            }
        }
        let mut references = HashMap::<String, BTreeSet<String>>::new();
        let mut unresolved = HashMap::<String, BTreeSet<String>>::new();
        let mut edges = Vec::<(String, String)>::new();
        for (path, data) in &mut topology {
            for target in &data.referenced_nodes {
                references
                    .entry(target.clone())
                    .or_default()
                    .insert(path.clone());
                if let Some(owner) = ownership.get(target)
                    && owner != path
                    && data.forward.insert(owner.clone())
                {
                    edges.push((path.clone(), owner.clone()));
                }
            }
            for candidate in &data.unresolved_candidates {
                unresolved
                    .entry(candidate.clone())
                    .or_default()
                    .insert(path.clone());
            }
        }
        let edge_count = edges.len();
        for (from, to) in edges {
            if let Some(target) = topology.get_mut(&to) {
                target.reverse.insert(from);
            }
        }
        let file_count = topology.len();
        let files_shards = write_shards(self, topology)?;
        let nodes_shards = write_shards(self, ownership)?;
        let references_shards = write_shards(self, references)?;
        let unresolved_shards = write_shards(self, unresolved)?;
        let shared_shards = write_shards(self, shared.clone())?;
        let root = IndexRoot {
            version: VERSION,
            language_signature: language_signature(entry)?,
            files: files_shards,
            nodes: nodes_shards,
            references: references_shards,
            unresolved: unresolved_shards,
            shared_paths: shared_shards,
        };
        let index_id = self.write_index_object(&root)?;
        if let Some(started) = started {
            crate::perf::emit(
                "scan.dependency_index_build",
                started.elapsed(),
                &[
                    ("files", file_count as u64),
                    ("cross_file_edges", edge_count as u64),
                    (
                        "partitions",
                        (root.files.len()
                            + root.nodes.len()
                            + root.references.len()
                            + root.unresolved.len()
                            + root.shared_paths.len()) as u64,
                    ),
                    ("fact_object_reads", 0),
                ],
            );
        }
        Ok(index_id)
    }
}

pub(super) fn write_shards<T: serde::Serialize + Sync>(
    store: &Store,
    values: impl IntoIterator<Item = (String, T)>,
) -> Result<BTreeMap<u8, String>, StorageError> {
    let mut partitions = BTreeMap::<u8, BTreeMap<String, T>>::new();
    for (key, value) in values {
        partitions
            .entry(shard(&key))
            .or_default()
            .insert(key, value);
    }
    // These are independent immutable CAS objects. Bound parallel writes
    // reduce per-object durability latency without changing any partition
    // bytes, identifiers, or the single snapshot publication boundary.
    let started = crate::perf::start();
    let partitions = partitions.into_iter().collect::<Vec<_>>();
    let workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .min(8)
        .min(partitions.len())
        .max(1);
    let ids = if workers == 1 {
        partitions
            .into_iter()
            .map(|(part, data)| store.write_index_object(&data).map(|id| (part, id)))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        let per_worker = partitions.len().div_ceil(workers);
        std::thread::scope(|scope| {
            let handles = partitions
                .chunks(per_worker)
                .map(|slice| {
                    scope.spawn(move || {
                        slice
                            .iter()
                            .map(|(part, data)| {
                                store.write_index_object(data).map(|id| (*part, id))
                            })
                            .collect::<Result<Vec<_>, StorageError>>()
                    })
                })
                .collect::<Vec<_>>();
            let mut result = Vec::with_capacity(partitions.len());
            for handle in handles {
                result.extend(handle.join().map_err(|_| {
                    StorageError::Materialization(
                        "immutable dependency-index writer panicked".into(),
                    )
                })??);
            }
            Ok::<_, StorageError>(result)
        })?
    };
    if let Some(started) = started {
        crate::perf::emit(
            "scan.dependency_index_shards",
            started.elapsed(),
            &[
                ("partitions", ids.len() as u64),
                ("workers", workers as u64),
            ],
        );
    }
    Ok(ids.into_iter().collect())
}
