use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::FactRecord;
use crate::fast_hash::{FastHashMap, FastHashSet};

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
        let known: FastHashSet<&str> = known_paths.iter().copied().collect();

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

        let total_nodes: usize = file_topologies
            .iter()
            .map(|(_, data)| data.nodes.len())
            .sum();
        let (nodes_shards, references_shards, unresolved_shards, forward_lists, reverse_edges) = {
            let mut ownership = FastHashMap::<&str, &str>::with_capacity_and_hasher(
                total_nodes,
                Default::default(),
            );
            for (path, data) in &file_topologies {
                for id in &data.nodes {
                    ownership.insert(id.as_str(), *path);
                }
            }
            for (path, ids) in shared {
                if known.contains(path.as_str()) {
                    for id in ids {
                        ownership.insert(id.as_str(), path.as_str());
                    }
                }
            }
            let mut references = FastHashMap::<&str, Vec<&str>>::default();
            let mut unresolved = FastHashMap::<&str, Vec<&str>>::default();
            let mut forward_lists: Vec<Vec<String>> = vec![Vec::new(); file_topologies.len()];
            let mut reverse_edges = Vec::<(String, String)>::new();
            for (index, (path, data)) in file_topologies.iter().enumerate() {
                let mut seen_forward = FastHashSet::<&str>::default();
                for target in &data.referenced_nodes {
                    references.entry(target.as_str()).or_default().push(*path);
                    if let Some(&owner) = ownership.get(target.as_str())
                        && owner != *path
                        && seen_forward.insert(owner)
                    {
                        forward_lists[index].push(owner.to_owned());
                        reverse_edges.push(((*path).to_owned(), owner.to_owned()));
                    }
                }
                for candidate in &data.unresolved_candidates {
                    unresolved
                        .entry(candidate.as_str())
                        .or_default()
                        .push(*path);
                }
            }
            let nodes_shards = write_shards(self, ownership)?;
            let references_shards = write_sorted_set_shards(self, references)?;
            let unresolved_shards = write_sorted_set_shards(self, unresolved)?;
            (
                nodes_shards,
                references_shards,
                unresolved_shards,
                forward_lists,
                reverse_edges,
            )
        };

        let edge_count = reverse_edges.len();
        let mut topology = HashMap::<String, FileTopology>::with_capacity(file_topologies.len());
        for ((path, mut data), forward) in file_topologies.into_iter().zip(forward_lists) {
            data.forward.extend(forward);
            topology.insert(path.to_owned(), data);
        }
        for (from, to) in reverse_edges {
            if let Some(target) = topology.get_mut(&to) {
                target.reverse.insert(from);
            }
        }
        let file_count = topology.len();
        let files_shards = write_shards(self, topology)?;
        let shared_shards =
            write_shards(self, shared.iter().map(|(path, ids)| (path.as_str(), ids)))?;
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

struct SortedMap<'a, K, V>(&'a [(K, V)]);

impl<K: serde::Serialize, V: serde::Serialize> serde::Serialize for SortedMap<'_, K, V> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.iter().map(|(k, v)| (k, v)))
    }
}

type SetBucket<'a> = Vec<(&'a str, Vec<&'a str>)>;

fn write_sorted_set_shards<'a>(
    store: &Store,
    values: impl IntoIterator<Item = (&'a str, Vec<&'a str>)>,
) -> Result<BTreeMap<u8, String>, StorageError> {
    let mut buckets: Vec<SetBucket<'a>> = (0..256).map(|_| Vec::new()).collect();
    for (key, value) in values {
        buckets[shard(key) as usize].push((key, value));
    }
    let mut partitions: Vec<(u8, SetBucket<'a>)> = buckets
        .into_iter()
        .enumerate()
        .filter_map(|(part, items)| (!items.is_empty()).then_some((part as u8, items)))
        .collect();
    let started = crate::perf::start();
    let workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .min(8)
        .min(partitions.len())
        .max(1);
    let partition_count = partitions.len();
    let ids = if workers == 1 {
        partitions
            .into_iter()
            .map(|(part, mut data)| {
                data.sort_unstable_by(|left, right| left.0.cmp(right.0));
                for (_, values) in &mut data {
                    values.sort_unstable();
                    values.dedup();
                }
                store
                    .write_index_object(&SortedMap(&data))
                    .map(|id| (part, id))
            })
            .collect::<Result<Vec<_>, _>>()?
    } else {
        let per_worker = partition_count.div_ceil(workers);
        std::thread::scope(|scope| {
            let handles = partitions
                .chunks_mut(per_worker)
                .map(|slice| {
                    scope.spawn(move || {
                        slice
                            .iter_mut()
                            .map(|(part, data)| {
                                data.sort_unstable_by(|left, right| left.0.cmp(right.0));
                                for (_, values) in data.iter_mut() {
                                    values.sort_unstable();
                                    values.dedup();
                                }
                                store
                                    .write_index_object(&SortedMap(data))
                                    .map(|id| (*part, id))
                            })
                            .collect::<Result<Vec<_>, StorageError>>()
                    })
                })
                .collect::<Vec<_>>();
            let mut result = Vec::with_capacity(partition_count);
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

pub(super) fn write_shards<K, T>(
    store: &Store,
    values: impl IntoIterator<Item = (K, T)>,
) -> Result<BTreeMap<u8, String>, StorageError>
where
    K: AsRef<str> + Ord + serde::Serialize + Send + Sync,
    T: serde::Serialize + Send + Sync,
{
    let mut buckets: Vec<Vec<(K, T)>> = (0..256).map(|_| Vec::new()).collect();
    for (key, value) in values {
        buckets[shard(key.as_ref()) as usize].push((key, value));
    }
    let mut partitions: Vec<(u8, Vec<(K, T)>)> = buckets
        .into_iter()
        .enumerate()
        .filter_map(|(part, items)| (!items.is_empty()).then_some((part as u8, items)))
        .collect();
    // These are independent immutable CAS objects. Bound parallel writes
    // reduce per-object durability latency without changing any partition
    // bytes, identifiers, or the single snapshot publication boundary.
    let started = crate::perf::start();
    let workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .min(8)
        .min(partitions.len())
        .max(1);
    let ids = if workers == 1 {
        partitions
            .into_iter()
            .map(|(part, mut data)| {
                data.sort_unstable_by(|left, right| left.0.cmp(&right.0));
                data.dedup_by(|left, right| left.0 == right.0);
                store
                    .write_index_object(&SortedMap(&data))
                    .map(|id| (part, id))
            })
            .collect::<Result<Vec<_>, _>>()?
    } else {
        let partition_count = partitions.len();
        let per_worker = partition_count.div_ceil(workers);
        std::thread::scope(|scope| {
            let handles = partitions
                .chunks_mut(per_worker)
                .map(|slice| {
                    scope.spawn(move || {
                        slice
                            .iter_mut()
                            .map(|(part, data)| {
                                data.sort_unstable_by(|left, right| left.0.cmp(&right.0));
                                data.dedup_by(|left, right| left.0 == right.0);
                                store
                                    .write_index_object(&SortedMap(data))
                                    .map(|id| (*part, id))
                            })
                            .collect::<Result<Vec<_>, StorageError>>()
                    })
                })
                .collect::<Vec<_>>();
            let mut result = Vec::with_capacity(partition_count);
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
