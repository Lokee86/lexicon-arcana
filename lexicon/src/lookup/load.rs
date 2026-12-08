use std::collections::BTreeMap;
use std::thread;

use crate::{
    FactObject, FactRecord, LanguageEntry, NodeRecord, SnapshotManifest, StorageError, Store,
};

use super::index::{find_in_cached_index, save_cached_nodes};
use super::{FindFilter, LookupError, LookupNode, SnapshotLookup, StoredEdge, StoredUnresolved};

const MAX_LOOKUP_WORKERS: usize = 16;

struct ObjectJob<'a> {
    entry: &'a LanguageEntry,
    object_id: &'a str,
    expected_file: Option<(&'a str, &'a str)>,
}

enum LoadedObject {
    Full {
        language: String,
        records: Vec<FactRecord>,
    },
    NodesOnly {
        language: String,
        nodes: Vec<NodeRecord>,
    },
}

impl SnapshotLookup {
    pub fn load(store: &Store, snapshot: &str) -> Result<Self, LookupError> {
        Self::load_mode(store, snapshot, true)
    }

    pub fn load_nodes(store: &Store, snapshot: &str) -> Result<Self, LookupError> {
        Self::load_mode(store, snapshot, false)
    }

    /// Fast zero-allocation node search that queries the snapshot-bound flat
    /// lookup index directly when present, falling back to parallel CAS load
    /// (and populating the index) on first lookup for a snapshot.
    pub fn find_fast(
        store: &Store,
        snapshot: &str,
        query: &str,
        filter: &FindFilter,
        limit: usize,
    ) -> Result<Vec<LookupNode>, LookupError> {
        let (snapshot_id, _) = resolve_snapshot(store, snapshot)?;
        if let Some(matches) = find_in_cached_index(store, &snapshot_id, query, filter, limit) {
            return Ok(matches);
        }
        let lookup = Self::load_mode(store, &snapshot_id, false)?;
        Ok(lookup.find_filtered(query, filter, limit))
    }

    fn load_mode(
        store: &Store,
        snapshot: &str,
        relationships_loaded: bool,
    ) -> Result<Self, LookupError> {
        let (snapshot_id, manifest) = resolve_snapshot(store, snapshot)?;

        let mut languages = manifest.languages.unwrap_or_default();
        languages.sort_by(|left, right| left.language.cmp(&right.language));
        for entry in &mut languages {
            if let Some(files) = entry.files.as_mut() {
                files.sort_by(|left, right| left.path.cmp(&right.path));
            }
        }

        let mut jobs = Vec::new();
        for entry in &languages {
            if !entry.shared_object_id.is_empty() {
                jobs.push(ObjectJob {
                    entry,
                    object_id: &entry.shared_object_id,
                    expected_file: None,
                });
            }
            for file in entry.files.as_deref().unwrap_or_default() {
                jobs.push(ObjectJob {
                    entry,
                    object_id: &file.object_id,
                    expected_file: Some((&file.path, &file.content_id)),
                });
            }
        }

        let decoded = load_objects_parallel(store, &jobs, relationships_loaded)?;

        let mut value = Self {
            snapshot_id,
            nodes: BTreeMap::new(),
            edges: Vec::new(),
            unresolved: Vec::new(),
            relationships_loaded,
        };
        for item in decoded {
            match item {
                LoadedObject::Full { language, records } => value.ingest(&language, records)?,
                LoadedObject::NodesOnly { language, nodes } => {
                    value.ingest_nodes(&language, nodes)?
                }
            }
        }
        if relationships_loaded {
            value.validate_sources()?;
            value.sort_evidence();
        } else {
            save_cached_nodes(store, &value.snapshot_id, &value.nodes);
        }
        Ok(value)
    }

    fn ingest(&mut self, language: &str, records: Vec<FactRecord>) -> Result<(), LookupError> {
        for record in records {
            match record {
                FactRecord::Node(node) => self.insert_node(language, node)?,
                FactRecord::Edge(record) => self.edges.push(StoredEdge {
                    language: language.to_owned(),
                    record,
                }),
                FactRecord::Unresolved(record) => self.unresolved.push(StoredUnresolved {
                    language: language.to_owned(),
                    record,
                }),
            }
        }
        Ok(())
    }

    fn ingest_nodes(&mut self, language: &str, nodes: Vec<NodeRecord>) -> Result<(), LookupError> {
        for node in nodes {
            self.insert_node(language, node)?;
        }
        Ok(())
    }

    fn insert_node(&mut self, language: &str, node: NodeRecord) -> Result<(), LookupError> {
        let candidate = LookupNode {
            language: language.to_owned(),
            node,
        };
        if let Some(existing) = self.nodes.get(&candidate.node.id) {
            if existing != &candidate {
                return Err(operation(format!(
                    "conflicting lookup node identity {}",
                    candidate.node.id
                ))
                .into());
            }
            return Ok(());
        }
        self.nodes.insert(candidate.node.id.clone(), candidate);
        Ok(())
    }
}

fn load_objects_parallel(
    store: &Store,
    jobs: &[ObjectJob<'_>],
    relationships_loaded: bool,
) -> Result<Vec<LoadedObject>, LookupError> {
    if jobs.is_empty() {
        return Ok(Vec::new());
    }
    let workers = jobs
        .len()
        .min(
            thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(1),
        )
        .clamp(1, MAX_LOOKUP_WORKERS);
    if workers == 1 {
        return jobs
            .iter()
            .map(|job| load_one(store, job, relationships_loaded))
            .collect();
    }

    let mut buckets = (0..workers).map(|_| Vec::new()).collect::<Vec<_>>();
    for (index, job) in jobs.iter().enumerate() {
        buckets[index % workers].push((index, job));
    }

    thread::scope(|scope| {
        let handles = buckets
            .into_iter()
            .map(|bucket| {
                scope.spawn(move || {
                    bucket
                        .into_iter()
                        .map(|(index, job)| {
                            Ok((index, load_one(store, job, relationships_loaded)?))
                        })
                        .collect::<Result<Vec<_>, LookupError>>()
                })
            })
            .collect::<Vec<_>>();

        let mut ordered: Vec<Option<LoadedObject>> = (0..jobs.len()).map(|_| None).collect();
        for handle in handles {
            let results = handle
                .join()
                .map_err(|_| operation("lookup object loader worker panicked"))??;
            for (index, item) in results {
                ordered[index] = Some(item);
            }
        }
        ordered
            .into_iter()
            .map(|item| item.ok_or_else(|| operation("lookup object loader missing result").into()))
            .collect()
    })
}

fn load_one(
    store: &Store,
    job: &ObjectJob<'_>,
    relationships_loaded: bool,
) -> Result<LoadedObject, LookupError> {
    if relationships_loaded {
        let object = store.load_object(job.object_id)?;
        validate_metadata(&object, job.entry, job.expected_file)?;
        Ok(LoadedObject::Full {
            language: job.entry.language.clone(),
            records: object.records,
        })
    } else {
        let (object, nodes) = store.load_node_facts(job.object_id)?;
        validate_metadata(&object, job.entry, job.expected_file)?;
        Ok(LoadedObject::NodesOnly {
            language: job.entry.language.clone(),
            nodes,
        })
    }
}

fn resolve_snapshot(
    store: &Store,
    snapshot: &str,
) -> Result<(String, SnapshotManifest), StorageError> {
    if snapshot.trim().is_empty() || snapshot.eq_ignore_ascii_case("CURRENT") {
        return store.current();
    }
    store
        .load_snapshot(snapshot)
        .map(|manifest| (snapshot.to_owned(), manifest))
}

fn validate_metadata(
    object: &FactObject,
    entry: &LanguageEntry,
    expected_file: Option<(&str, &str)>,
) -> Result<(), StorageError> {
    if object.language != entry.language
        || object.adapter_version != entry.adapter_version
        || object.schema_version != entry.schema_version
        || object.analysis_config_id != entry.analysis_config_id
    {
        return Err(operation(format!(
            "lookup object metadata does not match {:?} manifest",
            entry.language
        )));
    }
    match expected_file {
        Some((path, content_id))
            if object.owner != path || object.source_content_id != content_id =>
        {
            Err(operation(format!(
                "lookup object metadata does not match manifest file {path:?}"
            )))
        }
        None if !object.owner.is_empty() || !object.source_content_id.is_empty() => Err(operation(
            "lookup shared object unexpectedly has file ownership",
        )),
        _ => Ok(()),
    }
}

fn operation(message: impl Into<String>) -> StorageError {
    StorageError::Operation(message.into())
}
