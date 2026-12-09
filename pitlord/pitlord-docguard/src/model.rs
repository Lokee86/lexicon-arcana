use serde::{Deserialize, Deserializer, Serialize};

pub const DATASET_SCHEMA_VERSION: i64 = 1;
pub const REPORT_SCHEMA: &str = "pitlord.documentation-guard.v1";

pub const FINDING_MISSING_CODEMAP: &str = "missing_codemap";
pub const FINDING_DOCUMENTATION_NOT_CHANGED: &str = "documentation_not_changed";

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Dataset {
    pub schema_version: i64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub entries: Vec<DatasetEntry>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct DatasetEntry {
    pub entry: Entry,
    pub resolution: Resolution,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub document_path: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub target: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub kind: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Resolution {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub status: String,
    #[serde(
        default,
        skip_serializing_if = "String::is_empty",
        deserialize_with = "deserialize_null_default"
    )]
    pub resolved_path: String,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "deserialize_null_default"
    )]
    pub matches: Vec<TargetMatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_node: Option<SemanticNode>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct SemanticNode {
    pub path: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct TargetMatch {
    pub path: String,
    #[serde(rename = "is_directory", default)]
    pub is_dir: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Change {
    pub status: String,
    pub path: String,
    pub old_path: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub code: String,
    pub code_path: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub documents: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub schema: String,
    pub changed_from: String,
    pub code_files: usize,
    pub mapped_code_files: usize,
    pub changed_code: usize,
    pub changed_docs: usize,
    pub findings: Vec<Finding>,
}

impl Report {
    pub fn has_findings(&self) -> bool {
        !self.findings.is_empty()
    }
}
