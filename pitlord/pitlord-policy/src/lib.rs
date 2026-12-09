pub mod analysis;
pub mod area_cycles;
pub mod baseline;
pub mod checker;
pub mod dependency;
pub mod evaluate;
pub mod evidence;
pub mod filesystem;
pub mod homunculus;
pub mod load;
pub mod match_rules;
pub mod model;
pub mod normalize;
pub mod ownership;
pub mod schema;
pub mod snapshotdiff;
pub mod validate;

#[cfg(test)]
mod tests;

pub use analysis::{analyze_areas, area_paths};
pub use baseline::{BASELINE_VERSION, BaselineDocument, BaselineEntry};
pub use checker::{CheckRequest, CheckResult};
pub use evaluate::{
    build_summary, compare_expectation, evaluate, relationship_source_prefixes, required_relations,
    requires_graph, requires_repository, source_prefixes,
};
pub use homunculus::from_homunculus;
pub use load::{load, write};
pub use model::{
    AREA_ANALYSIS_SCHEMA_V1, Area, AreaAnalysis, AreaAnalysisOptions, AreaAnalysisSummary,
    AreaDependency, AreaStatistics, DEFAULT_RELATIONS, Diagnostic, Document, EXTERNAL_AREA,
    Evidence, Expectation, OwnershipOverlap, OwnershipStatistics, REPORT_SCHEMA_V1,
    RULE_FORBID_AREA_CYCLES, RULE_FORBID_CONTENT, RULE_FORBID_DEPENDENCY, RULE_FORBID_PATH,
    RULE_REQUIRE_CONTENT, RULE_REQUIRE_OWNERSHIP, RULE_REQUIRE_PATH, Report, Rule, Summary,
    VERSION,
};
pub use schema::{BASELINE_SCHEMA_V1_BYTES, POLICY_SCHEMA_V1_BYTES, schema_bytes};
pub use snapshotdiff::{
    DIFF_SCHEMA_V1, DiffFinding, DiffResult, DiffSummary, changed_files_between,
    plan_scoped_document,
};
