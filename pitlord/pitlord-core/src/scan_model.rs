use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const SCAN_SCHEMA: &str = "pitlord.scan.v1";

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    High,
    Critical,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }

    pub fn rank(self) -> u8 {
        match self {
            Self::Critical => 4,
            Self::High => 3,
            Self::Warning => 2,
            Self::Info => 1,
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Disposition {
    Advisory,
    Guard,
}

impl Disposition {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Advisory => "advisory",
            Self::Guard => "guard",
        }
    }

    pub fn rank(self) -> u8 {
        match self {
            Self::Guard => 2,
            Self::Advisory => 1,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Scope {
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    pub kind: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct SourceSpan {
    pub path: String,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub start_line: u32,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub start_column: u32,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub end_line: u32,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub end_column: u32,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum Applicability {
    #[serde(rename = "machine-applicable")]
    Machine,
    #[serde(rename = "maybe-incorrect")]
    Maybe,
    #[serde(rename = "has-placeholders")]
    HasPlaceholders,
    #[serde(rename = "unspecified")]
    Unspecified,
    #[serde(rename = "manual")]
    Manual,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct TextEdit {
    pub span: SourceSpan,
    pub replacement: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SuggestedFix {
    pub message: String,
    pub applicability: Applicability,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<TextEdit>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rule_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub analyzer: String,
    pub detector: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub language: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    pub disposition: Disposition,
    pub severity: Severity,
    pub scope: Scope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<SourceSpan>,
    pub summary: String,
    pub rationale: String,
    pub evidence: Vec<Evidence>,
    pub required_outcome: String,
    pub recommended_action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_fix: Option<SuggestedFix>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub finding_count: usize,
    pub advisory: usize,
    pub guard: usize,
    pub info: usize,
    pub warnings: usize,
    pub high: usize,
    pub critical: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ScanResult {
    pub schema: String,
    pub scope: Scope,
    pub findings: Vec<Finding>,
    pub summary: Summary,
}

/// Deterministic `pitlord.scan.v1` finalization: stable 5-key sort + summary counts.
pub fn finalize_scan_result(mut result: ScanResult) -> ScanResult {
    result.findings.sort_by(|lhs, rhs| {
        rhs.disposition
            .rank()
            .cmp(&lhs.disposition.rank())
            .then_with(|| rhs.severity.rank().cmp(&lhs.severity.rank()))
            .then_with(|| lhs.detector.cmp(&rhs.detector))
            .then_with(|| lhs.scope.path.cmp(&rhs.scope.path))
            .then_with(|| lhs.id.cmp(&rhs.id))
    });
    let mut summary = Summary {
        finding_count: result.findings.len(),
        ..Summary::default()
    };
    for f in &result.findings {
        match f.disposition {
            Disposition::Advisory => summary.advisory += 1,
            Disposition::Guard => summary.guard += 1,
        }
        match f.severity {
            Severity::Info => summary.info += 1,
            Severity::Warning => summary.warnings += 1,
            Severity::High => summary.high += 1,
            Severity::Critical => summary.critical += 1,
        }
    }
    result.summary = summary;
    result
}

/// Deterministic `detector:<16 hex chars>` SHA-256 finding ID matching Go `findingID`.
pub fn finding_id(detector: &str, key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(detector.as_bytes());
    hasher.update(b"\x00");
    hasher.update(key.as_bytes());
    let digest = hasher.finalize();
    format!("{detector}:{}", hex_prefix_8(&digest))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_encode(&digest)
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_prefix_8(bytes: &[u8]) -> String {
    hex_encode(&bytes[..8])
}
