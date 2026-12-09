use std::collections::{BTreeMap, HashSet};

use pitlord_core::Graph;

use crate::evidence::diagnostic_from_evidence;
use crate::match_rules::matches_endpoint;
use crate::model::{Area, Diagnostic, Evidence, Rule};

pub fn evaluate_dependency_rule(
    rule: &Rule,
    areas: &BTreeMap<String, Area>,
    graph: &Graph,
) -> Option<Diagnostic> {
    let relations: HashSet<&str> = rule.relations.iter().map(String::as_str).collect();
    let mut evidence = Vec::new();
    let mut seen: HashSet<(u32, &str, u32)> = HashSet::new();

    for source in &graph.sources {
        if !matches_endpoint(
            source,
            &rule.from_areas,
            &rule.from_paths,
            &rule.from_exclude_paths,
            &rule.source_kinds,
            areas,
        ) {
            continue;
        }
        let Some(outgoing) = graph.outgoing.get(&source.node_id) else {
            continue;
        };
        for relationship in outgoing {
            if !relations.contains(relationship.relation.as_str()) {
                continue;
            }
            if !matches_endpoint(
                &relationship.node,
                &rule.to_areas,
                &rule.to_paths,
                &rule.to_exclude_paths,
                &rule.target_kinds,
                areas,
            ) {
                continue;
            }
            if !seen.insert((
                source.node_id,
                relationship.relation.as_str(),
                relationship.node.node_id,
            )) {
                continue;
            }
            evidence.push(Evidence {
                issue: "forbidden_dependency".to_owned(),
                source: source.clone(),
                relation: relationship.relation.clone(),
                target: Some(relationship.node.clone()),
                ..Evidence::default()
            });
        }
    }

    diagnostic_from_evidence(rule, evidence)
}
