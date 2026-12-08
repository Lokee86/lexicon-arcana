use std::collections::{BTreeMap, BTreeSet};

use super::StorageError;
use super::dependency_index_model::FileTopology;
use super::dependency_index_partition::Partitions;

pub(super) fn update_lookup(
    index: &mut Partitions<'_, BTreeSet<String>>,
    path: &str,
    old: &BTreeSet<String>,
    new: &BTreeSet<String>,
) -> Result<(), StorageError> {
    index.prefetch(old.symmetric_difference(new).map(String::as_str))?;
    for key in old.symmetric_difference(new) {
        let mut users = index.get(key)?.unwrap_or_default();
        if new.contains(key) {
            users.insert(path.to_owned());
        } else {
            users.remove(path);
        }
        index.set(key, (!users.is_empty()).then_some(users))?;
    }
    Ok(())
}

/// Recompute only changed files and unchanged sources that reference nodes
/// whose ownership might have moved. Rewire both directions consistently.
pub(super) fn refresh_links(
    files: &mut Partitions<'_, FileTopology>,
    owners: &mut Partitions<'_, String>,
    affected: &BTreeSet<String>,
    updated: &BTreeMap<String, Option<FileTopology>>,
    known: &BTreeSet<String>,
    ownership_stable: bool,
) -> Result<(), StorageError> {
    files.prefetch(affected.iter().map(String::as_str))?;
    let mut old_links = BTreeSet::<(String, String)>::new();
    let mut previous_by_path = BTreeMap::<String, FileTopology>::new();
    for path in affected {
        if let Some(previous) = files.get(path)? {
            for target in &previous.forward {
                old_links.insert((path.clone(), target.clone()));
            }
            previous_by_path.insert(path.clone(), previous);
        }
    }

    // Remove deleted files first; defer writing updated files until their
    // `forward` sets are recomputed below so unchanged topologies never dirty
    // their partition.
    for (path, next) in updated {
        if next.is_none() {
            files.set(path, None)?;
        }
    }

    let mut affected_data = Vec::new();
    for path in affected {
        if !known.contains(path) {
            continue;
        }
        let previous = previous_by_path.get(path);
        let (mut data, reuse_forward) = match updated.get(path) {
            Some(Some(next)) => {
                let mut next = next.clone();
                let reuse = ownership_stable
                    && previous.is_some_and(|prev| prev.referenced_nodes == next.referenced_nodes);
                if let Some(prev) = previous {
                    next.reverse = prev.reverse.clone();
                    if reuse {
                        next.forward = prev.forward.clone();
                    }
                }
                (next, reuse)
            }
            Some(None) => continue,
            None => {
                let Some(prev) = previous else {
                    return Err(StorageError::Materialization(format!(
                        "dependency index missing retained file {path:?}"
                    )));
                };
                (prev.clone(), ownership_stable)
            }
        };
        if !reuse_forward {
            data.forward.clear();
        }
        affected_data.push((path.clone(), data, reuse_forward));
    }
    owners.prefetch(
        affected_data
            .iter()
            .filter(|(_, _, reuse)| !*reuse)
            .flat_map(|(_, data, _)| data.referenced_nodes.iter().map(String::as_str)),
    )?;

    let mut new_links = BTreeSet::<(String, String)>::new();
    for (path, mut data, reuse_forward) in affected_data {
        if !reuse_forward {
            for node in &data.referenced_nodes {
                if let Some(target) = owners.get(node)?
                    && target != path
                    && known.contains(&target)
                {
                    data.forward.insert(target);
                }
            }
        }
        for target in &data.forward {
            new_links.insert((path.clone(), target.clone()));
        }
        files.set(&path, Some(data))?;
    }

    files.prefetch(
        old_links
            .symmetric_difference(&new_links)
            .map(|(_, target)| target.as_str()),
    )?;
    for (source, target) in old_links.difference(&new_links) {
        if let Some(mut data) = files.get(target)? {
            data.reverse.remove(source);
            files.set(target, Some(data))?;
        }
    }
    for (source, target) in new_links.difference(&old_links) {
        let Some(mut data) = files.get(target)? else {
            return Err(StorageError::Materialization(format!(
                "dependency target {target:?} is missing"
            )));
        };
        data.reverse.insert(source.clone());
        files.set(target, Some(data))?;
    }
    Ok(())
}
