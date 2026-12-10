use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use pitlord_core::PitlordError;

use crate::model::{Document, VERSION};
use crate::normalize::normalize_includes;

pub fn load(path: &Path) -> Result<Document, PitlordError> {
    load_candidate(path, None)
}

/// Validates a reviewed candidate using the same include resolution as an on-disk policy.
pub fn load_candidate(path: &Path, candidate: Option<Document>) -> Result<Document, PitlordError> {
    let absolute = std::path::absolute(path)
        .map_err(|err| PitlordError::policy(format!("resolve policy path: {err}")))?;
    let mut loader = PolicyLoader::default();
    let mut document = loader.load(&clean_path(&absolute), &[], candidate)?;
    document.includes.clear();
    document.normalize_and_validate()?;
    Ok(document)
}

pub fn write(path: &Path, document: &Document) -> Result<(), PitlordError> {
    let mut normalized = document.clone();
    normalized.normalize_and_validate()?;
    let mut data = serde_json::to_vec_pretty(&normalized)
        .map_err(|err| PitlordError::policy(format!("encode policy: {err}")))?;
    data.push(b'\n');
    std::fs::write(path, data)
        .map_err(|err| PitlordError::io(format!("write policy: {err}")))?;
    Ok(())
}

#[derive(Default)]
struct PolicyLoader {
    loaded: HashSet<PathBuf>,
    visiting: HashMap<PathBuf, usize>,
    stack: Vec<PathBuf>,
}

impl PolicyLoader {
    fn load(&mut self, path: &Path, chain: &[String], candidate: Option<Document>) -> Result<Document, PitlordError> {
        let path = clean_path(path);
        if self.loaded.contains(&path) {
            return Ok(Document::default());
        }
        if let Some(&index) = self.visiting.get(&path) {
            let mut cycle: Vec<String> = self.stack[index..]
                .iter()
                .map(|p| p.display().to_string())
                .collect();
            cycle.push(path.display().to_string());
            return Err(PitlordError::policy(format!(
                "policy include cycle: {}",
                cycle.join(" -> ")
            )));
        }

        let mut raw = candidate.map_or_else(|| decode_document(&path), Ok).map_err(|err| {
            if !chain.is_empty() {
                PitlordError::policy(format!("include {}: {err}", chain.join(" -> ")))
            } else {
                err
            }
        })?;
        if raw.version == 0 {
            raw.version = VERSION;
        }
        if raw.version != VERSION {
            return Err(PitlordError::policy(format!(
                "policy \"{}\" has unsupported version {}",
                path.display(),
                raw.version
            )));
        }

        let pos = self.stack.len();
        self.visiting.insert(path.clone(), pos);
        self.stack.push(path.clone());

        let mut merged = Document {
            version: VERSION,
            ..Document::default()
        };
        let base_dir = path.parent().unwrap_or_else(|| Path::new(""));
        let mut next_chain = chain.to_vec();
        next_chain.push(path.display().to_string());

        for include in normalize_includes(&raw.includes) {
            let inc_path = Path::new(&include);
            let joined = if inc_path.is_absolute() {
                inc_path.to_path_buf()
            } else {
                base_dir.join(inc_path)
            };
            let included = self.load(&clean_path(&joined), &next_chain, None)?;
            merged.areas.extend(included.areas);
            merged.rules.extend(included.rules);
        }
        merged.areas.extend(raw.areas);
        merged.rules.extend(raw.rules);

        self.stack.pop();
        self.visiting.remove(&path);
        self.loaded.insert(path);
        Ok(merged)
    }
}

fn decode_document(path: &Path) -> Result<Document, PitlordError> {
    let bytes = std::fs::read(path)
        .map_err(|err| PitlordError::io(format!("open policy \"{}\": {err}", path.display())))?;
    serde_json::from_slice(&bytes)
        .map_err(|err| PitlordError::policy(format!("decode policy \"{}\": {err}", path.display())))
}

/// Lexical path normalization matching Go `filepath.Clean` (no symlink resolution, no `\\?\`).
fn clean_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                let can_pop = matches!(out.components().next_back(), Some(Component::Normal(_)));
                if can_pop {
                    out.pop();
                } else if !path.is_absolute() {
                    out.push(component);
                }
            }
            other => out.push(other),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}
