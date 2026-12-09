use std::collections::{BTreeMap, BTreeSet};

use pitlord_core::path::posix_clean;

use crate::model::{
    Change, Dataset, FINDING_DOCUMENTATION_NOT_CHANGED, FINDING_MISSING_CODEMAP, Finding,
    REPORT_SCHEMA, Report,
};

/// Evaluates codemap coverage and documentation freshness against Git changes.
pub fn evaluate(
    code_files: &[String],
    dataset: &Dataset,
    changes: &[Change],
    changed_from: &str,
) -> Report {
    let owners = build_owners(dataset);
    let mut code_set = BTreeSet::new();
    for file in code_files {
        let norm = normalize_path(file);
        if !norm.is_empty() {
            code_set.insert(norm);
        }
    }

    let mut findings = Vec::new();
    let mut mapped = 0usize;
    for file in &code_set {
        if owners.get(file).is_none_or(Vec::is_empty) {
            findings.push(Finding {
                code: FINDING_MISSING_CODEMAP.to_owned(),
                code_path: file.clone(),
                documents: Vec::new(),
            });
        } else {
            mapped += 1;
        }
    }

    let changed_docs = changed_documentation(changes, dataset);
    let changed_code = select_changed_code(changes, &code_set, &owners);
    for file in &changed_code {
        let Some(docs) = owners.get(file) else {
            continue;
        };
        if docs.is_empty() || docs.iter().any(|doc| changed_docs.contains(doc)) {
            continue;
        }
        findings.push(Finding {
            code: FINDING_DOCUMENTATION_NOT_CHANGED.to_owned(),
            code_path: file.clone(),
            documents: docs.clone(),
        });
    }

    findings.sort_by(|a, b| {
        a.code_path
            .cmp(&b.code_path)
            .then_with(|| a.code.cmp(&b.code))
    });

    Report {
        schema: REPORT_SCHEMA.to_owned(),
        changed_from: changed_from.to_owned(),
        code_files: code_set.len(),
        mapped_code_files: mapped,
        changed_code: changed_code.len(),
        changed_docs: changed_docs.len(),
        findings,
    }
}

fn build_owners(dataset: &Dataset) -> BTreeMap<String, Vec<String>> {
    let mut sets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut add = |file: &str, document: &str| {
        let file = normalize_path(file);
        let document = normalize_path(document);
        if file.is_empty() || document.is_empty() {
            return;
        }
        sets.entry(file).or_default().insert(document);
    };

    for item in &dataset.entries {
        if item.entry.kind != "directory" && !item.resolution.resolved_path.is_empty() {
            add(&item.resolution.resolved_path, &item.entry.document_path);
        }
        if let Some(node) = &item.resolution.semantic_node {
            add(&node.path, &item.entry.document_path);
        }
        for m in &item.resolution.matches {
            if !m.is_dir {
                add(&m.path, &item.entry.document_path);
            }
        }
    }

    sets.into_iter()
        .map(|(file, docs)| (file, docs.into_iter().collect()))
        .collect()
}

fn changed_documentation(changes: &[Change], dataset: &Dataset) -> BTreeSet<String> {
    let mut documents = BTreeSet::new();
    for item in &dataset.entries {
        let doc = normalize_path(&item.entry.document_path);
        if !doc.is_empty() {
            documents.insert(doc);
        }
    }

    let mut changed = BTreeSet::new();
    for change in changes {
        for candidate in [&change.path, &change.old_path] {
            let norm = normalize_path(candidate);
            if !norm.is_empty() && documents.contains(&norm) {
                changed.insert(norm);
            }
        }
    }
    changed
}

fn select_changed_code(
    changes: &[Change],
    code_set: &BTreeSet<String>,
    owners: &BTreeMap<String, Vec<String>>,
) -> Vec<String> {
    let mut selected = BTreeSet::new();
    for change in changes {
        let mut candidate = normalize_path(&change.path);
        if change.status.starts_with('D') {
            let old = normalize_path(&change.old_path);
            if !old.is_empty() {
                candidate = old;
            }
        }
        if !candidate.is_empty() && (code_set.contains(&candidate) || owners.contains_key(&candidate))
        {
            selected.insert(candidate);
        }
    }
    selected.into_iter().collect()
}

/// Normalizes a repo-relative path using deterministic POSIX cleaning.
pub(crate) fn normalize_path(value: &str) -> String {
    let slashed = value.trim().replace('\\', "/");
    let cleaned = posix_clean(&slashed);
    let trimmed = cleaned.strip_prefix("./").unwrap_or(&cleaned);
    if trimmed == "." {
        String::new()
    } else {
        trimmed.to_owned()
    }
}
