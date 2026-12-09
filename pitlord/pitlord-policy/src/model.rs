use std::collections::BTreeMap;

use pitlord_core::Node;
use serde::{Deserialize, Deserializer, Serialize};

pub const VERSION: u32 = 1;
pub const EXTERNAL_AREA: &str = "<external>";

pub const REPORT_SCHEMA_V1: &str = "pitlord.report.v1";
pub const AREA_ANALYSIS_SCHEMA_V1: &str = "pitlord.area-analysis.v1";

pub const RULE_FORBID_DEPENDENCY: &str = "forbid_dependency";
pub const RULE_REQUIRE_OWNERSHIP: &str = "require_ownership";
pub const RULE_FORBID_AREA_CYCLES: &str = "forbid_area_cycles";
pub const RULE_FORBID_CONTENT: &str = "forbid_content";
pub const RULE_REQUIRE_CONTENT: &str = "require_content";
pub const RULE_REQUIRE_PATH: &str = "require_path";
pub const RULE_FORBID_PATH: &str = "forbid_path";

pub const DEFAULT_RELATIONS: &[&str] = &[
    "calls",
    "communicates-with",
    "depends-on",
    "extends",
    "implements",
    "imports",
    "includes",
    "observed-calls",
    "references",
    "routes-to",
];

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub version: u32,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub includes: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub areas: Vec<Area>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub rules: Vec<Rule>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Area {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub description: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub paths: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub exclude_paths: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub kinds: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty",
        rename = "type"
    )]
    pub rule_type: String,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub message: String,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub severity: String,

    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub from_areas: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub to_areas: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub from_paths: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub to_paths: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub from_exclude_paths: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub to_exclude_paths: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub source_kinds: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub target_kinds: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub relations: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub areas: Vec<String>,

    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub scope_paths: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub scope_exclude_paths: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "is_false"
    )]
    pub allow_unowned: bool,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "is_false"
    )]
    pub allow_overlaps: bool,

    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub include_paths: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub exclude_paths: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub literal: String,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub regex: String,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub pattern: String,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub pattern_type: String,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub path: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    pub issue: String,
    pub source: Node,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub relation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Node>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub areas: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_area: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_area: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub rule_id: String,
    pub message: String,
    pub severity: String,
    pub evidence: Vec<Evidence>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub rules_checked: usize,
    pub source_nodes_scanned: usize,
    pub relationships_scanned: usize,
    pub errors: usize,
    pub warnings: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub suppressed_evidence: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Expectation {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expected_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actual_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unexpected_ids: Vec<String>,
    pub matched: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub schema: String,
    pub snapshot: String,
    pub policy_source: String,
    pub diagnostics: Vec<Diagnostic>,
    pub summary: Summary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expectation: Option<Expectation>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AreaAnalysisOptions {
    pub scope_paths: Vec<String>,
    pub scope_exclude_paths: Vec<String>,
    pub ownership_kinds: Vec<String>,
    pub relations: Vec<String>,
    pub example_limit: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct AreaAnalysis {
    pub schema: String,
    pub scope_paths: Vec<String>,
    pub areas: Vec<AreaStatistics>,
    pub ownership: OwnershipStatistics,
    pub dependencies: Vec<AreaDependency>,
    pub cycles: Vec<Vec<String>>,
    pub summary: AreaAnalysisSummary,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct AreaStatistics {
    pub id: String,
    pub node_count: usize,
    pub kind_counts: BTreeMap<String, usize>,
    pub internal_relationships: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct OwnershipStatistics {
    pub checked_nodes: usize,
    pub owned_nodes: usize,
    pub unowned_nodes: usize,
    pub overlapping_nodes: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unowned_examples: Vec<Node>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overlap_examples: Vec<OwnershipOverlap>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct OwnershipOverlap {
    pub node: Node,
    pub areas: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct AreaDependency {
    pub source_area: String,
    pub target_area: String,
    pub edge_count: usize,
    pub relation_counts: BTreeMap<String, usize>,
    pub representative: Evidence,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct AreaAnalysisSummary {
    pub source_nodes_scanned: usize,
    pub relationships_scanned: usize,
    pub relationships_selected: usize,
    pub area_count: usize,
    pub dependency_count: usize,
    pub cycle_count: usize,
}
