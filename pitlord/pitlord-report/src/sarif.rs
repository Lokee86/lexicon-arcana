use std::collections::BTreeMap;

use pitlord_core::{Node, SourceSpan};
use serde::Serialize;
use serde_json::Value;

pub(crate) const SARIF_VERSION: &str = "2.1.0";
pub(crate) const SARIF_SCHEMA: &str = "https://json.schemastore.org/sarif-2.1.0.json";

#[derive(Debug, Serialize)]
pub(crate) struct SarifLog {
    pub version: &'static str,
    #[serde(rename = "$schema")]
    pub schema: &'static str,
    pub runs: Vec<SarifRun>,
}

#[derive(Debug, Serialize)]
pub(crate) struct SarifRun {
    pub tool: SarifTool,
    pub results: Vec<SarifResult>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, Value>,
}

#[derive(Debug, Serialize)]
pub(crate) struct SarifTool {
    pub driver: SarifDriver,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SarifDriver {
    pub name: &'static str,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub information_uri: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<SarifRule>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SarifRule {
    pub id: String,
    pub short_description: SarifMessage,
    pub default_configuration: SarifConfig,
}

#[derive(Debug, Serialize)]
pub(crate) struct SarifConfig {
    pub level: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SarifResult {
    pub rule_id: String,
    pub level: &'static str,
    pub message: SarifMessage,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<SarifLocation>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub related_locations: Vec<SarifLocation>,
    pub partial_fingerprints: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, Value>,
}

#[derive(Debug, Serialize)]
pub(crate) struct SarifMessage {
    pub text: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SarifLocation {
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub id: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<SarifMessage>,
    pub physical_location: SarifPhysicalLocation,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SarifPhysicalLocation {
    pub artifact_location: SarifArtifactLocation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<SarifRegion>,
}

#[derive(Debug, Serialize)]
pub(crate) struct SarifArtifactLocation {
    pub uri: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SarifRegion {
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub start_line: u32,
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub start_column: u32,
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub end_line: u32,
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub end_column: u32,
}

fn is_zero_usize(value: &usize) -> bool {
    *value == 0
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

pub(crate) fn location_for_node(node: &Node, id: usize, message: &str) -> SarifLocation {
    let mut uri = node.path.clone();
    let mut region = None;
    if let Some(span) = &node.span
        && span.start_line > 0
    {
        uri = span.path.clone();
        region = Some(SarifRegion {
            start_line: span.start_line,
            start_column: span.start_column,
            end_line: span.end_line,
            end_column: span.end_column,
        });
    }
    SarifLocation {
        id,
        message: Some(SarifMessage {
            text: message.to_owned(),
        }),
        physical_location: SarifPhysicalLocation {
            artifact_location: SarifArtifactLocation { uri },
            region,
        },
    }
}

pub(crate) fn location_for_source_span(
    span: &SourceSpan,
    id: usize,
    message: Option<&str>,
) -> SarifLocation {
    let region = if span.start_line > 0 {
        Some(SarifRegion {
            start_line: span.start_line,
            start_column: span.start_column,
            end_line: span.end_line,
            end_column: span.end_column,
        })
    } else {
        None
    };
    SarifLocation {
        id,
        message: message.map(|text| SarifMessage {
            text: text.to_owned(),
        }),
        physical_location: SarifPhysicalLocation {
            artifact_location: SarifArtifactLocation {
                uri: span.path.clone(),
            },
            region,
        },
    }
}

pub(crate) fn policy_sarif_level(severity: &str) -> &'static str {
    if severity == "warning" {
        "warning"
    } else {
        "error"
    }
}
