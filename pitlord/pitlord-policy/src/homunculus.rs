use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use pitlord_core::PitlordError;
use serde::Deserialize;

use crate::model::{Area, Document, RULE_FORBID_DEPENDENCY, Rule, VERSION};
use crate::normalize::normalize_path;

#[derive(Debug, Default, Deserialize)]
struct HomunculusManifest {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    architecture: HomunculusArchitecture,
    #[serde(default)]
    mutations: Vec<HomunculusMutation>,
}

#[derive(Debug, Default, Deserialize)]
struct HomunculusArchitecture {
    #[serde(default)]
    areas: Vec<String>,
    #[serde(default)]
    forbidden: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
struct HomunculusMutation {
    #[serde(default)]
    expected_diagnostics: Vec<String>,
}

pub fn from_homunculus(path: &Path) -> Result<(Document, Vec<String>), PitlordError> {
    let data = std::fs::read(path)
        .map_err(|err| PitlordError::io(format!("read Homunculus manifest: {err}")))?;
    let manifest: HomunculusManifest = serde_json::from_slice(&data)
        .map_err(|err| PitlordError::policy(format!("decode Homunculus manifest: {err}")))?;
    if manifest.version == 0 {
        return Err(PitlordError::policy("Homunculus manifest has no version"));
    }

    let mut areas = HashSet::with_capacity(manifest.architecture.areas.len());
    let mut document = Document {
        version: VERSION,
        ..Document::default()
    };
    for raw_area in &manifest.architecture.areas {
        let area = normalize_path(raw_area);
        if area.is_empty() || !areas.insert(area.clone()) {
            continue;
        }
        document.areas.push(Area {
            id: area.clone(),
            paths: vec![area],
            ..Area::default()
        });
    }

    for forbidden in &manifest.architecture.forbidden {
        let (from, to) = parse_forbidden(forbidden)?;
        if !areas.is_empty() {
            if !areas.contains(&from) {
                return Err(PitlordError::policy(format!(
                    "forbidden dependency \"{forbidden}\" references unknown area \"{from}\""
                )));
            }
            if !areas.contains(&to) {
                return Err(PitlordError::policy(format!(
                    "forbidden dependency \"{forbidden}\" references unknown area \"{to}\""
                )));
            }
        }
        document.rules.push(Rule {
            id: format!("{}-must-not-access-{}", slug(&from), slug(&to)),
            rule_type: RULE_FORBID_DEPENDENCY.to_owned(),
            message: format!("{from} must not access {to}"),
            severity: "error".to_owned(),
            from_areas: vec![from],
            to_areas: vec![to],
            relations: vec!["calls".to_owned(), "imports".to_owned()],
            ..Rule::default()
        });
    }

    document
        .normalize_and_validate()
        .map_err(|err| PitlordError::policy(format!("build policy from Homunculus manifest: {err}")))?;

    let mut expected_set = BTreeSet::new();
    for mutation in &manifest.mutations {
        for id in &mutation.expected_diagnostics {
            let trimmed = id.trim();
            if !trimmed.is_empty() {
                expected_set.insert(trimmed.to_owned());
            }
        }
    }

    Ok((document, expected_set.into_iter().collect()))
}

fn parse_forbidden(value: &str) -> Result<(String, String), PitlordError> {
    let parts: Vec<&str> = value.split("->").collect();
    if parts.len() != 2 {
        return Err(PitlordError::policy(format!(
            "invalid Homunculus forbidden dependency \"{value}\"; expected 'from -> to'"
        )));
    }
    let from = normalize_path(parts[0]);
    let to = normalize_path(parts[1]);
    if from.is_empty() || to.is_empty() {
        return Err(PitlordError::policy(format!(
            "invalid Homunculus forbidden dependency \"{value}\""
        )));
    }
    Ok((from, to))
}

pub(crate) fn slug(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut last_dash = false;
    for ch in value.to_lowercase().chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            last_dash = false;
            continue;
        }
        if !out.is_empty() && !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_matches('-').to_owned()
}
