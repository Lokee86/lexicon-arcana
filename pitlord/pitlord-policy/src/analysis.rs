use std::collections::{BTreeMap, BTreeSet, HashSet};

use pitlord_core::Graph;

use crate::area_cycles::{AreaEdge, area_evidence_sort_key, cyclic_area_components};
use crate::evaluate::area_index;
use crate::match_rules::{matches_any_prefix, matches_kind, matching_areas};
use crate::model::{
    AREA_ANALYSIS_SCHEMA_V1, AreaAnalysis, AreaAnalysisOptions, AreaAnalysisSummary,
    AreaDependency, AreaStatistics, DEFAULT_RELATIONS, Document, EXTERNAL_AREA, Evidence,
    OwnershipOverlap, OwnershipStatistics,
};
use crate::normalize::{normalize_kinds, normalize_prefixes, normalize_relations};

struct DependencyAccumulator {
    count: usize,
    relation_counts: BTreeMap<String, usize>,
    representative: Option<(Evidence, String)>,
}

pub fn area_paths(document: &Document) -> Vec<String> {
    let mut paths = BTreeSet::new();
    for area in &document.areas {
        for path in &area.paths {
            paths.insert(path.clone());
        }
    }
    paths.into_iter().collect()
}

pub fn analyze_areas(
    document: &Document,
    graph: &Graph,
    options: &AreaAnalysisOptions,
) -> AreaAnalysis {
    let mut scope_paths = normalize_prefixes(&options.scope_paths);
    if scope_paths.is_empty() {
        scope_paths = vec![".".to_owned()];
    }
    let scope_exclude_paths = normalize_prefixes(&options.scope_exclude_paths);
    let mut ownership_kinds = normalize_kinds(&options.ownership_kinds);
    if ownership_kinds.is_empty() {
        ownership_kinds = vec!["file".to_owned()];
    }
    let mut relations = normalize_relations(&options.relations);
    if relations.is_empty() {
        relations = DEFAULT_RELATIONS.iter().map(|s| (*s).to_owned()).collect();
    }
    let selected_relations: HashSet<String> = relations.into_iter().collect();
    let example_limit = if options.example_limit == 0 {
        20
    } else {
        options.example_limit
    };

    let areas = area_index(document);
    let mut statistics: BTreeMap<String, AreaStatistics> = BTreeMap::new();
    for area in &document.areas {
        statistics.insert(
            area.id.clone(),
            AreaStatistics {
                id: area.id.clone(),
                node_count: 0,
                kind_counts: BTreeMap::new(),
                internal_relationships: 0,
            },
        );
    }

    let mut ownership = OwnershipStatistics::default();
    let mut dependencies: BTreeMap<(String, String), DependencyAccumulator> = BTreeMap::new();
    let mut selected_relationship_count = 0usize;

    for source in &graph.sources {
        let owners = matching_areas(source, &areas);
        for owner in &owners {
            if let Some(current) = statistics.get_mut(owner) {
                current.node_count += 1;
                *current.kind_counts.entry(source.kind.clone()).or_insert(0) += 1;
            }
        }
        if matches_any_prefix(&source.path, &scope_paths)
            && !matches_any_prefix(&source.path, &scope_exclude_paths)
            && matches_kind(&source.kind, &ownership_kinds)
        {
            ownership.checked_nodes += 1;
            match owners.len() {
                0 => {
                    ownership.unowned_nodes += 1;
                    if ownership.unowned_examples.len() < example_limit {
                        ownership.unowned_examples.push(source.clone());
                    }
                }
                1 => {
                    ownership.owned_nodes += 1;
                }
                _ => {
                    ownership.overlapping_nodes += 1;
                    if ownership.overlap_examples.len() < example_limit {
                        ownership.overlap_examples.push(OwnershipOverlap {
                            node: source.clone(),
                            areas: owners.clone(),
                        });
                    }
                }
            }
        }
        if owners.is_empty() {
            continue;
        }
        let Some(outgoing) = graph.outgoing.get(&source.node_id) else {
            continue;
        };
        for relationship in outgoing {
            if !selected_relations.contains(&relationship.relation) {
                continue;
            }
            selected_relationship_count += 1;
            let mut target_owners = matching_areas(&relationship.node, &areas);
            if target_owners.is_empty() {
                target_owners.push(EXTERNAL_AREA.to_owned());
            }
            for source_area in &owners {
                for target_area in &target_owners {
                    if source_area == target_area {
                        if let Some(stats) = statistics.get_mut(source_area) {
                            stats.internal_relationships += 1;
                        }
                        continue;
                    }
                    let key = (source_area.clone(), target_area.clone());
                    let acc = dependencies
                        .entry(key)
                        .or_insert_with(|| DependencyAccumulator {
                            count: 0,
                            relation_counts: BTreeMap::new(),
                            representative: None,
                        });
                    acc.count += 1;
                    *acc.relation_counts
                        .entry(relationship.relation.clone())
                        .or_insert(0) += 1;
                    let candidate = Evidence {
                        issue: "area_dependency".to_owned(),
                        source: source.clone(),
                        relation: relationship.relation.clone(),
                        target: Some(relationship.node.clone()),
                        source_area: source_area.clone(),
                        target_area: target_area.clone(),
                        ..Evidence::default()
                    };
                    let candidate_key = area_evidence_sort_key(&candidate);
                    let replace = match &acc.representative {
                        Some((_, existing_key)) => candidate_key < *existing_key,
                        None => true,
                    };
                    if replace {
                        acc.representative = Some((candidate, candidate_key));
                    }
                }
            }
        }
    }

    let area_statistics: Vec<AreaStatistics> = statistics.into_values().collect();
    let mut area_dependencies = Vec::with_capacity(dependencies.len());
    let mut cycle_edges = Vec::new();
    for ((source_area, target_area), acc) in dependencies {
        let representative = acc
            .representative
            .map(|(ev, _)| ev)
            .unwrap_or_default();
        if target_area != EXTERNAL_AREA {
            cycle_edges.push(AreaEdge {
                from: source_area.clone(),
                to: target_area.clone(),
                evidence: representative.clone(),
            });
        }
        area_dependencies.push(AreaDependency {
            source_area,
            target_area,
            edge_count: acc.count,
            relation_counts: acc.relation_counts,
            representative,
        });
    }

    let area_ids: Vec<String> = document.areas.iter().map(|a| a.id.clone()).collect();
    let cycles = cyclic_area_components(&area_ids, &cycle_edges);
    let summary = AreaAnalysisSummary {
        source_nodes_scanned: graph.sources.len(),
        relationships_scanned: graph.relationships,
        relationships_selected: selected_relationship_count,
        area_count: area_statistics.len(),
        dependency_count: area_dependencies.len(),
        cycle_count: cycles.len(),
    };

    AreaAnalysis {
        schema: AREA_ANALYSIS_SCHEMA_V1.to_owned(),
        scope_paths,
        areas: area_statistics,
        ownership,
        dependencies: area_dependencies,
        cycles,
        summary,
    }
}
