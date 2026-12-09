use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use pitlord_core::Graph;

use crate::area_cycles::evaluate_area_cycle_rule;
use crate::dependency::evaluate_dependency_rule;
use crate::filesystem::evaluate_repository_rules;
use crate::model::{
    Area, Diagnostic, Document, Expectation, RULE_FORBID_AREA_CYCLES, RULE_FORBID_CONTENT,
    RULE_FORBID_DEPENDENCY, RULE_FORBID_PATH, RULE_REQUIRE_CONTENT, RULE_REQUIRE_OWNERSHIP,
    RULE_REQUIRE_PATH, Summary,
};
use crate::ownership::evaluate_ownership_rule;

pub fn source_prefixes(document: &Document) -> Vec<String> {
    collect_source_prefixes(document, true)
}

pub fn relationship_source_prefixes(document: &Document) -> Vec<String> {
    collect_source_prefixes(document, false)
}

pub fn required_relations(doc: &Document) -> Vec<String> {
    let mut relations = BTreeSet::new();
    for rule in &doc.rules {
        if matches!(
            rule.rule_type.as_str(),
            RULE_FORBID_DEPENDENCY | RULE_FORBID_AREA_CYCLES
        ) {
            for relation in &rule.relations {
                if !relation.is_empty() {
                    relations.insert(relation.clone());
                }
            }
        }
    }
    relations.into_iter().collect()
}

pub fn requires_graph(document: &Document) -> bool {
    document.rules.iter().any(|rule| {
        matches!(
            rule.rule_type.as_str(),
            RULE_FORBID_DEPENDENCY | RULE_REQUIRE_OWNERSHIP | RULE_FORBID_AREA_CYCLES
        )
    })
}

pub fn requires_repository(document: &Document) -> bool {
    document.rules.iter().any(|rule| {
        matches!(
            rule.rule_type.as_str(),
            RULE_FORBID_CONTENT | RULE_REQUIRE_CONTENT | RULE_REQUIRE_PATH | RULE_FORBID_PATH
        )
    })
}

fn collect_source_prefixes(document: &Document, include_ownership: bool) -> Vec<String> {
    let areas = area_index(document);
    let mut prefixes = BTreeSet::new();
    let mut add = |values: &[String]| {
        for prefix in values {
            prefixes.insert(prefix.clone());
        }
    };

    for rule in &document.rules {
        match rule.rule_type.as_str() {
            RULE_FORBID_DEPENDENCY => {
                add(&rule.from_paths);
                for area_id in &rule.from_areas {
                    if let Some(area) = areas.get(area_id) {
                        add(&area.paths);
                    }
                }
            }
            RULE_REQUIRE_OWNERSHIP => {
                if include_ownership {
                    add(&rule.scope_paths);
                }
            }
            RULE_FORBID_AREA_CYCLES => {
                for area_id in &rule.areas {
                    if let Some(area) = areas.get(area_id) {
                        add(&area.paths);
                    }
                }
            }
            _ => {}
        }
    }

    prefixes.into_iter().collect()
}

pub fn evaluate(document: &Document, graph: &Graph, repository_root: &Path) -> Vec<Diagnostic> {
    let areas = area_index(document);
    let mut diagnostics = Vec::new();

    for rule in &document.rules {
        let diag = match rule.rule_type.as_str() {
            RULE_FORBID_DEPENDENCY => evaluate_dependency_rule(rule, &areas, graph),
            RULE_REQUIRE_OWNERSHIP => evaluate_ownership_rule(rule, &areas, graph),
            RULE_FORBID_AREA_CYCLES => evaluate_area_cycle_rule(rule, &areas, graph),
            _ => None,
        };
        if let Some(d) = diag {
            diagnostics.push(d);
        }
    }

    if requires_repository(document) {
        diagnostics.extend(evaluate_repository_rules(document, repository_root));
    }

    diagnostics.sort_by(|left, right| {
        left.severity
            .cmp(&right.severity)
            .then_with(|| left.rule_id.cmp(&right.rule_id))
    });
    diagnostics
}

pub fn build_summary(document: &Document, graph: &Graph, diagnostics: &[Diagnostic]) -> Summary {
    let mut errors = 0usize;
    let mut warnings = 0usize;
    for diagnostic in diagnostics {
        if diagnostic.severity == "warning" {
            warnings += 1;
        } else {
            errors += 1;
        }
    }
    Summary {
        rules_checked: document.rules.len(),
        source_nodes_scanned: graph.sources.len(),
        relationships_scanned: graph.relationships,
        errors,
        warnings,
        suppressed_evidence: 0,
    }
}

pub fn compare_expectation(
    expected: Option<&[String]>,
    diagnostics: &[Diagnostic],
) -> Option<Expectation> {
    let expected = expected?;
    let actual_set: BTreeSet<String> = diagnostics.iter().map(|d| d.rule_id.clone()).collect();
    let expected_set: HashSet<&str> = expected.iter().map(String::as_str).collect();

    let actual_ids: Vec<String> = actual_set.iter().cloned().collect();
    let unexpected_ids: Vec<String> = actual_set
        .iter()
        .filter(|id| !expected_set.contains(id.as_str()))
        .cloned()
        .collect();
    let mut missing_ids: Vec<String> = expected_set
        .iter()
        .filter(|id| !actual_set.contains(**id))
        .map(|id| (*id).to_owned())
        .collect();
    missing_ids.sort();

    let mut expected_ids = expected.to_vec();
    expected_ids.sort();

    let matched = missing_ids.is_empty() && unexpected_ids.is_empty();
    Some(Expectation {
        expected_ids,
        actual_ids,
        missing_ids,
        unexpected_ids,
        matched,
    })
}

pub(crate) fn area_index(document: &Document) -> BTreeMap<String, Area> {
    let mut areas = BTreeMap::new();
    for area in &document.areas {
        areas.insert(area.id.clone(), area.clone());
    }
    areas
}
