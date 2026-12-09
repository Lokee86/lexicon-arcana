use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use pitlord_core::PitlordError;

use crate::model::{
    Area, DEFAULT_RELATIONS, Document, RULE_FORBID_AREA_CYCLES, RULE_FORBID_CONTENT,
    RULE_FORBID_DEPENDENCY, RULE_FORBID_PATH, RULE_REQUIRE_CONTENT, RULE_REQUIRE_OWNERSHIP,
    RULE_REQUIRE_PATH, Rule, VERSION,
};
use crate::normalize::{
    normalize_glob, normalize_globs, normalize_includes, normalize_kinds, normalize_names,
    normalize_prefixes, normalize_relations,
};

impl Document {
    /// Normalizes all policy fields and validates semantic invariants.
    pub fn normalize_and_validate(&mut self) -> Result<(), PitlordError> {
        if self.version == 0 {
            self.version = VERSION;
        }
        if self.version != VERSION {
            return Err(PitlordError::policy(format!(
                "unsupported policy version {}",
                self.version
            )));
        }
        self.includes = normalize_includes(&self.includes);
        if self.rules.is_empty() {
            return Err(PitlordError::policy(
                "policy must contain at least one rule",
            ));
        }

        let areas = normalize_areas(&mut self.areas)?;
        let mut seen_rules = HashSet::with_capacity(self.rules.len());
        for (index, rule) in self.rules.iter_mut().enumerate() {
            normalize_rule_common(rule, index, &mut seen_rules)?;
            match rule.rule_type.as_str() {
                RULE_FORBID_DEPENDENCY => normalize_dependency_rule(rule, &areas)?,
                RULE_REQUIRE_OWNERSHIP => normalize_ownership_rule(rule, areas.len())?,
                RULE_FORBID_AREA_CYCLES => normalize_area_cycle_rule(rule, &areas)?,
                RULE_FORBID_CONTENT | RULE_REQUIRE_CONTENT => normalize_content_rule(rule)?,
                RULE_REQUIRE_PATH | RULE_FORBID_PATH => normalize_path_rule(rule)?,
                other => {
                    return Err(PitlordError::policy(format!(
                        "rule \"{}\" has unsupported type \"{other}\"",
                        rule.id
                    )));
                }
            }
        }
        Ok(())
    }
}

fn normalize_areas(areas_list: &mut [Area]) -> Result<BTreeMap<String, Area>, PitlordError> {
    let mut areas = BTreeMap::new();
    for (index, area) in areas_list.iter_mut().enumerate() {
        area.id = area.id.trim().to_owned();
        area.description = area.description.trim().to_owned();
        if area.id.is_empty() {
            return Err(PitlordError::policy(format!(
                "area {} has no id",
                index + 1
            )));
        }
        if areas.contains_key(&area.id) {
            return Err(PitlordError::policy(format!(
                "duplicate area id \"{}\"",
                area.id
            )));
        }
        area.paths = normalize_prefixes(&area.paths);
        area.exclude_paths = normalize_prefixes(&area.exclude_paths);
        area.kinds = normalize_kinds(&area.kinds);
        if area.paths.is_empty() {
            return Err(PitlordError::policy(format!(
                "area \"{}\" has no paths",
                area.id
            )));
        }
        areas.insert(area.id.clone(), area.clone());
    }
    Ok(areas)
}

fn normalize_rule_common(
    rule: &mut Rule,
    index: usize,
    seen: &mut HashSet<String>,
) -> Result<(), PitlordError> {
    rule.id = rule.id.trim().to_owned();
    if rule.id.is_empty() {
        return Err(PitlordError::policy(format!(
            "rule {} has no id",
            index + 1
        )));
    }
    if !seen.insert(rule.id.clone()) {
        return Err(PitlordError::policy(format!(
            "duplicate rule id \"{}\"",
            rule.id
        )));
    }

    rule.rule_type = rule.rule_type.trim().to_ascii_lowercase();
    if rule.rule_type.is_empty() {
        rule.rule_type = RULE_FORBID_DEPENDENCY.to_owned();
    }
    rule.severity = rule.severity.trim().to_ascii_lowercase();
    if rule.severity.is_empty() {
        rule.severity = "error".to_owned();
    }
    if rule.severity != "error" && rule.severity != "warning" {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" has invalid severity \"{}\"",
            rule.id, rule.severity
        )));
    }
    rule.message = rule.message.trim().to_owned();
    rule.from_areas = normalize_names(&rule.from_areas);
    rule.to_areas = normalize_names(&rule.to_areas);
    rule.from_paths = normalize_prefixes(&rule.from_paths);
    rule.to_paths = normalize_prefixes(&rule.to_paths);
    rule.from_exclude_paths = normalize_prefixes(&rule.from_exclude_paths);
    rule.to_exclude_paths = normalize_prefixes(&rule.to_exclude_paths);
    rule.source_kinds = normalize_kinds(&rule.source_kinds);
    rule.target_kinds = normalize_kinds(&rule.target_kinds);
    rule.relations = normalize_relations(&rule.relations);
    rule.areas = normalize_names(&rule.areas);
    rule.scope_paths = normalize_prefixes(&rule.scope_paths);
    rule.scope_exclude_paths = normalize_prefixes(&rule.scope_exclude_paths);
    rule.include_paths = normalize_globs(&rule.include_paths);
    rule.exclude_paths = normalize_globs(&rule.exclude_paths);
    rule.path = normalize_glob(&rule.path);
    rule.pattern_type = rule.pattern_type.trim().to_ascii_lowercase();
    Ok(())
}

fn default_relations_vec() -> Vec<String> {
    DEFAULT_RELATIONS.iter().map(|s| (*s).to_owned()).collect()
}

fn normalize_dependency_rule(
    rule: &mut Rule,
    areas: &BTreeMap<String, Area>,
) -> Result<(), PitlordError> {
    if rule.from_paths.is_empty() && rule.from_areas.is_empty() {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" has no source selector",
            rule.id
        )));
    }
    if rule.to_paths.is_empty() && rule.to_areas.is_empty() {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" has no target selector",
            rule.id
        )));
    }
    validate_area_references(&rule.id, "from_areas", &rule.from_areas, areas)?;
    validate_area_references(&rule.id, "to_areas", &rule.to_areas, areas)?;
    if !rule.areas.is_empty() {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" uses area-cycle-only fields",
            rule.id
        )));
    }
    if !rule.scope_paths.is_empty()
        || !rule.scope_exclude_paths.is_empty()
        || rule.allow_unowned
        || rule.allow_overlaps
    {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" uses ownership-only fields",
            rule.id
        )));
    }
    if rule.relations.is_empty() {
        rule.relations = default_relations_vec();
    }
    if rule.message.is_empty() {
        rule.message = format!(
            "{} must not depend on {}",
            selector_label(&rule.from_areas, &rule.from_paths),
            selector_label(&rule.to_areas, &rule.to_paths),
        );
    }
    Ok(())
}

fn normalize_ownership_rule(rule: &mut Rule, area_count: usize) -> Result<(), PitlordError> {
    if area_count == 0 {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" requires at least one declared area",
            rule.id
        )));
    }
    if rule.scope_paths.is_empty() {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" has no scope_paths",
            rule.id
        )));
    }
    if !rule.from_areas.is_empty()
        || !rule.to_areas.is_empty()
        || !rule.from_paths.is_empty()
        || !rule.to_paths.is_empty()
        || !rule.relations.is_empty()
        || !rule.target_kinds.is_empty()
        || !rule.areas.is_empty()
    {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" uses dependency or area-cycle fields",
            rule.id
        )));
    }
    if rule.allow_unowned && rule.allow_overlaps {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" allows both unowned and overlapping nodes and would enforce nothing",
            rule.id
        )));
    }
    if rule.source_kinds.is_empty() {
        rule.source_kinds = vec!["file".to_owned()];
    }
    if rule.message.is_empty() {
        rule.message = format!(
            "nodes in {} must belong to exactly one declared area",
            rule.scope_paths.join(", ")
        );
    }
    Ok(())
}

fn normalize_area_cycle_rule(
    rule: &mut Rule,
    areas: &BTreeMap<String, Area>,
) -> Result<(), PitlordError> {
    if areas.len() < 2 {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" requires at least two declared areas",
            rule.id
        )));
    }
    if rule.areas.is_empty() {
        rule.areas = areas.keys().cloned().collect();
    }
    if rule.areas.len() < 2 {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" requires at least two selected areas",
            rule.id
        )));
    }
    validate_area_references(&rule.id, "areas", &rule.areas, areas)?;
    if !rule.from_areas.is_empty()
        || !rule.to_areas.is_empty()
        || !rule.from_paths.is_empty()
        || !rule.to_paths.is_empty()
        || !rule.from_exclude_paths.is_empty()
        || !rule.to_exclude_paths.is_empty()
        || !rule.scope_paths.is_empty()
        || !rule.scope_exclude_paths.is_empty()
        || rule.allow_unowned
        || rule.allow_overlaps
    {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" uses fields incompatible with area-cycle checks",
            rule.id
        )));
    }
    if rule.relations.is_empty() {
        rule.relations = default_relations_vec();
    }
    if rule.message.is_empty() {
        rule.message = format!(
            "selected architecture areas must not form dependency cycles: {}",
            rule.areas.join(", ")
        );
    }
    Ok(())
}

fn normalize_content_rule(rule: &mut Rule) -> Result<(), PitlordError> {
    if rule.include_paths.is_empty() {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" has no include_paths",
            rule.id
        )));
    }
    for glob in rule.include_paths.iter().chain(rule.exclude_paths.iter()) {
        validate_repo_glob(glob)
            .map_err(|err| PitlordError::policy(format!("rule \"{}\": {err}", rule.id)))?;
    }
    if !rule.path.is_empty()
        || !rule.scope_paths.is_empty()
        || !rule.scope_exclude_paths.is_empty()
        || rule.allow_unowned
        || rule.allow_overlaps
    {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" uses fields incompatible with content checks",
            rule.id
        )));
    }
    if !rule.from_areas.is_empty()
        || !rule.to_areas.is_empty()
        || !rule.from_paths.is_empty()
        || !rule.to_paths.is_empty()
        || !rule.relations.is_empty()
        || !rule.areas.is_empty()
    {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" uses graph fields",
            rule.id
        )));
    }
    let pattern_count = usize::from(!rule.literal.is_empty())
        + usize::from(!rule.regex.is_empty())
        + usize::from(!rule.pattern.is_empty());
    if pattern_count != 1 {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" must specify exactly one literal, regex, or pattern",
            rule.id
        )));
    }
    if !rule.literal.is_empty() || !rule.regex.is_empty() {
        if !rule.pattern_type.is_empty() {
            return Err(PitlordError::policy(format!(
                "rule \"{}\" cannot combine pattern_type with literal or regex",
                rule.id
            )));
        }
        if !rule.regex.is_empty() {
            regex::bytes::Regex::new(&rule.regex).map_err(|err| {
                PitlordError::policy(format!("rule \"{}\" has invalid regex: {err}", rule.id))
            })?;
        }
    } else {
        if rule.pattern_type.is_empty() {
            rule.pattern_type = "literal".to_owned();
        }
        if rule.pattern_type != "literal" && rule.pattern_type != "regex" {
            return Err(PitlordError::policy(format!(
                "rule \"{}\" has invalid pattern_type \"{}\"",
                rule.id, rule.pattern_type
            )));
        }
        if rule.pattern_type == "regex" {
            regex::bytes::Regex::new(&rule.pattern).map_err(|err| {
                PitlordError::policy(format!("rule \"{}\" has invalid regex: {err}", rule.id))
            })?;
        }
    }
    if rule.message.is_empty() {
        let label = content_pattern_label(rule);
        rule.message = if rule.rule_type == RULE_REQUIRE_CONTENT {
            format!("content matching {label} is required in each selected file")
        } else {
            format!("content matching {label} is forbidden")
        };
    }
    Ok(())
}

fn normalize_path_rule(rule: &mut Rule) -> Result<(), PitlordError> {
    if rule.path.is_empty() {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" has no path",
            rule.id
        )));
    }
    validate_repo_glob(&rule.path)
        .map_err(|err| PitlordError::policy(format!("rule \"{}\": {err}", rule.id)))?;
    if !rule.from_areas.is_empty()
        || !rule.to_areas.is_empty()
        || !rule.from_paths.is_empty()
        || !rule.to_paths.is_empty()
        || !rule.relations.is_empty()
        || !rule.areas.is_empty()
        || !rule.scope_paths.is_empty()
        || !rule.scope_exclude_paths.is_empty()
        || !rule.include_paths.is_empty()
        || !rule.exclude_paths.is_empty()
        || !rule.literal.is_empty()
        || !rule.regex.is_empty()
        || !rule.pattern.is_empty()
        || !rule.pattern_type.is_empty()
        || rule.allow_unowned
        || rule.allow_overlaps
    {
        return Err(PitlordError::policy(format!(
            "rule \"{}\" uses fields incompatible with path checks",
            rule.id
        )));
    }
    if rule.message.is_empty() {
        rule.message = format!("path {} is forbidden or missing", rule.path);
    }
    Ok(())
}

fn content_pattern_label(rule: &Rule) -> String {
    if !rule.literal.is_empty() {
        format!("literal {}", rule.literal)
    } else if !rule.regex.is_empty() {
        format!("regex {}", rule.regex)
    } else {
        format!("{} {}", rule.pattern_type, rule.pattern)
    }
}

fn validate_area_references(
    rule_id: &str,
    field: &str,
    references: &[String],
    areas: &BTreeMap<String, Area>,
) -> Result<(), PitlordError> {
    for reference in references {
        if !areas.contains_key(reference) {
            return Err(PitlordError::policy(format!(
                "rule \"{rule_id}\" {field} references unknown area \"{reference}\""
            )));
        }
    }
    Ok(())
}

fn selector_label(areas: &[String], paths: &[String]) -> String {
    let mut parts = Vec::with_capacity(areas.len() + paths.len());
    for area in areas {
        parts.push(format!("area:{area}"));
    }
    for path in paths {
        parts.push(path.clone());
    }
    parts.join(", ")
}

/// Validates a repository-relative glob pattern (cross-platform absolute check + Go `path.Match` syntax check).
pub fn validate_repo_glob(value: &str) -> Result<(), PitlordError> {
    let bytes = value.as_bytes();
    let has_drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if value.is_empty()
        || value.starts_with('/')
        || has_drive
        || Path::new(value).is_absolute()
        || value.starts_with("../")
        || value == ".."
    {
        return Err(PitlordError::policy(format!(
            "invalid repository glob \"{value}\""
        )));
    }
    validate_go_glob_syntax(value).map_err(|reason| {
        PitlordError::policy(format!("invalid repository glob \"{value}\": {reason}"))
    })
}

fn validate_go_glob_syntax(pattern: &str) -> Result<(), &'static str> {
    let mut chars = pattern.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                if chars.next().is_none() {
                    return Err("syntax error in pattern");
                }
            }
            '[' => {
                if chars.peek() == Some(&'^') {
                    chars.next();
                }
                let mut nrange = 0usize;
                loop {
                    let Some(c) = chars.next() else {
                        return Err("syntax error in pattern");
                    };
                    if c == ']' && nrange > 0 {
                        break;
                    }
                    if c == ']' && nrange == 0 {
                        return Err("syntax error in pattern");
                    }
                    if c == '\\' && chars.next().is_none() {
                        return Err("syntax error in pattern");
                    }
                    if chars.peek() == Some(&'-') {
                        chars.next();
                        match chars.next() {
                            None | Some(']') => return Err("syntax error in pattern"),
                            Some('\\') => {
                                if chars.next().is_none() {
                                    return Err("syntax error in pattern");
                                }
                            }
                            Some(_) => {}
                        }
                    }
                    nrange += 1;
                }
            }
            _ => {}
        }
    }
    Ok(())
}
