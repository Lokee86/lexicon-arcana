use std::collections::BTreeMap;

use pitlord_core::Node;
use pitlord_core::path::posix_dir;

use crate::model::Area;
use crate::normalize::normalize_path;

#[derive(Clone, Debug)]
pub struct CompiledGlob {
    regex: Option<regex::Regex>,
}

impl CompiledGlob {
    pub fn compile(glob: &str) -> Self {
        Self {
            regex: compile_glob_regex(glob),
        }
    }

    pub fn is_match(&self, candidate: &str) -> bool {
        self.regex
            .as_ref()
            .is_some_and(|re| re.is_match(candidate))
    }
}

fn compile_glob_regex(glob: &str) -> Option<regex::Regex> {
    let mut pattern = String::with_capacity(glob.len() * 2 + 2);
    pattern.push('^');
    let bytes = glob.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'*' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                    i += 1;
                    if i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                        pattern.push_str("(?:.*/)?");
                        i += 1;
                    } else {
                        pattern.push_str(".*");
                    }
                } else {
                    pattern.push_str("[^/]*");
                }
                i += 1;
            }
            b'?' => {
                pattern.push_str("[^/]");
                i += 1;
            }
            b'[' => {
                let rel_end = glob[i + 1..].find(']')?;
                let end = i + 1 + rel_end;
                pattern.push_str(&glob[i..=end]);
                i = end + 1;
            }
            _ => {
                let ch = glob[i..].chars().next()?;
                let len = ch.len_utf8();
                let mut buf = [0u8; 4];
                let s = ch.encode_utf8(&mut buf);
                pattern.push_str(&regex::escape(s));
                i += len;
            }
        }
    }
    pattern.push('$');
    regex::Regex::new(&pattern).ok()
}

pub fn matches_glob(candidate: &str, glob: &str) -> bool {
    CompiledGlob::compile(glob).is_match(candidate)
}

pub fn matches_any_compiled_glob(candidate: &str, globs: &[CompiledGlob]) -> bool {
    globs.iter().any(|g| g.is_match(candidate))
}

pub fn matches_any_glob_or_parent(candidate: &str, globs: &[CompiledGlob]) -> bool {
    if matches_any_compiled_glob(candidate, globs) {
        return true;
    }
    let mut parent = posix_dir(candidate);
    while parent != "." && parent != "/" {
        if matches_any_compiled_glob(parent, globs) {
            return true;
        }
        let next = posix_dir(parent);
        if next == parent {
            break;
        }
        parent = next;
    }
    false
}

pub fn matches_any_prefix(path: &str, prefixes: &[String]) -> bool {
    if prefixes.is_empty() {
        return false;
    }
    let path = normalize_path(path);
    for prefix in prefixes {
        if prefix == "."
            || path == *prefix
            || (path.len() > prefix.len()
                && path.starts_with(prefix.as_str())
                && path.as_bytes()[prefix.len()] == b'/')
        {
            return true;
        }
    }
    false
}

pub fn matches_kind(kind: &str, kinds: &[String]) -> bool {
    if kinds.is_empty() {
        return true;
    }
    let normalized = kind.trim().to_ascii_lowercase();
    kinds.iter().any(|candidate| *candidate == normalized)
}

pub fn matches_area(node: &Node, area: &Area) -> bool {
    matches_any_prefix(&node.path, &area.paths)
        && !matches_any_prefix(&node.path, &area.exclude_paths)
        && matches_kind(&node.kind, &area.kinds)
}

pub fn matching_areas(node: &Node, areas: &BTreeMap<String, Area>) -> Vec<String> {
    let mut matches = Vec::new();
    for (id, area) in areas {
        if matches_area(node, area) {
            matches.push(id.clone());
        }
    }
    matches
}

pub fn matches_endpoint(
    node: &Node,
    area_ids: &[String],
    paths: &[String],
    exclude_paths: &[String],
    kinds: &[String],
    areas: &BTreeMap<String, Area>,
) -> bool {
    if !matches_kind(&node.kind, kinds) {
        return false;
    }
    if !paths.is_empty()
        && matches_any_prefix(&node.path, paths)
        && !matches_any_prefix(&node.path, exclude_paths)
    {
        return true;
    }
    for area_id in area_ids {
        if let Some(area) = areas.get(area_id) {
            if matches_area(node, area) {
                return true;
            }
        }
    }
    false
}
