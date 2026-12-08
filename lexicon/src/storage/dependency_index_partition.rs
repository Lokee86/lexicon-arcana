use std::collections::{BTreeMap, BTreeSet};

use serde::{Serialize, de::DeserializeOwned};

use super::dependency_index_model::shard;
use super::{StorageError, Store};

const MAX_PARTITION_WORKERS: usize = 8;

/// Copy-on-write partition editor. Untouched immutable IDs are reused.
pub(super) struct Partitions<'a, V> {
    store: &'a Store,
    ids: BTreeMap<u8, String>,
    data: BTreeMap<u8, BTreeMap<String, V>>,
    dirty: BTreeSet<u8>,
    reads: u64,
}

impl<'a, V: Clone + PartialEq + Serialize + DeserializeOwned + Send + Sync> Partitions<'a, V> {
    pub(super) fn new(store: &'a Store, ids: BTreeMap<u8, String>) -> Self {
        Self {
            store,
            ids,
            data: BTreeMap::new(),
            dirty: BTreeSet::new(),
            reads: 0,
        }
    }

    pub(super) fn prefetch<'k, I>(&mut self, keys: I) -> Result<(), StorageError>
    where
        I: IntoIterator<Item = &'k str>,
    {
        let mut to_load = Vec::<(u8, &str)>::new();
        let mut seen = BTreeSet::<u8>::new();
        for key in keys {
            let part = shard(key);
            if self.data.contains_key(&part) || !seen.insert(part) {
                continue;
            }
            if let Some(id) = self.ids.get(&part) {
                to_load.push((part, id.as_str()));
            } else {
                self.data.insert(part, BTreeMap::new());
            }
        }
        if to_load.is_empty() {
            return Ok(());
        }
        let workers = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
            .min(MAX_PARTITION_WORKERS)
            .min(to_load.len())
            .max(1);
        let loaded = if workers == 1 {
            to_load
                .into_iter()
                .map(|(part, id)| {
                    self.store
                        .load_index_object::<BTreeMap<String, V>>(id)
                        .map(|values| (part, values))
                })
                .collect::<Result<Vec<_>, _>>()?
        } else {
            let store = self.store;
            let per_worker = to_load.len().div_ceil(workers);
            std::thread::scope(|scope| {
                let handles = to_load
                    .chunks(per_worker)
                    .map(|slice| {
                        scope.spawn(move || {
                            slice
                                .iter()
                                .map(|&(part, id)| {
                                    store
                                        .load_index_object::<BTreeMap<String, V>>(id)
                                        .map(|values| (part, values))
                                })
                                .collect::<Result<Vec<_>, StorageError>>()
                        })
                    })
                    .collect::<Vec<_>>();
                let mut result = Vec::with_capacity(to_load.len());
                for handle in handles {
                    result.extend(handle.join().map_err(|_| {
                        StorageError::Materialization(
                            "dependency-index partition loader panicked".into(),
                        )
                    })??);
                }
                Ok::<_, StorageError>(result)
            })?
        };
        self.reads += loaded.len() as u64;
        for (part, values) in loaded {
            self.data.insert(part, values);
        }
        Ok(())
    }

    fn load(&mut self, part: u8) -> Result<&mut BTreeMap<String, V>, StorageError> {
        if !self.data.contains_key(&part) {
            let values = match self.ids.get(&part) {
                Some(id) => {
                    self.reads += 1;
                    self.store.load_index_object(id)?
                }
                None => BTreeMap::new(),
            };
            self.data.insert(part, values);
        }
        Ok(self.data.get_mut(&part).expect("partition inserted"))
    }

    pub(super) fn get(&mut self, key: &str) -> Result<Option<V>, StorageError> {
        Ok(self.load(shard(key))?.get(key).cloned())
    }

    pub(super) fn set(&mut self, key: &str, value: Option<V>) -> Result<(), StorageError> {
        let part = shard(key);
        let entries = self.load(part)?;
        if entries.get(key) == value.as_ref() {
            return Ok(());
        }
        match value {
            Some(value) => {
                entries.insert(key.to_owned(), value);
            }
            None => {
                entries.remove(key);
            }
        }
        self.dirty.insert(part);
        Ok(())
    }

    pub(super) fn finish(mut self) -> Result<(BTreeMap<u8, String>, u64, u64), StorageError> {
        let rewritten = self.dirty.len() as u64;
        let mut to_write = Vec::with_capacity(self.dirty.len());
        for part in self.dirty {
            let entries = self.data.remove(&part).expect("dirty partition loaded");
            if entries.is_empty() {
                self.ids.remove(&part);
            } else {
                to_write.push((part, entries));
            }
        }
        if !to_write.is_empty() {
            let workers = std::thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(1)
                .min(MAX_PARTITION_WORKERS)
                .min(to_write.len())
                .max(1);
            let written = if workers == 1 {
                to_write
                    .into_iter()
                    .map(|(part, entries)| {
                        self.store.write_index_object(&entries).map(|id| (part, id))
                    })
                    .collect::<Result<Vec<_>, _>>()?
            } else {
                let store = self.store;
                let per_worker = to_write.len().div_ceil(workers);
                std::thread::scope(|scope| {
                    let handles = to_write
                        .chunks(per_worker)
                        .map(|slice| {
                            scope.spawn(move || {
                                slice
                                    .iter()
                                    .map(|(part, entries)| {
                                        store.write_index_object(entries).map(|id| (*part, id))
                                    })
                                    .collect::<Result<Vec<_>, StorageError>>()
                            })
                        })
                        .collect::<Vec<_>>();
                    let mut result = Vec::with_capacity(to_write.len());
                    for handle in handles {
                        result.extend(handle.join().map_err(|_| {
                            StorageError::Materialization(
                                "dependency-index partition writer panicked".into(),
                            )
                        })??);
                    }
                    Ok::<_, StorageError>(result)
                })?
            };
            for (part, id) in written {
                self.ids.insert(part, id);
            }
        }
        Ok((self.ids, self.reads, rewritten))
    }
}
