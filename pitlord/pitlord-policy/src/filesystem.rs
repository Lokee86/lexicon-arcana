use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use pitlord_core::path::posix_base;
use pitlord_core::{Node, Span};

use crate::evidence::diagnostic_from_evidence;
use crate::match_rules::{CompiledGlob, matches_any_glob_or_parent};
use crate::model::{
    Diagnostic, Document, Evidence, RULE_FORBID_CONTENT, RULE_FORBID_PATH, RULE_REQUIRE_CONTENT,
    RULE_REQUIRE_PATH, Rule,
};

pub const IGNORED_REPOSITORY_DIRS: &[&str] = &[
    ".git",
    ".worktrees",
    ".workingtrees",
    ".godot",
    "node_modules",
    "__pycache__",
    ".arcana",
    ".lexicon",
    ".grimoire",
    ".pitlord",
    ".ddocs",
    ".homunculus",
    ".cantrip",
    ".incubus",
    ".ritual",
    ".warlock",
    ".obsidian",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepoEntry {
    pub path: String,
    pub is_dir: bool,
}

enum ContentMatcher {
    Literal(Vec<u8>),
    Regex(regex::bytes::Regex),
}

impl ContentMatcher {
    fn from_rule(rule: &Rule) -> Self {
        let (pattern, pattern_type) = if !rule.literal.is_empty() {
            (rule.literal.as_str(), "literal")
        } else if !rule.regex.is_empty() {
            (rule.regex.as_str(), "regex")
        } else {
            (rule.pattern.as_str(), rule.pattern_type.as_str())
        };
        if pattern_type == "regex" {
            let compiled = regex::bytes::Regex::new(pattern)
                .expect("content rule regex must be validated before evaluation");
            Self::Regex(compiled)
        } else {
            Self::Literal(pattern.as_bytes().to_vec())
        }
    }

    fn is_match(&self, line: &[u8]) -> bool {
        match self {
            Self::Literal(needle) => {
                if needle.is_empty() {
                    true
                } else {
                    line.windows(needle.len()).any(|w| w == needle.as_slice())
                }
            }
            Self::Regex(re) => re.is_match(line),
        }
    }
}

struct CompiledContentRule<'a> {
    rule: &'a Rule,
    include_globs: Vec<CompiledGlob>,
    exclude_globs: Vec<CompiledGlob>,
    matcher: ContentMatcher,
}

pub fn is_ignored_repository_directory(name: &str) -> bool {
    IGNORED_REPOSITORY_DIRS.contains(&name)
}

pub fn repository_search_roots(document: &Document) -> Vec<String> {
    let mut roots = BTreeSet::new();
    for rule in &document.rules {
        match rule.rule_type.as_str() {
            RULE_FORBID_CONTENT | RULE_REQUIRE_CONTENT => {
                for pattern in &rule.include_paths {
                    roots.insert(repository_search_root(pattern));
                }
            }
            RULE_REQUIRE_PATH | RULE_FORBID_PATH => {
                roots.insert(repository_search_root(&rule.path));
            }
            _ => {}
        }
    }

    let mut result = Vec::with_capacity(roots.len());
    for candidate in &roots {
        let mut covered = false;
        let candidate_slash = format!("{candidate}/");
        for parent in &roots {
            if candidate == parent {
                continue;
            }
            if parent == "." {
                covered = true;
                break;
            }
            let parent_prefix = format!("{}/", parent.trim_end_matches('/'));
            if candidate_slash.starts_with(&parent_prefix) {
                covered = true;
                break;
            }
        }
        if !covered {
            result.push(candidate.clone());
        }
    }
    if result.is_empty() {
        return vec![".".to_owned()];
    }
    result
}

fn repository_search_root(pattern: &str) -> String {
    let Some(wildcard) = pattern.find(['*', '?', '[']) else {
        return pattern.to_owned();
    };
    let prefix = &pattern[..wildcard];
    if let Some(stripped) = prefix.strip_suffix('/') {
        if stripped.is_empty() {
            ".".to_owned()
        } else {
            stripped.to_owned()
        }
    } else {
        let root = pitlord_core::path::posix_dir(prefix);
        if root.is_empty() {
            ".".to_owned()
        } else {
            root.to_owned()
        }
    }
}

pub fn repository_entries_for_document(root: &Path, document: &Document) -> Vec<RepoEntry> {
    let root = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    let search_roots = repository_search_roots(document);
    let mut seen: BTreeMap<String, RepoEntry> = BTreeMap::new();

    for search_root in search_roots {
        let full = if search_root == "." {
            root.to_path_buf()
        } else {
            join_slash_path(root, &search_root)
        };
        let Ok(meta) = std::fs::metadata(&full) else {
            continue;
        };
        if !meta.is_dir() {
            seen.insert(
                search_root.clone(),
                RepoEntry {
                    path: search_root,
                    is_dir: false,
                },
            );
            continue;
        }

        let initial_rel = if search_root == "." {
            String::new()
        } else {
            search_root
        };
        let mut stack: Vec<(PathBuf, String)> = vec![(full, initial_rel)];
        while let Some((dir_path, rel)) = stack.pop() {
            if !rel.is_empty() {
                if is_ignored_repository_directory(posix_base(&rel)) {
                    continue;
                }
                seen.insert(
                    rel.clone(),
                    RepoEntry {
                        path: rel.clone(),
                        is_dir: true,
                    },
                );
            }
            let Ok(read_dir) = std::fs::read_dir(&dir_path) else {
                continue;
            };
            for entry_res in read_dir {
                let Ok(entry) = entry_res else {
                    continue;
                };
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                let name = entry.file_name().to_string_lossy().into_owned();
                let child_rel = if rel.is_empty() {
                    name.clone()
                } else {
                    format!("{rel}/{name}")
                };
                if ft.is_dir() {
                    if is_ignored_repository_directory(&name) {
                        continue;
                    }
                    stack.push((entry.path(), child_rel));
                } else {
                    seen.insert(
                        child_rel.clone(),
                        RepoEntry {
                            path: child_rel,
                            is_dir: false,
                        },
                    );
                }
            }
        }
    }

    seen.into_values().collect()
}

fn join_slash_path(root: &Path, slash_rel: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for segment in slash_rel.split('/') {
        if !segment.is_empty() && segment != "." {
            path.push(segment);
        }
    }
    path
}

/// Evaluates all repository rules (`forbid_content`, `require_content`, `require_path`, `forbid_path`)
/// in a single filesystem walk and single read per matched file.
pub fn evaluate_repository_rules(document: &Document, repository_root: &Path) -> Vec<Diagnostic> {
    let root = if repository_root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        repository_root
    };
    let entries = repository_entries_for_document(root, document);

    let mut content_rules: Vec<CompiledContentRule<'_>> = Vec::new();
    let mut diagnostics = Vec::new();

    for rule in &document.rules {
        match rule.rule_type.as_str() {
            RULE_FORBID_CONTENT | RULE_REQUIRE_CONTENT => {
                content_rules.push(CompiledContentRule {
                    rule,
                    include_globs: rule
                        .include_paths
                        .iter()
                        .map(|g| CompiledGlob::compile(g))
                        .collect(),
                    exclude_globs: rule
                        .exclude_paths
                        .iter()
                        .map(|g| CompiledGlob::compile(g))
                        .collect(),
                    matcher: ContentMatcher::from_rule(rule),
                });
            }
            RULE_REQUIRE_PATH | RULE_FORBID_PATH => {
                if let Some(diag) = evaluate_path_rule(rule, &entries) {
                    diagnostics.push(diag);
                }
            }
            _ => {}
        }
    }

    if !content_rules.is_empty() {
        let mut selected_files = vec![0usize; content_rules.len()];
        let mut evidence_per_rule: Vec<Vec<Evidence>> = vec![Vec::new(); content_rules.len()];
        let mut matching_indices = Vec::with_capacity(content_rules.len());
        let mut buf: Vec<u8> = Vec::new();

        for entry in &entries {
            if entry.is_dir {
                continue;
            }
            matching_indices.clear();
            for (idx, compiled) in content_rules.iter().enumerate() {
                if matches_any_glob_or_parent(&entry.path, &compiled.include_globs)
                    && !matches_any_glob_or_parent(&entry.path, &compiled.exclude_globs)
                {
                    matching_indices.push(idx);
                }
            }
            if matching_indices.is_empty() {
                continue;
            }
            for &idx in &matching_indices {
                selected_files[idx] += 1;
            }

            buf.clear();
            let full_path = join_slash_path(root, &entry.path);
            let Ok(mut file) = File::open(&full_path) else {
                continue;
            };
            if file.read_to_end(&mut buf).is_err() {
                continue;
            }

            for &idx in &matching_indices {
                let compiled = &content_rules[idx];
                let is_require = compiled.rule.rule_type == RULE_REQUIRE_CONTENT;
                let mut matched = false;
                for (line_idx, raw_line) in buf.split(|&b| b == b'\n').enumerate() {
                    let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
                    if !compiled.matcher.is_match(line) {
                        continue;
                    }
                    matched = true;
                    if is_require {
                        break;
                    }
                    evidence_per_rule[idx].push(Evidence {
                        issue: "forbidden_content".to_owned(),
                        source: arcana_node_for_path(&entry.path, (line_idx + 1) as u32),
                        ..Evidence::default()
                    });
                }
                if is_require && !matched {
                    evidence_per_rule[idx].push(Evidence {
                        issue: "missing_content".to_owned(),
                        source: arcana_node_for_path(&entry.path, 0),
                        ..Evidence::default()
                    });
                }
            }
        }

        for (idx, compiled) in content_rules.iter().enumerate() {
            let mut evidence = std::mem::take(&mut evidence_per_rule[idx]);
            if compiled.rule.rule_type == RULE_REQUIRE_CONTENT && selected_files[idx] == 0 {
                evidence.push(Evidence {
                    issue: "missing_content".to_owned(),
                    source: arcana_node_for_path(&compiled.rule.include_paths[0], 0),
                    ..Evidence::default()
                });
            }
            if let Some(diag) = diagnostic_from_evidence(compiled.rule, evidence) {
                diagnostics.push(diag);
            }
        }
    }

    diagnostics
}

pub fn evaluate_path_rule(rule: &Rule, entries: &[RepoEntry]) -> Option<Diagnostic> {
    let compiled = CompiledGlob::compile(&rule.path);
    let mut evidence = Vec::new();
    for entry in entries {
        if !compiled.is_match(&entry.path) {
            continue;
        }
        if rule.rule_type == RULE_REQUIRE_PATH {
            return None;
        }
        evidence.push(Evidence {
            issue: "forbidden_path".to_owned(),
            source: arcana_node_for_path(&entry.path, 0),
            ..Evidence::default()
        });
    }
    if rule.rule_type == RULE_REQUIRE_PATH {
        evidence.push(Evidence {
            issue: "missing_path".to_owned(),
            source: arcana_node_for_path(&rule.path, 0),
            ..Evidence::default()
        });
    }
    diagnostic_from_evidence(rule, evidence)
}

pub fn arcana_node_for_path(relative_path: &str, line: u32) -> Node {
    let span = if line > 0 {
        Some(Span {
            path: relative_path.to_owned(),
            start_line: line,
            start_column: 0,
            end_line: line,
            end_column: 0,
        })
    } else {
        None
    };
    Node {
        node_id: 0,
        key: String::new(),
        identity: String::new(),
        kind: "file".to_owned(),
        path: relative_path.to_owned(),
        name: posix_base(relative_path).to_owned(),
        span,
    }
}
