pub mod analyzer;
pub mod boundary_bypass;
pub mod boundary_cohesion;
pub mod cross_file_intermediary_bypass;
pub mod dependency_depth;
pub mod dependency_knots;
pub mod dependency_pressure;
pub mod hub_bottleneck;
pub mod impact_blast_radius;
pub mod prepared;
pub mod rust_clippy;
pub mod semantic_capability;
pub mod semantic_swallowed_error;
pub mod semantic_unobserved_outcome;
pub mod source_role;
pub mod symbol_intermediary_bypass;
pub mod unstable_dependency_direction;

pub use analyzer::{
    Analyzer, AnalyzerContext, AnalyzerGroup, AnalyzerMetadata, AnalyzerRegistry, ScanEngine,
    ScanInput, analyzers_require_graph, analyzers_require_prepared_graph, apply_guard_analyzers,
    normalize_analyzer_finding, normalize_path_prefix, selected_guard_analyzers,
};
pub use boundary_bypass::{
    BoundaryBypassAnalyzer, DETECTOR_BOUNDARY_BYPASS, detect_boundary_bypass,
    detect_boundary_bypass_with_prepared, nested_file_ownership,
};
pub use boundary_cohesion::{
    BoundaryCohesionAnalyzer, DETECTOR_BOUNDARY_COHESION, detect_boundary_cohesion,
    detect_boundary_cohesion_with_prepared,
};
pub use cross_file_intermediary_bypass::{
    CrossFileIntermediaryBypassAnalyzer, DETECTOR_CROSS_FILE_INTERMEDIARY_BYPASS,
    detect_cross_file_intermediary_bypass,
};
pub use dependency_depth::{
    DETECTOR_DEPENDENCY_DEPTH, DependencyDepthAnalyzer, detect_dependency_depth,
};
pub use dependency_knots::{
    DETECTOR_DEPENDENCY_KNOTS, DependencyKnotsAnalyzer, detect_dependency_knots,
};
pub use dependency_pressure::{
    DETECTOR_DEPENDENCY_PRESSURE, DependencyPressureAnalyzer, detect_dependency_pressure,
};
pub use hub_bottleneck::{DETECTOR_HUB_BOTTLENECK, HubBottleneckAnalyzer, detect_hub_bottlenecks};
pub use impact_blast_radius::{
    DETECTOR_IMPACT_BLAST_RADIUS, ImpactBlastRadiusAnalyzer, detect_impact_blast_radius,
    detect_impact_blast_radius_with_prepared,
};
pub use prepared::{
    BEHAVIORAL_RELATIONS, DEPENDENCY_DEPTH_RELATIONS, DEPENDENCY_KNOT_RELATIONS,
    DEPENDENCY_RELATIONS, FileAdjGraph, FileId, PreparedScanGraph, RegionId, RegionTable,
    SourceRoleFlags, active_outgoing_degrees, is_highly_reused_central_hub, median_int,
    normalized_unit_path, percentile, strongly_connected_components, summarized_paths,
};
pub use rust_clippy::{
    ANALYZER_CLIPPY, ClippyCommandRunner, DEFAULT_CLIPPY_TIMEOUT, RustClippyAnalyzer,
    StdClippyCommandRunner, analyze_clippy_with_runner, parse_clippy_output, resolve_cargo_manifest,
};
pub use semantic_capability::{SemanticCapability, validate_analyzer_capabilities};
pub use semantic_swallowed_error::{ANALYZER_SWALLOWED_ERROR, SwallowedErrorAnalyzer};
pub use semantic_unobserved_outcome::{ANALYZER_UNOBSERVED_OUTCOME, UnobservedOutcomeAnalyzer};
pub use source_role::{
    SourceRole, classify_source_role, is_compatibility_path, is_conventional_composition_seam,
};
pub use symbol_intermediary_bypass::{
    DETECTOR_SYMBOL_INTERMEDIARY_BYPASS, SymbolIntermediaryBypassAnalyzer,
    detect_symbol_intermediary_bypass, excluded_symbol_bypass_path,
};
pub use unstable_dependency_direction::{
    DETECTOR_UNSTABLE_DEPENDENCY_DIRECTION, UnstableDependencyDirectionAnalyzer,
    detect_unstable_dependency_direction,
};
