use crate::fast_hash::FastHashMap;
use crate::{FactHeader, FactRecord, FactStream, StorageError, ValidationError};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    pub header: FactHeader,
    pub records: Vec<FactRecord>,
}

#[derive(Debug, Default)]
pub(crate) struct RecordGroups<'a> {
    pub(crate) owned: BTreeMap<String, Vec<&'a FactRecord>>,
    pub(crate) shared: Vec<&'a FactRecord>,
}

impl Analysis {
    pub fn new(header: FactHeader, records: Vec<FactRecord>) -> Self {
        Self { header, records }
    }

    pub fn parse(input: &str) -> Result<Self, StorageError> {
        let stream = FactStream::parse(input)?;
        Ok(Self {
            header: stream.header,
            records: stream.records,
        })
    }

    pub(crate) fn parse_unvalidated(input: &str) -> Result<Self, StorageError> {
        let stream = FactStream::parse_unvalidated(input)?;
        Ok(Self {
            header: stream.header,
            records: stream.records,
        })
    }

    pub fn restrict_incremental_ownership(&mut self) {
        if !self.is_incremental() {
            return;
        }
        let removed = self
            .header
            .removed_files
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter_map(|path| normalize_owner(path))
            .collect::<BTreeSet<_>>();
        let mut allowed = self
            .header
            .changed_files
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter_map(|path| normalize_owner(path))
            .collect::<BTreeSet<_>>();
        let owners = node_owners(&self.records);
        // Close `allowed` over source-node owners of retained relationships so
        // cross-file source ownership (e.g. Rust `mod` declarations or impls)
        // preserves facts-v1 source-node validity without dropping edges.
        loop {
            let mut added = Vec::new();
            for record in &self.records {
                let source = match record {
                    FactRecord::Edge(edge) => Some(edge.source.as_str()),
                    FactRecord::Unresolved(value) => Some(value.source.as_str()),
                    FactRecord::Node(_) => None,
                };
                let Some(source) = source else {
                    continue;
                };
                let is_retained = record_owner(record, &owners)
                    .as_deref()
                    .is_none_or(|owner| allowed.contains(owner));
                if is_retained
                    && let Some(source_owner) = owners.get(source)
                    && !allowed.contains(source_owner.as_ref())
                    && !removed.contains(source_owner.as_ref())
                {
                    added.push(source_owner.to_string());
                }
            }
            if added.is_empty() {
                break;
            }
            allowed.extend(added);
        }
        if let Some(changed) = self.header.changed_files.as_mut()
            && allowed.len() > changed.len()
        {
            *changed = allowed.iter().cloned().collect();
        }
        let retained = self
            .records
            .iter()
            .map(|record| {
                record_owner(record, &owners)
                    .as_deref()
                    .is_none_or(|owner| allowed.contains(owner))
            })
            .collect::<Vec<_>>();
        drop(owners);
        let mut index = 0;
        self.records.retain(|_| {
            let keep = retained[index];
            index += 1;
            keep
        });
    }

    pub fn canonicalize(&mut self) -> Result<(), ValidationError> {
        crate::facts::sort_records(&mut self.records)
    }

    pub fn validate(&self) -> Result<(), ValidationError> {
        crate::facts::validate_parts(&self.header, &self.records)
    }

    pub fn is_incremental(&self) -> bool {
        self.header.mode.as_deref() == Some("incremental")
    }

    pub(crate) fn groups(&self, allowed: Option<&BTreeSet<String>>) -> RecordGroups<'_> {
        let started = crate::perf::start();
        let node_owners = node_owners(&self.records);
        let mut owned_map: FastHashMap<Cow<'_, str>, Vec<&FactRecord>> =
            FastHashMap::with_capacity_and_hasher(
                allowed.map_or(0, BTreeSet::len),
                Default::default(),
            );
        let mut shared = Vec::new();
        for record in &self.records {
            let owner = record_owner(record, &node_owners);
            if let Some(owner) = owner
                && allowed.is_none_or(|allowed| allowed.contains(owner.as_ref()))
            {
                if let Some(records) = owned_map.get_mut(owner.as_ref()) {
                    records.push(record);
                } else {
                    owned_map.insert(owner, vec![record]);
                }
                continue;
            }
            shared.push(record);
        }
        let owned = owned_map
            .into_iter()
            .map(|(owner, records)| (owner.into_owned(), records))
            .collect::<BTreeMap<_, _>>();
        let groups = RecordGroups { owned, shared };
        if let Some(started) = started {
            let owned_records = groups
                .owned
                .values()
                .map(|records| records.len() as u64)
                .sum::<u64>();
            crate::perf::emit(
                &format!("{}.ownership_partitioning", self.header.language),
                started.elapsed(),
                &[
                    ("fact_count", self.records.len() as u64),
                    ("ownership_partitions", groups.owned.len() as u64),
                    ("owned_records", owned_records),
                    ("shared_records", groups.shared.len() as u64),
                    ("record_clones", 0),
                    ("record_references", self.records.len() as u64),
                ],
            );
        }
        groups
    }
}

pub(crate) fn normalized_paths(paths: &[String]) -> Vec<String> {
    let mut result = BTreeSet::new();
    for path in paths {
        if let Some(path) = normalize_owner(path) {
            result.insert(path);
        }
    }
    result.into_iter().collect()
}

fn node_owners<'a>(records: &'a [FactRecord]) -> FastHashMap<&'a str, Cow<'a, str>> {
    let node_count = records
        .iter()
        .filter(|record| matches!(record, FactRecord::Node(_)))
        .count();
    let mut map = FastHashMap::with_capacity_and_hasher(node_count, Default::default());
    for record in records {
        if let FactRecord::Node(node) = record
            && let Some(owner) = direct_owner(record)
        {
            map.insert(node.id.as_str(), owner);
        }
    }
    map
}

fn record_owner<'a>(
    record: &'a FactRecord,
    node_owners: &FastHashMap<&'a str, Cow<'a, str>>,
) -> Option<Cow<'a, str>> {
    direct_owner(record).or_else(|| match record {
        FactRecord::Edge(edge) => node_owners.get(edge.source.as_str()).cloned(),
        FactRecord::Unresolved(value) => node_owners.get(value.source.as_str()).cloned(),
        FactRecord::Node(_) => None,
    })
}

fn direct_owner(record: &FactRecord) -> Option<Cow<'_, str>> {
    record
        .owner()
        .and_then(normalize_owner_cow)
        .or_else(|| {
            record
                .span()
                .and_then(|span| normalize_owner_cow(&span.path))
        })
        .or_else(|| match record {
            FactRecord::Node(node) if node.kind == "file" => normalize_owner_cow(&node.path),
            _ => None,
        })
}

fn normalize_owner(path: &str) -> Option<String> {
    normalize_owner_cow(path).map(Cow::into_owned)
}

pub(crate) fn normalize_owner_cow(path: &str) -> Option<Cow<'_, str>> {
    if path.is_empty() || path.starts_with('/') || path.as_bytes().get(1) == Some(&b':') {
        return None;
    }

    let mut needs_normalization = path.contains('\\');
    for part in path.split(['/', '\\']) {
        match part {
            ".." => return None,
            "" | "." => needs_normalization = true,
            _ => {}
        }
    }
    if !needs_normalization {
        return Some(Cow::Borrowed(path));
    }

    let parts = path
        .split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != ".")
        .collect::<Vec<_>>();
    (!parts.is_empty()).then(|| Cow::Owned(parts.join("/")))
}
