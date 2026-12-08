use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::SourceSpan;

use super::discovery::{RepositoryManifest, base_name, file_stem, parent_path};
use super::facts::{FactSet, object_attributes};

#[derive(Debug, Clone)]
struct DependencyEvidence {
    category: &'static str,
    configuration: String,
    constraint: String,
    coordinate: String,
    expression: String,
    optional: bool,
    resolved: bool,
    source: &'static str,
    span: Option<SourceSpan>,
}

const GRADLE_CONFIGURATIONS: &[&str] = &[
    "implementation",
    "api",
    "compileOnly",
    "runtimeOnly",
    "testImplementation",
    "kapt",
];

pub(super) fn analyze_dependency_manifest(
    facts: &mut FactSet,
    repository_id: &str,
    directories: &BTreeMap<String, String>,
    manifest: &RepositoryManifest,
) {
    let file_id = facts.add_node(
        "file",
        base_name(&manifest.path),
        &manifest.path,
        &manifest.path,
        &manifest.path,
        Some(&manifest.path),
        None,
        Some(object_attributes([("manifest", json!(true))])),
        Some(&manifest.content),
    );
    let parent = parent_container(repository_id, directories, &manifest.path);
    facts.add_edge(
        parent,
        &file_id,
        "contains",
        Some(&manifest.path),
        None,
        None,
    );

    let identity = format!("build-module:{}", manifest.path);
    let module_id = facts.add_node(
        "module",
        file_stem(&manifest.path),
        &manifest.path,
        &identity,
        &identity,
        Some(&manifest.path),
        None,
        Some(object_attributes([
            ("build_system", json!(build_system(manifest.kind))),
            ("manifest", json!(manifest.path)),
        ])),
        None,
    );
    facts.add_edge(
        &file_id,
        &module_id,
        "contains",
        Some(&manifest.path),
        None,
        None,
    );

    if !manifest.valid {
        facts.add_unresolved(
            &module_id,
            "depends-on",
            "invalid UTF-8 or NUL-containing manifest",
            "unsupported-form",
            Some(&manifest.path),
            None,
            Some(manifest_attributes(&manifest.path, "", "manifest")),
        );
        return;
    }

    let dependencies = match manifest.kind {
        "maven" => parse_maven_dependencies(&manifest.path, &manifest.content),
        "gradle-groovy" | "gradle-kotlin" => {
            parse_gradle_dependencies(&manifest.path, manifest.kind, &manifest.content)
        }
        _ => Vec::new(),
    };
    for dependency in dependencies {
        let attributes = dependency_attributes(&manifest.path, &dependency);
        if !dependency.resolved {
            facts.add_unresolved(
                &module_id,
                "depends-on",
                &dependency.expression,
                "unsupported-form",
                Some(&manifest.path),
                dependency.span,
                Some(attributes),
            );
            continue;
        }
        let target_id = add_external_dependency(facts, &dependency.coordinate);
        facts.add_edge(
            &module_id,
            &target_id,
            "depends-on",
            Some(&manifest.path),
            dependency.span,
            Some(attributes),
        );
    }
}

pub(super) fn parent_container<'a>(
    repository_id: &'a str,
    directories: &'a BTreeMap<String, String>,
    path: &str,
) -> &'a str {
    let parent = parent_path(path);
    if parent.is_empty() {
        return repository_id;
    }
    directories
        .get(parent)
        .map(String::as_str)
        .unwrap_or(repository_id)
}

fn build_system(kind: &str) -> &'static str {
    if kind == "maven" { "maven" } else { "gradle" }
}

fn add_external_dependency(facts: &mut FactSet, coordinate: &str) -> String {
    let identity = format!("dependency:maven:{coordinate}");
    let path = format!("@dependencies/maven/{}", coordinate.replace(':', "/"));
    facts.add_node(
        "module",
        coordinate,
        &path,
        &identity,
        &identity,
        None,
        None,
        Some(object_attributes([
            ("dependency", json!(true)),
            ("ecosystem", json!("maven")),
        ])),
        None,
    )
}

fn dependency_attributes(manifest: &str, dependency: &DependencyEvidence) -> Value {
    object_attributes([
        ("build", json!(dependency.category == "build")),
        ("category", json!(dependency.category)),
        ("configuration", json!(dependency.configuration)),
        ("constraint", json!(dependency.constraint)),
        ("dev", json!(dependency.category == "development")),
        ("manifest", json!(manifest)),
        ("optional", json!(dependency.optional)),
        ("path", json!(false)),
        ("peer", json!(false)),
        ("source", json!(dependency.source)),
    ])
}

fn manifest_attributes(manifest: &str, configuration: &str, source: &str) -> Value {
    object_attributes([
        ("configuration", json!(configuration)),
        ("manifest", json!(manifest)),
        ("source", json!(source)),
    ])
}

fn dependency_span(path: &str, content: &[u8], start: usize, end: usize) -> SourceSpan {
    let (start_line, start_column) = offset_position(content, start);
    let (end_line, end_column) = offset_position(content, end);
    SourceSpan {
        end_column,
        end_line,
        path: path.to_owned(),
        start_column,
        start_line,
    }
}

fn offset_position(content: &[u8], offset: usize) -> (u64, u64) {
    let end = offset.min(content.len());
    let text = std::str::from_utf8(&content[..end]).unwrap_or("");
    let mut line = 1_u64;
    let mut column = 1_u64;
    for ch in text.chars() {
        if ch == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

fn manifest_expression(content: &[u8], start: usize, end: usize) -> String {
    if end <= start || end > content.len() {
        return "unrecognized dependency declaration".to_owned();
    }
    let text = String::from_utf8_lossy(&content[start..end]);
    let trimmed = text.trim();
    let count = trimmed.chars().count();
    if count > 240 {
        let prefix: String = trimmed.chars().take(240).collect();
        format!("{prefix}...")
    } else {
        trimmed.to_owned()
    }
}

// ---------------- Maven XML parser ----------------

struct MavenDependency {
    start: usize,
    end: usize,
    fields: BTreeMap<String, String>,
    seen_fields: BTreeSet<String>,
    invalid: bool,
}

fn parse_maven_dependencies(path: &str, content: &[u8]) -> Vec<DependencyEvidence> {
    let Ok(text) = std::str::from_utf8(content) else {
        return Vec::new();
    };
    let bytes = text.as_bytes();
    let mut dependencies = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut current: Option<MavenDependency> = None;
    let mut active_field: Option<String> = None;
    let mut field_depth = 0usize;
    let mut cursor = 0usize;

    while cursor < bytes.len() {
        if bytes[cursor] != b'<' {
            let next_lt = bytes[cursor..]
                .iter()
                .position(|&b| b == b'<')
                .map_or(bytes.len(), |i| cursor + i);
            if let (Some(dep), Some(field)) = (current.as_mut(), active_field.as_deref())
                && stack.len() == field_depth
            {
                let decoded = decode_xml_entities(&text[cursor..next_lt]);
                dep.fields
                    .entry(field.to_owned())
                    .or_default()
                    .push_str(&decoded);
            }
            cursor = next_lt;
            continue;
        }

        if text[cursor..].starts_with("<!--") {
            match text[cursor + 4..].find("-->") {
                Some(end) => {
                    cursor += 4 + end + 3;
                    continue;
                }
                None => {
                    dependencies.push(malformed_maven("unterminated XML comment"));
                    break;
                }
            }
        }
        if text[cursor..].starts_with("<![CDATA[") {
            match text[cursor + 9..].find("]]>") {
                Some(end) => {
                    if let (Some(dep), Some(field)) = (current.as_mut(), active_field.as_deref())
                        && stack.len() == field_depth
                    {
                        dep.fields
                            .entry(field.to_owned())
                            .or_default()
                            .push_str(&text[cursor + 9..cursor + 9 + end]);
                    }
                    cursor += 9 + end + 3;
                    continue;
                }
                None => {
                    dependencies.push(malformed_maven("unterminated CDATA section"));
                    break;
                }
            }
        }
        if text[cursor..].starts_with("<?") {
            match text[cursor + 2..].find("?>") {
                Some(end) => {
                    cursor += 2 + end + 2;
                    continue;
                }
                None => {
                    dependencies.push(malformed_maven("unterminated XML processing instruction"));
                    break;
                }
            }
        }
        if text[cursor..].starts_with("<!") {
            match text[cursor + 2..].find('>') {
                Some(end) => {
                    cursor += 2 + end + 1;
                    continue;
                }
                None => {
                    dependencies.push(malformed_maven("unterminated XML declaration"));
                    break;
                }
            }
        }

        let tag_start = cursor;
        let Some(tag_end) = find_xml_tag_end(bytes, cursor + 1) else {
            dependencies.push(malformed_maven("unterminated XML tag"));
            break;
        };
        let inside = text[cursor + 1..tag_end].trim();
        cursor = tag_end + 1;

        if let Some(closing) = inside.strip_prefix('/') {
            let name = xml_local_name(closing.trim());
            let depth = stack.len();
            if depth == 0 || stack.last().map(String::as_str) != Some(name) {
                dependencies.push(malformed_maven("mismatched XML end tag"));
                break;
            }
            if let Some(dep) = current.as_mut()
                && active_field.as_deref() == Some(name)
                && depth == field_depth
            {
                if let Some(value) = dep.fields.get_mut(name) {
                    *value = value.trim().to_owned();
                }
                active_field = None;
            }
            if current.is_some() && name == "dependency" && depth == 3 {
                let mut dep = current.take().expect("current dependency");
                dep.end = cursor;
                dependencies.push(maven_evidence(path, content, &dep));
                active_field = None;
            }
            stack.pop();
            continue;
        }

        let self_closing = inside.ends_with('/');
        let header = inside.strip_suffix('/').unwrap_or(inside).trim();
        let raw_name = header.split_whitespace().next().unwrap_or("");
        let name = xml_local_name(raw_name);
        if name.is_empty() {
            dependencies.push(malformed_maven("empty XML tag name"));
            break;
        }

        stack.push(name.to_owned());
        if current.is_none() && is_maven_dependency_path(&stack) {
            if !self_closing {
                current = Some(MavenDependency {
                    start: tag_start,
                    end: cursor,
                    fields: BTreeMap::new(),
                    seen_fields: BTreeSet::new(),
                    invalid: false,
                });
            } else {
                let dep = MavenDependency {
                    start: tag_start,
                    end: cursor,
                    fields: BTreeMap::new(),
                    seen_fields: BTreeSet::new(),
                    invalid: false,
                };
                dependencies.push(maven_evidence(path, content, &dep));
                stack.pop();
            }
            continue;
        }
        if let Some(dep) = current.as_mut() {
            let depth = stack.len();
            if depth == 4 && is_maven_field(name) {
                if !dep.seen_fields.insert(name.to_owned()) {
                    dep.invalid = true;
                }
                if !self_closing {
                    active_field = Some(name.to_owned());
                    field_depth = depth;
                }
            } else if active_field.is_some() && depth > field_depth {
                dep.invalid = true;
            }
        }
        if self_closing {
            stack.pop();
        }
    }

    if current.is_some()
        && !dependencies
            .iter()
            .any(|d| d.expression.starts_with("malformed Maven XML:"))
    {
        dependencies.push(malformed_maven("unexpected EOF"));
    }
    dependencies
}

fn malformed_maven(detail: &str) -> DependencyEvidence {
    DependencyEvidence {
        category: "runtime",
        configuration: String::new(),
        constraint: String::new(),
        coordinate: String::new(),
        expression: format!("malformed Maven XML: {detail}"),
        optional: false,
        resolved: false,
        source: "pom.xml:dependencies",
        span: None,
    }
}

fn find_xml_tag_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut quote = 0u8;
    for (idx, &b) in bytes.iter().enumerate().skip(start) {
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
        } else if b == b'"' || b == b'\'' {
            quote = b;
        } else if b == b'>' {
            return Some(idx);
        }
    }
    None
}

fn xml_local_name(name: &str) -> &str {
    match name.rfind(':') {
        Some(idx) => &name[idx + 1..],
        None => name,
    }
}

fn decode_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn is_maven_dependency_path(stack: &[String]) -> bool {
    stack.len() == 3
        && stack[0] == "project"
        && stack[1] == "dependencies"
        && stack[2] == "dependency"
}

fn is_maven_field(name: &str) -> bool {
    matches!(
        name,
        "groupId" | "artifactId" | "version" | "scope" | "optional"
    )
}

fn maven_evidence(path: &str, content: &[u8], dep: &MavenDependency) -> DependencyEvidence {
    let group = dep.fields.get("groupId").map(String::as_str).unwrap_or("");
    let artifact = dep
        .fields
        .get("artifactId")
        .map(String::as_str)
        .unwrap_or("");
    let version = dep.fields.get("version").map(String::as_str).unwrap_or("");
    let raw_scope = dep.fields.get("scope").map(String::as_str).unwrap_or("");
    let scope = if raw_scope.is_empty() {
        "compile"
    } else {
        raw_scope
    };
    let optional_text = dep.fields.get("optional").map(String::as_str).unwrap_or("");
    let optional = optional_text == "true";

    let mut literal = !group.is_empty()
        && !artifact.is_empty()
        && !group.contains(':')
        && !artifact.contains(':');
    for value in [group, artifact, version, scope, optional_text] {
        if value.contains("${") {
            literal = false;
        }
    }
    if !optional_text.is_empty() && optional_text != "true" && optional_text != "false" {
        literal = false;
    }

    DependencyEvidence {
        category: maven_category(scope, optional),
        configuration: scope.to_owned(),
        constraint: version.to_owned(),
        coordinate: format!("{group}:{artifact}"),
        expression: manifest_expression(content, dep.start, dep.end),
        optional,
        resolved: literal && !dep.invalid,
        source: "pom.xml:dependencies",
        span: Some(dependency_span(path, content, dep.start, dep.end)),
    }
}

fn maven_category(scope: &str, optional: bool) -> &'static str {
    if optional {
        return "optional";
    }
    match scope {
        "test" => "test",
        "provided" | "system" | "import" => "build",
        _ => "runtime",
    }
}

// ---------------- Gradle Groovy / Kotlin parser ----------------

fn parse_gradle_dependencies(path: &str, kind: &str, content: &[u8]) -> Vec<DependencyEvidence> {
    let masked = mask_gradle_comments(content);
    let mut dependencies = Vec::new();
    let mut cursor = 0usize;

    while let Some((start, name_end, configuration)) = next_gradle_configuration(&masked, cursor) {
        cursor = name_end;
        if inside_gradle_string(&masked, start) || (start > 0 && masked[start - 1] == b'.') {
            continue;
        }
        let expression_start = skip_gradle_space(&masked, name_end);
        if expression_start < masked.len() && masked[expression_start] == b'.' {
            continue;
        }
        let end = gradle_statement_end(&masked, expression_start);
        if end <= start {
            continue;
        }
        cursor = end;
        let statement = String::from_utf8_lossy(&content[start..end])
            .trim()
            .to_owned();
        let raw_arg = String::from_utf8_lossy(&content[expression_start..end]);
        let argument = gradle_argument(&raw_arg, kind);
        let (coordinate, version, resolved) = gradle_coordinate(argument);
        dependencies.push(DependencyEvidence {
            category: gradle_category(configuration),
            configuration: configuration.to_owned(),
            constraint: version,
            coordinate,
            expression: statement,
            optional: false,
            resolved,
            source: "gradle:dependencies",
            span: Some(dependency_span(path, content, start, end)),
        });
    }
    dependencies
}

fn next_gradle_configuration(masked: &[u8], from: usize) -> Option<(usize, usize, &'static str)> {
    let mut index = from;
    while index < masked.len() {
        if is_word_byte(masked[index]) {
            let start = index;
            while index < masked.len() && is_word_byte(masked[index]) {
                index += 1;
            }
            if let Ok(word) = std::str::from_utf8(&masked[start..index])
                && let Some(&cfg) = GRADLE_CONFIGURATIONS.iter().find(|&&c| c == word)
            {
                return Some((start, index, cfg));
            }
        } else {
            index += 1;
        }
    }
    None
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn gradle_statement_end(content: &[u8], start: usize) -> usize {
    if start >= content.len() {
        return start;
    }
    if content[start] == b'('
        && let Some(end) = matching_gradle_parenthesis(content, start)
    {
        return end;
    }
    let mut quote = 0u8;
    let mut escaped = false;
    for (index, &value) in content.iter().enumerate().skip(start) {
        if quote != 0 {
            if escaped {
                escaped = false;
            } else if value == b'\\' {
                escaped = true;
            } else if value == quote {
                quote = 0;
            }
            continue;
        }
        if value == b'\'' || value == b'"' {
            quote = value;
            continue;
        }
        if value == b'\n' || value == b';' {
            return trim_gradle_end(content, start, index);
        }
    }
    trim_gradle_end(content, start, content.len())
}

fn matching_gradle_parenthesis(content: &[u8], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote = 0u8;
    let mut escaped = false;
    for (index, &value) in content.iter().enumerate().skip(start) {
        if quote != 0 {
            if escaped {
                escaped = false;
            } else if value == b'\\' {
                escaped = true;
            } else if value == quote {
                quote = 0;
            }
            continue;
        }
        if value == b'\'' || value == b'"' {
            quote = value;
            continue;
        }
        match value {
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index + 1);
                }
            }
            _ => {}
        }
    }
    None
}

fn gradle_argument<'a>(expression: &'a str, kind: &str) -> &'a str {
    let mut expr = expression.trim();
    if let Some(inner) = expr.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        expr = inner.trim();
    }
    let bytes = expr.as_bytes();
    if bytes.len() < 2 {
        return "";
    }
    let quote = bytes[0];
    if (quote != b'\'' && quote != b'"') || bytes[bytes.len() - 1] != quote {
        return "";
    }
    if kind == "gradle-kotlin" && quote == b'\'' {
        return "";
    }
    let value = &expr[1..expr.len() - 1];
    if value.contains('\\') || (quote == b'"' && value.contains('$')) {
        return "";
    }
    value
}

fn gradle_coordinate(argument: &str) -> (String, String, bool) {
    let parts: Vec<&str> = argument.split(':').collect();
    if parts.len() != 3 {
        return (String::new(), String::new(), false);
    }
    if parts
        .iter()
        .any(|part| part.is_empty() || part.trim() != *part)
    {
        return (String::new(), String::new(), false);
    }
    (
        format!("{}:{}", parts[0], parts[1]),
        parts[2].to_owned(),
        true,
    )
}

fn gradle_category(configuration: &str) -> &'static str {
    match configuration {
        "testImplementation" => "test",
        "compileOnly" | "kapt" => "build",
        _ => "runtime",
    }
}

fn mask_gradle_comments(content: &[u8]) -> Vec<u8> {
    let mut masked = content.to_vec();
    let mut quote = 0u8;
    let mut line_comment = false;
    let mut block_comment = false;
    let mut escaped = false;
    let mut index = 0usize;
    while index < masked.len() {
        let value = masked[index];
        if line_comment {
            if value == b'\n' {
                line_comment = false;
            } else {
                masked[index] = b' ';
            }
            index += 1;
            continue;
        }
        if block_comment {
            if value == b'*' && index + 1 < masked.len() && masked[index + 1] == b'/' {
                masked[index] = b' ';
                masked[index + 1] = b' ';
                index += 2;
                block_comment = false;
            } else {
                if value != b'\n' {
                    masked[index] = b' ';
                }
                index += 1;
            }
            continue;
        }
        if quote != 0 {
            if escaped {
                escaped = false;
            } else if value == b'\\' {
                escaped = true;
            } else if value == quote {
                quote = 0;
            }
            index += 1;
            continue;
        }
        if value == b'\'' || value == b'"' {
            quote = value;
            index += 1;
        } else if value == b'/' && index + 1 < masked.len() && masked[index + 1] == b'/' {
            masked[index] = b' ';
            masked[index + 1] = b' ';
            index += 2;
            line_comment = true;
        } else if value == b'/' && index + 1 < masked.len() && masked[index + 1] == b'*' {
            masked[index] = b' ';
            masked[index + 1] = b' ';
            index += 2;
            block_comment = true;
        } else {
            index += 1;
        }
    }
    masked
}

fn inside_gradle_string(content: &[u8], offset: usize) -> bool {
    let mut quote = 0u8;
    let mut escaped = false;
    for &value in &content[..offset.min(content.len())] {
        if quote != 0 {
            if escaped {
                escaped = false;
            } else if value == b'\\' {
                escaped = true;
            } else if value == quote {
                quote = 0;
            }
        } else if value == b'\'' || value == b'"' {
            quote = value;
        }
    }
    quote != 0
}

fn skip_gradle_space(content: &[u8], mut index: usize) -> usize {
    while index < content.len() && matches!(content[index], b' ' | b'\t' | b'\r' | b'\n') {
        index += 1;
    }
    index
}

fn trim_gradle_end(content: &[u8], start: usize, mut end: usize) -> usize {
    while end > start && matches!(content[end - 1], b' ' | b'\t' | b'\r') {
        end -= 1;
    }
    end
}
