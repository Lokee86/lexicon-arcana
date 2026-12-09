use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::FactRecord;
use crate::facts::compare_records;

use super::analysis::{normalize_owner_cow, normalized_paths};
use super::materialize_support::materialization;
use super::{LanguageEntry, StorageError, Store};

impl Store {
    pub(crate) fn merge_language_shared_object(
        &self,
        entry: &LanguageEntry,
        previous: &LanguageEntry,
        updates: &[&FactRecord],
        owned_updates: &BTreeMap<String, Vec<&FactRecord>>,
        changed_files: &[String],
        removed_files: &[String],
    ) -> Result<String, StorageError> {
        let started = crate::perf::start();
        if previous.shared_object_id.is_empty() {
            let mut records: Vec<_> = updates.iter().map(|record| (*record).clone()).collect();
            crate::facts::sort_records(&mut records)
                .map_err(|error| materialization(error.to_string()))?;
            let id = self.write_language_shared_records(entry, &records)?;
            if let Some(started) = started {
                crate::perf::emit(
                    "scan.shared_merge",
                    started.elapsed(),
                    &[
                        ("previous_shared_records", 0),
                        ("changed_file_objects_decoded", 0),
                        ("fact_object_reads", 0),
                        ("reused_shared_object", 0),
                    ],
                );
            }
            return Ok(id);
        }

        let mut shared = self.load_object(&previous.shared_object_id)?;
        let previous_shared_records = shared.records.len() as u64;
        let mut changed_file_objects = 0_u64;
        let mut invalidated: HashSet<String> =
            normalized_paths(changed_files).into_iter().collect();
        invalidated.extend(normalized_paths(removed_files));

        // A touched target is not automatically an invalid target. Scoped
        // analysis cannot regenerate edges originating in untouched modules;
        // discard those edges only when the touched target's exported identity
        // or semantic metadata actually changed.
        let replacement_nodes = owned_updates
            .values()
            .flat_map(|records| records.iter().copied())
            .chain(updates.iter().copied())
            .filter_map(|record| match record {
                FactRecord::Node(node) => Some((node.id.as_str(), node)),
                _ => None,
            })
            .collect::<HashMap<_, _>>();
        let mut invalidated_nodes = HashSet::new();
        for record in &shared.records {
            if let FactRecord::Node(node) = record
                && record_touches_paths(record, &invalidated)
                && !replacement_nodes
                    .get(node.id.as_str())
                    .is_some_and(|new| stable_dependency_target(node, new))
            {
                invalidated_nodes.insert(node.id.clone());
            }
        }
        for file in previous.files.as_deref().unwrap_or_default() {
            if !invalidated.contains(&file.path) {
                continue;
            }
            let object = self.load_object(&file.object_id)?;
            changed_file_objects += 1;
            invalidated_nodes.extend(object.records.iter().filter_map(|record| {
                match record {
                    FactRecord::Node(node)
                        if !replacement_nodes
                            .get(node.id.as_str())
                            .is_some_and(|new| stable_dependency_target(node, new)) =>
                    {
                        Some(node.id.clone())
                    }
                    _ => None,
                }
            }));
        }

        // Deduplicate `updates` with last-wins semantics for nodes sharing
        // `(id, kind, path, qualified_name)` and exact deduplication for edges/unresolved.
        let mut update_nodes = HashMap::<(&str, &str, &str, &str), &FactRecord>::new();
        let mut update_other = Vec::new();
        for &record in updates {
            match record {
                FactRecord::Node(node) => {
                    update_nodes.insert(node_merge_key(node), record);
                }
                FactRecord::Edge(_) | FactRecord::Unresolved(_) => {
                    update_other.push(record);
                }
            }
        }
        update_other.sort_by(|left, right| compare_records(left, right));
        update_other.dedup_by(|left, right| compare_records(left, right) == Ordering::Equal);
        let mut sorted_updates =
            Vec::with_capacity(update_nodes.len().saturating_add(update_other.len()));
        sorted_updates.extend(update_nodes.values().copied());
        sorted_updates.extend(update_other);
        sorted_updates.sort_by(|left, right| compare_records(left, right));

        let header_matches = shared.language == entry.language
            && shared.owner.is_empty()
            && shared.source_content_id.is_empty()
            && shared.adapter_version == entry.adapter_version
            && shared.schema_version == entry.schema_version
            && shared.analysis_config_id == entry.analysis_config_id;
        let strictly_sorted = shared
            .records
            .windows(2)
            .all(|pair| compare_records(&pair[0], &pair[1]) == Ordering::Less);

        if header_matches && strictly_sorted && !shared.records.is_empty() {
            let removed_all_replaced = shared.records.iter().all(|record| {
                let removed = record_invalidated(record, &invalidated, &invalidated_nodes)
                    || matches!(
                        record,
                        FactRecord::Node(node) if update_nodes.contains_key(&node_merge_key(node))
                    );
                !removed
                    || sorted_updates
                        .binary_search_by(|update| compare_records(update, record))
                        .is_ok()
            });
            if removed_all_replaced && all_updates_identical(&shared.records, &sorted_updates) {
                if let Some(started) = started {
                    crate::perf::emit(
                        "scan.shared_merge",
                        started.elapsed(),
                        &[
                            ("previous_shared_records", previous_shared_records),
                            ("changed_file_objects_decoded", changed_file_objects),
                            ("fact_object_reads", 1 + changed_file_objects),
                            ("reused_shared_object", 1),
                        ],
                    );
                }
                return Ok(previous.shared_object_id.clone());
            }
        }

        shared.records.retain(|record| {
            if record_invalidated(record, &invalidated, &invalidated_nodes) {
                return false;
            }
            if let FactRecord::Node(node) = record
                && update_nodes.contains_key(&node_merge_key(node))
            {
                return false;
            }
            true
        });

        let records = if strictly_sorted {
            merge_sorted_records(shared.records, &sorted_updates)
        } else {
            let mut combined = shared.records;
            combined.extend(sorted_updates.into_iter().cloned());
            crate::facts::sort_records(&mut combined)
                .map_err(|error| materialization(error.to_string()))?;
            combined.dedup_by(|left, right| compare_records(left, right) == Ordering::Equal);
            combined
        };

        let id = self.write_language_shared_records(entry, &records)?;
        if let Some(started) = started {
            crate::perf::emit(
                "scan.shared_merge",
                started.elapsed(),
                &[
                    ("previous_shared_records", previous_shared_records),
                    ("changed_file_objects_decoded", changed_file_objects),
                    ("fact_object_reads", 1 + changed_file_objects),
                    ("reused_shared_object", 0),
                ],
            );
        }
        Ok(id)
    }
}

fn all_updates_identical(existing: &[FactRecord], sorted_updates: &[&FactRecord]) -> bool {
    sorted_updates.iter().all(|update| {
        let Ok(index) = existing.binary_search_by(|record| compare_records(record, update)) else {
            return false;
        };
        if let FactRecord::Node(node) = update {
            let key = node_merge_key(node);
            let prev_same = index > 0
                && matches!(
                    &existing[index - 1],
                    FactRecord::Node(other) if node_merge_key(other) == key
                );
            let next_same = index + 1 < existing.len()
                && matches!(
                    &existing[index + 1],
                    FactRecord::Node(other) if node_merge_key(other) == key
                );
            if prev_same || next_same {
                return false;
            }
        }
        true
    })
}

fn merge_sorted_records(
    retained: Vec<FactRecord>,
    sorted_updates: &[&FactRecord],
) -> Vec<FactRecord> {
    let mut merged = Vec::with_capacity(retained.len().saturating_add(sorted_updates.len()));
    let mut left_iter = retained.into_iter().peekable();
    let mut right_iter = sorted_updates.iter().copied().peekable();
    while let (Some(left), Some(right)) = (left_iter.peek(), right_iter.peek()) {
        match compare_records(left, right) {
            Ordering::Less => merged.push(left_iter.next().expect("peeked left")),
            Ordering::Greater => merged.push((*right_iter.next().expect("peeked right")).clone()),
            Ordering::Equal => {
                let _ = left_iter.next();
                merged.push((*right_iter.next().expect("peeked right")).clone());
            }
        }
    }
    merged.extend(left_iter);
    merged.extend(right_iter.cloned());
    merged
}

fn node_merge_key(node: &crate::NodeRecord) -> (&str, &str, &str, &str) {
    (
        node.id.as_str(),
        node.kind.as_str(),
        node.path.as_str(),
        node.qualified_name.as_str(),
    )
}

fn stable_dependency_target(old: &crate::NodeRecord, new: &crate::NodeRecord) -> bool {
    // File byte hashes change for comment edits; a file node retains its
    // identity/relationships when every other exported field is unchanged.
    if old.kind == "file" && new.kind == "file" {
        old.id == new.id
            && old.name == new.name
            && old.path == new.path
            && old.qualified_name == new.qualified_name
            && old.owner == new.owner
            && old.span == new.span
            && old.attributes == new.attributes
    } else {
        old == new
    }
}

fn record_invalidated(
    record: &FactRecord,
    paths: &HashSet<String>,
    node_ids: &HashSet<String>,
) -> bool {
    if record_touches_paths(record, paths) {
        return true;
    }
    match record {
        FactRecord::Node(_) => false,
        FactRecord::Edge(edge) => {
            node_ids.contains(&edge.source) || node_ids.contains(&edge.target)
        }
        FactRecord::Unresolved(value) => node_ids.contains(&value.source),
    }
}

fn record_touches_paths(record: &FactRecord, paths: &HashSet<String>) -> bool {
    if let Some(owner) = record.owner()
        && path_in_set(owner, paths)
    {
        return true;
    }
    if let Some(span) = record.span()
        && path_in_set(&span.path, paths)
    {
        return true;
    }
    if let FactRecord::Node(node) = record
        && path_in_set(&node.path, paths)
    {
        return true;
    }
    false
}

fn path_in_set(path: &str, paths: &HashSet<String>) -> bool {
    normalize_owner_cow(path).is_some_and(|normalized| paths.contains(normalized.as_ref()))
}

#[cfg(test)]
mod tests {
    use super::node_merge_key;
    use crate::NodeRecord;

    #[test]
    fn node_merge_key_ignores_mutable_payload() {
        let mut left = NodeRecord {
            attributes: None,
            content_id: None,
            id: "id".into(),
            kind: "module".into(),
            name: "name".into(),
            owner: None,
            path: "a.py".into(),
            qualified_name: "a".into(),
            span: None,
        };
        let mut right = left.clone();
        right.name = "changed".into();
        left.attributes = Some(serde_json::json!({"old": true}));
        assert_eq!(node_merge_key(&left), node_merge_key(&right));
    }
}
