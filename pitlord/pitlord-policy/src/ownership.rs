use std::collections::{BTreeMap, HashSet};

use pitlord_core::Graph;

use crate::evidence::diagnostic_from_evidence;
use crate::match_rules::{matches_any_prefix, matches_kind, matching_areas};
use crate::model::{Area, Diagnostic, Evidence, Rule};

pub fn evaluate_ownership_rule(
    rule: &Rule,
    areas: &BTreeMap<String, Area>,
    graph: &Graph,
) -> Option<Diagnostic> {
    let mut evidence = Vec::new();
    let mut seen: HashSet<(u32, &'static str, String)> = HashSet::new();

    for source in &graph.sources {
        if !matches_any_prefix(&source.path, &rule.scope_paths)
            || matches_any_prefix(&source.path, &rule.scope_exclude_paths)
            || !matches_kind(&source.kind, &rule.source_kinds)
        {
            continue;
        }
        let owners = matching_areas(source, areas);
        let issue = if owners.is_empty() && !rule.allow_unowned {
            "unowned"
        } else if owners.len() > 1 && !rule.allow_overlaps {
            "multiple_owners"
        } else {
            continue;
        };
        let areas_key = owners.join(",");
        if !seen.insert((source.node_id, issue, areas_key)) {
            continue;
        }
        evidence.push(Evidence {
            issue: issue.to_owned(),
            source: source.clone(),
            areas: owners,
            ..Evidence::default()
        });
    }

    diagnostic_from_evidence(rule, evidence)
}
