use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use pitlord_core::{Node, PitlordError, hex_encode};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

use crate::model::{Diagnostic, Evidence};

pub const BASELINE_VERSION: u32 = 1;

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaselineDocument {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub version: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub entries: Vec<BaselineEntry>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaselineEntry {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub fingerprint: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub rule_id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub issue: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub source: String,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub relation: String,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub target: String,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub areas: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub source_area: String,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub target_area: String,
}

/// Computes canonical `sha256:` evidence fingerprint from `(rule_id, evidence)`.
pub fn fingerprint(rule_id: &str, evidence: &Evidence) -> String {
    let mut areas = evidence.areas.clone();
    areas.sort();

    let mut hasher = Sha256::new();
    hasher.update(rule_id.as_bytes());
    hasher.update(b"\x00");
    hasher.update(evidence.issue.as_bytes());
    hasher.update(b"\x00");
    update_node_identity(&mut hasher, &evidence.source);
    hasher.update(b"\x00");
    hasher.update(evidence.relation.as_bytes());
    hasher.update(b"\x00");
    if let Some(target) = &evidence.target {
        update_node_identity(&mut hasher, target);
    }
    hasher.update(b"\x00");
    for (idx, area) in areas.iter().enumerate() {
        if idx > 0 {
            hasher.update(b",");
        }
        hasher.update(area.as_bytes());
    }
    hasher.update(b"\x00");
    hasher.update(evidence.source_area.as_bytes());
    hasher.update(b"\x00");
    hasher.update(evidence.target_area.as_bytes());

    let digest = hasher.finalize();
    format!("sha256:{}", hex_encode(&digest))
}

fn update_node_identity(hasher: &mut Sha256, node: &Node) {
    if !node.identity.is_empty() {
        hasher.update(b"identity:");
        hasher.update(node.identity.as_bytes());
        return;
    }
    if !node.key.is_empty() {
        hasher.update(b"key:");
        hasher.update(node.key.as_bytes());
        return;
    }
    hasher.update(b"fallback:");
    hasher.update(node.kind.as_bytes());
    hasher.update(b"\x00");
    hasher.update(node.path.as_bytes());
    hasher.update(b"\x00");
    hasher.update(node.name.as_bytes());
    if let Some(span) = &node.span {
        hasher.update(b"\x00");
        hasher.update(span.start_line.to_string().as_bytes());
        hasher.update(b"\x00");
        hasher.update(span.start_column.to_string().as_bytes());
        hasher.update(b"\x00");
        hasher.update(span.end_line.to_string().as_bytes());
        hasher.update(b"\x00");
        hasher.update(span.end_column.to_string().as_bytes());
    }
}

pub fn build(diagnostics: &[Diagnostic]) -> BaselineDocument {
    let mut by_fp: BTreeMap<String, BaselineEntry> = BTreeMap::new();
    for diagnostic in diagnostics {
        for evidence in &diagnostic.evidence {
            let fp = fingerprint(&diagnostic.rule_id, evidence);
            let mut areas = evidence.areas.clone();
            areas.sort();
            let entry = BaselineEntry {
                fingerprint: fp.clone(),
                rule_id: diagnostic.rule_id.clone(),
                issue: evidence.issue.clone(),
                source: evidence.source.path.clone(),
                relation: evidence.relation.clone(),
                target: evidence
                    .target
                    .as_ref()
                    .map_or_else(String::new, |t| t.path.clone()),
                areas,
                source_area: evidence.source_area.clone(),
                target_area: evidence.target_area.clone(),
            };
            by_fp.insert(fp, entry);
        }
    }
    BaselineDocument {
        version: BASELINE_VERSION,
        entries: by_fp.into_values().collect(),
    }
}

pub fn load(path: &Path) -> Result<BaselineDocument, PitlordError> {
    let bytes = std::fs::read(path)
        .map_err(|err| PitlordError::io(format!("open baseline: {err}")))?;
    let document: BaselineDocument = serde_json::from_slice(&bytes)
        .map_err(|err| PitlordError::policy(format!("decode baseline: {err}")))?;
    validate(&document)?;
    Ok(document)
}

pub fn write(path: &Path, document: &BaselineDocument) -> Result<(), PitlordError> {
    let mut to_write = document.clone();
    if to_write.version == 0 {
        to_write.version = BASELINE_VERSION;
    }
    validate(&to_write)?;
    let mut data = serde_json::to_vec_pretty(&to_write)
        .map_err(|err| PitlordError::policy(format!("encode baseline: {err}")))?;
    data.push(b'\n');
    std::fs::write(path, data)
        .map_err(|err| PitlordError::io(format!("write baseline: {err}")))?;
    Ok(())
}

pub fn validate(document: &BaselineDocument) -> Result<(), PitlordError> {
    if document.version != BASELINE_VERSION {
        return Err(PitlordError::policy(format!(
            "unsupported baseline version {}",
            document.version
        )));
    }
    let mut seen = HashSet::with_capacity(document.entries.len());
    for (index, entry) in document.entries.iter().enumerate() {
        if !entry.fingerprint.starts_with("sha256:") {
            return Err(PitlordError::policy(format!(
                "baseline entry {} has invalid fingerprint \"{}\"",
                index + 1,
                entry.fingerprint
            )));
        }
        if entry.rule_id.is_empty() || entry.issue.is_empty() {
            return Err(PitlordError::policy(format!(
                "baseline entry {} is missing rule_id or issue",
                index + 1
            )));
        }
        if !seen.insert(&entry.fingerprint) {
            return Err(PitlordError::policy(format!(
                "duplicate baseline fingerprint \"{}\"",
                entry.fingerprint
            )));
        }
    }
    Ok(())
}

pub fn apply(document: &BaselineDocument, diagnostics: &[Diagnostic]) -> (Vec<Diagnostic>, usize) {
    let known: HashSet<&str> = document
        .entries
        .iter()
        .map(|entry| entry.fingerprint.as_str())
        .collect();
    let mut filtered = Vec::with_capacity(diagnostics.len());
    let mut suppressed = 0usize;

    for diagnostic in diagnostics {
        let mut remaining = Vec::with_capacity(diagnostic.evidence.len());
        for evidence in &diagnostic.evidence {
            let fp = fingerprint(&diagnostic.rule_id, evidence);
            if known.contains(fp.as_str()) {
                suppressed += 1;
            } else {
                remaining.push(evidence.clone());
            }
        }
        if remaining.is_empty() {
            continue;
        }
        filtered.push(Diagnostic {
            rule_id: diagnostic.rule_id.clone(),
            message: diagnostic.message.clone(),
            severity: diagnostic.severity.clone(),
            evidence: remaining,
        });
    }

    (filtered, suppressed)
}
