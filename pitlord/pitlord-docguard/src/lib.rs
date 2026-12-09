pub mod codefiles;
pub mod dataset;
pub mod evaluate;
pub mod git;
pub mod model;
pub mod report;

pub use codefiles::{extract_code_files, load_code_files};
pub use dataset::{CodemapProvider, DdocsCliProvider, decode_dataset, load_dataset, resolve_ddocs_command};
pub use evaluate::evaluate;
pub use git::{ChangeDetector, GitCliChangeDetector, load_changes, parse_changes};
pub use model::{
    Change, DATASET_SCHEMA_VERSION, Dataset, DatasetEntry, Entry,
    FINDING_DOCUMENTATION_NOT_CHANGED, FINDING_MISSING_CODEMAP, Finding, REPORT_SCHEMA, Report,
    Resolution, SemanticNode, TargetMatch,
};
pub use report::{format_report_text, write_report_json, write_report_text};

#[cfg(test)]
mod tests;
