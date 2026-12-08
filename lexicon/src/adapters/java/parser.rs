use std::collections::HashMap;
use std::sync::Arc;

use serde_json::json;

use crate::SourceSpan;

use super::facts::object_attributes;
use super::lexer::{LexError, Token};
use super::parser_helpers::{
    annotation_references, callable_parameters, enum_member_start, find_member_delimiter,
    find_token, find_type_body, header_type_name, identifier_token, initializer_header,
    matching_token, modifier_list, next_top_level_terminator, normalized_tokens, parse_parameters,
    qualified_token_name, receiver_declared_type, skip_prefix, source_excerpt, split_top_level,
    token_span, type_header_clauses, type_keyword_at, variable_name,
};
use super::relationships::{
    AnalysisState, CallableDeclaration, FieldDeclaration, ImportEvidence, RelationshipEvidence,
    ResolutionContext, TypeReferenceEvidence,
};

struct JavaParser<'a> {
    module_id: String,
    package_name: String,
    path: String,
    record_component_types: HashMap<String, Vec<String>>,
    resolution: ResolutionContext,
    source: Arc<String>,
    state: &'a mut AnalysisState,
    tokens: Arc<Vec<Token>>,
}

pub(super) fn parse_java_source_tokens(
    state: &mut AnalysisState,
    file_id: &str,
    path: &str,
    source_text: String,
    tokens: Vec<Token>,
    lex_errors: Vec<LexError>,
) {
    let (package_name, header_end, package_problems) = parse_package_header(&tokens);
    let module_id = state.add_module(file_id, path, &package_name);
    let namespace_id = state.ensure_namespace(&package_name);
    state.facts.add_edge(
        &namespace_id,
        &module_id,
        "contains",
        Some(path),
        None,
        None,
    );

    for problem in lex_errors {
        let problem_span = SourceSpan {
            end_column: (problem.column + 1) as u64,
            end_line: problem.line as u64,
            path: path.to_owned(),
            start_column: problem.column as u64,
            start_line: problem.line as u64,
        };
        state.facts.add_unresolved(
            &module_id,
            "defines",
            &problem.message(),
            "unsupported-form",
            Some(path),
            Some(problem_span),
            None,
        );
    }
    for problem in package_problems {
        state.facts.add_unresolved(
            &module_id,
            "defines",
            problem,
            "unsupported-form",
            Some(path),
            None,
            None,
        );
    }

    let mut parser = JavaParser {
        module_id,
        package_name: package_name.clone(),
        path: path.to_owned(),
        record_component_types: HashMap::new(),
        resolution: ResolutionContext {
            package_name,
            ..ResolutionContext::default()
        },
        source: Arc::new(source_text),
        state,
        tokens: Arc::new(tokens),
    };
    parser.parse_imports();
    parser.parse_top_level(header_end);
}

fn parse_package_header(tokens: &[Token]) -> (String, usize, Vec<&'static str>) {
    let mut package_name = String::new();
    let mut header_end = 0usize;
    let mut problems = Vec::new();
    let mut index = 0usize;
    while index < tokens.len() {
        if tokens[index].text == "package" {
            let Some(end) = find_token(tokens, index + 1, tokens.len(), ";") else {
                problems.push("package declaration has no terminating semicolon");
                return (package_name, index + 1, problems);
            };
            match qualified_token_name(&tokens[index + 1..end]) {
                Some(name) => package_name = name,
                None => problems.push("package declaration is not a qualified identifier"),
            }
            header_end = end + 1;
            index = end + 1;
            continue;
        }
        if tokens[index].text == "import" {
            let Some(end) = find_token(tokens, index + 1, tokens.len(), ";") else {
                problems.push("import declaration has no terminating semicolon");
                return (package_name, index + 1, problems);
            };
            header_end = end + 1;
            index = end + 1;
            continue;
        }
        let core = skip_prefix(tokens, index, tokens.len());
        if type_keyword_at(tokens, core).is_some() {
            break;
        }
        index += 1;
    }
    (package_name, header_end, problems)
}

impl JavaParser<'_> {
    fn parse_imports(&mut self) {
        let len = self.tokens.len();
        let mut index = 0usize;
        while index < len {
            if self.tokens[index].text != "import" {
                index += 1;
                continue;
            }
            let Some(end) = find_token(&self.tokens, index + 1, len, ";") else {
                return;
            };
            let mut cursor = index + 1;
            let is_static = cursor < end && self.tokens[cursor].text == "static";
            if is_static {
                cursor += 1;
            }
            let parts = &self.tokens[cursor..end];
            let wildcard = parts.len() >= 2
                && parts[parts.len() - 2].text == "."
                && parts[parts.len() - 1].text == "*";
            let name_parts = if wildcard {
                &parts[..parts.len() - 2]
            } else {
                parts
            };
            let statement_span = token_span(&self.path, &self.tokens, index, end + 1);
            let expression = source_excerpt(&self.source, &self.tokens, index, end + 1);
            let Some(target) = qualified_token_name(name_parts) else {
                self.state.facts.add_unresolved(
                    &self.module_id,
                    "defines",
                    &expression,
                    "unsupported-form",
                    Some(&self.path),
                    statement_span,
                    None,
                );
                index = end + 1;
                continue;
            };
            let identity = format!(
                "{}::import:{}:{}:{}",
                self.path, self.tokens[index].line, self.tokens[index].column, target
            );
            let id = self.state.facts.add_node(
                "import",
                &target,
                &self.path,
                &identity,
                &identity,
                Some(&self.path),
                statement_span.clone(),
                Some(object_attributes([
                    ("expression", json!(expression)),
                    ("static", json!(is_static)),
                    ("target", json!(target)),
                    ("wildcard", json!(wildcard)),
                ])),
                None,
            );
            self.state.facts.add_edge(
                &self.module_id,
                &id,
                "defines",
                Some(&self.path),
                statement_span.clone(),
                None,
            );
            self.state.imports.push(ImportEvidence {
                expression,
                id,
                owner: self.path.clone(),
                span: statement_span,
                is_static,
                target: target.clone(),
                wildcard,
            });
            if is_static {
                if wildcard {
                    self.resolution.static_wildcard_imports.push(target);
                } else {
                    self.resolution.static_explicit_imports.push(target);
                }
            } else if wildcard {
                self.resolution.wildcard_imports.push(target);
            } else {
                self.resolution.explicit_imports.push(target);
            }
            index = end + 1;
        }
    }

    fn parse_top_level(&mut self, start: usize) {
        let len = self.tokens.len();
        let mut index = start;
        while index < len {
            if self.tokens[index].text == ";" {
                index += 1;
                continue;
            }
            let core = skip_prefix(&self.tokens, index, len);
            if type_keyword_at(&self.tokens, core).is_some() {
                let module_id = self.module_id.clone();
                let next = self.parse_type(index, core, len, &module_id, "", "defines");
                if next > index {
                    index = next;
                    continue;
                }
            }
            let mut end = next_top_level_terminator(&self.tokens, index, len);
            if end <= index {
                end = index + 1;
            }
            let excerpt = source_excerpt(&self.source, &self.tokens, index, end);
            let span = token_span(&self.path, &self.tokens, index, end);
            self.state.facts.add_unresolved(
                &self.module_id,
                "defines",
                &excerpt,
                "unsupported-form",
                Some(&self.path),
                span,
                None,
            );
            index = end;
        }
    }

    fn parse_type(
        &mut self,
        start: usize,
        keyword_index: usize,
        limit: usize,
        owner_id: &str,
        parent_qualified_name: &str,
        relation: &str,
    ) -> usize {
        let Some((keyword, declaration_kind)) = type_keyword_at(&self.tokens, keyword_index) else {
            return start;
        };
        let name_index = if keyword == "annotation" {
            keyword_index + 2
        } else {
            keyword_index + 1
        };
        if name_index >= limit || !identifier_token(&self.tokens[name_index].text) {
            let end = limit.min(name_index + 1);
            let excerpt = source_excerpt(&self.source, &self.tokens, start, end);
            let span = token_span(&self.path, &self.tokens, start, end);
            self.state.facts.add_unresolved(
                owner_id,
                "defines",
                &excerpt,
                "unsupported-form",
                Some(&self.path),
                span,
                None,
            );
            return end;
        }
        let Some(body_open) = find_type_body(&self.tokens, name_index + 1, limit) else {
            let mut end = next_top_level_terminator(&self.tokens, name_index + 1, limit);
            if end <= name_index {
                end = limit.min(name_index + 1);
            }
            let excerpt = source_excerpt(&self.source, &self.tokens, start, end);
            let span = token_span(&self.path, &self.tokens, start, end);
            self.state.facts.add_unresolved(
                owner_id,
                "defines",
                &excerpt,
                "unsupported-form",
                Some(&self.path),
                span,
                None,
            );
            return end;
        };
        let body_close = match matching_token(&self.tokens, body_open, limit, "{", "}") {
            Some(close) => close,
            None => {
                let msg = format!(
                    "unclosed {declaration_kind} {}",
                    self.tokens[name_index].text
                );
                let span = token_span(
                    &self.path,
                    &self.tokens,
                    keyword_index,
                    limit.min(body_open + 1),
                );
                self.state.facts.add_unresolved(
                    owner_id,
                    "defines",
                    &msg,
                    "unsupported-form",
                    Some(&self.path),
                    span,
                    None,
                );
                if limit == 0 || limit - 1 < body_open {
                    return limit;
                }
                limit - 1
            }
        };

        let name = self.tokens[name_index].text.clone();
        let qualified_name = if !parent_qualified_name.is_empty() {
            format!("{parent_qualified_name}.{name}")
        } else if !self.package_name.is_empty() {
            format!("{}.{name}", self.package_name)
        } else {
            name.clone()
        };
        let kind = if matches!(declaration_kind, "interface" | "annotation") {
            "interface"
        } else {
            "type"
        };
        let modifiers = modifier_list(&self.tokens, start, keyword_index);
        let mut attrs = vec![("declaration_kind", json!(declaration_kind))];
        if !modifiers.is_empty() {
            attrs.push(("modifiers", json!(modifiers)));
        }
        let type_span = token_span(&self.path, &self.tokens, keyword_index, body_close + 1);
        let id = self.state.facts.add_node(
            kind,
            &name,
            &self.path,
            &qualified_name,
            &qualified_name,
            Some(&self.path),
            type_span.clone(),
            Some(object_attributes(attrs)),
            None,
        );
        self.state
            .register_type(&qualified_name, &id, declaration_kind);
        self.state
            .facts
            .add_edge(owner_id, &id, relation, Some(&self.path), type_span, None);
        self.queue_annotations(&id, parent_qualified_name, start, keyword_index);
        self.parse_type_relationships(&id, parent_qualified_name, name_index + 1, body_open);
        if declaration_kind == "record" {
            let types =
                self.parse_record_components(&id, &qualified_name, name_index + 1, body_open);
            self.record_component_types
                .insert(qualified_name.clone(), types);
        }
        let member_start = if declaration_kind == "enum" {
            enum_member_start(&self.tokens, body_open + 1, body_close)
        } else {
            body_open + 1
        };
        self.parse_members(&id, &qualified_name, &name, member_start, body_close);
        body_close + 1
    }

    fn parse_type_relationships(
        &mut self,
        source_id: &str,
        lexical_owner: &str,
        start: usize,
        end: usize,
    ) {
        let clauses = type_header_clauses(&self.tokens, start, end);
        for clause in clauses {
            let (relation, extra_role) = match clause.keyword {
                "implements" => ("implements", None),
                "permits" => ("references", Some("permitted-subtype")),
                _ => ("extends", None),
            };
            let segments = split_top_level(&self.tokens, clause.start, clause.end, ",");
            for (seg_start, seg_end) in segments {
                let mut attrs = vec![("clause", json!(clause.keyword))];
                if let Some(role) = extra_role {
                    attrs.push(("role", json!(role)));
                }
                let attributes = object_attributes(attrs);
                let expression = source_excerpt(&self.source, &self.tokens, seg_start, seg_end);
                let reference_span = token_span(&self.path, &self.tokens, seg_start, seg_end);
                let Some(name) = header_type_name(&self.tokens, seg_start, seg_end) else {
                    self.state.facts.add_unresolved(
                        source_id,
                        relation,
                        &expression,
                        "unsupported-form",
                        Some(&self.path),
                        reference_span,
                        Some(attributes),
                    );
                    continue;
                };
                self.queue_relationship(
                    source_id,
                    relation,
                    expression,
                    name,
                    lexical_owner,
                    reference_span,
                    false,
                    Some(attributes),
                );
            }
        }
    }

    fn queue_annotations(
        &mut self,
        target_id: &str,
        lexical_owner: &str,
        start: usize,
        end: usize,
    ) {
        let annotations = annotation_references(&self.source, &self.tokens, start, end);
        for annotation in annotations {
            let span = token_span(&self.path, &self.tokens, annotation.start, annotation.end);
            let attrs = object_attributes([("expression", json!(annotation.expression))]);
            self.queue_relationship(
                target_id,
                "annotates",
                annotation.expression,
                annotation.name,
                lexical_owner,
                span,
                true,
                Some(attrs),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn queue_relationship(
        &mut self,
        source: &str,
        relation: &'static str,
        expression: String,
        lookup_name: String,
        lexical_owner: &str,
        span: Option<SourceSpan>,
        annotation: bool,
        attributes: Option<serde_json::Value>,
    ) {
        self.state.relationships.push(RelationshipEvidence {
            annotation,
            attributes,
            context: self.resolution.clone(),
            expression,
            lexical_owner: lexical_owner.to_owned(),
            lookup_name,
            owner: self.path.clone(),
            relation,
            source: source.to_owned(),
            span,
        });
    }

    fn queue_type_reference(
        &mut self,
        source_id: &str,
        type_name: &str,
        lexical_owner: &str,
        span: Option<SourceSpan>,
    ) {
        if type_name.is_empty()
            || super::parser_helpers::is_primitive_type(type_name)
            || type_name == "void"
        {
            return;
        }
        self.state.type_references.push(TypeReferenceEvidence {
            context: self.resolution.clone(),
            lexical_owner: lexical_owner.to_owned(),
            lookup_name: type_name.to_owned(),
            owner: self.path.clone(),
            source: source_id.to_owned(),
            span,
        });
    }

    fn parse_members(
        &mut self,
        owner_id: &str,
        owner_qualified_name: &str,
        owner_name: &str,
        start: usize,
        limit: usize,
    ) {
        let mut index = start;
        while index < limit {
            if self.tokens[index].text == ";" {
                index += 1;
                continue;
            }
            let core = skip_prefix(&self.tokens, index, limit);
            if type_keyword_at(&self.tokens, core).is_some() {
                let next = self.parse_type(
                    index,
                    core,
                    limit,
                    owner_id,
                    owner_qualified_name,
                    "contains",
                );
                if next > index {
                    index = next;
                    continue;
                }
            }
            let Some((delimiter, delimiter_text)) =
                find_member_delimiter(&self.tokens, index, limit)
            else {
                let excerpt = source_excerpt(&self.source, &self.tokens, index, limit);
                let span = token_span(&self.path, &self.tokens, index, limit);
                self.state.facts.add_unresolved(
                    owner_id,
                    "defines",
                    &excerpt,
                    "unsupported-form",
                    Some(&self.path),
                    span,
                    None,
                );
                return;
            };
            if delimiter_text == "{" {
                let Some(close) = matching_token(&self.tokens, delimiter, limit, "{", "}") else {
                    let excerpt = source_excerpt(&self.source, &self.tokens, index, delimiter + 1);
                    let span = token_span(&self.path, &self.tokens, index, delimiter + 1);
                    self.state.facts.add_unresolved(
                        owner_id,
                        "defines",
                        &excerpt,
                        "unsupported-form",
                        Some(&self.path),
                        span,
                        None,
                    );
                    return;
                };
                if self.parse_callable(
                    owner_id,
                    owner_qualified_name,
                    owner_name,
                    index,
                    delimiter,
                    close + 1,
                ) || initializer_header(&self.tokens, core, delimiter)
                {
                    index = close + 1;
                    continue;
                }
                let excerpt = source_excerpt(&self.source, &self.tokens, index, close + 1);
                let span = token_span(&self.path, &self.tokens, index, close + 1);
                self.state.facts.add_unresolved(
                    owner_id,
                    "defines",
                    &excerpt,
                    "unsupported-form",
                    Some(&self.path),
                    span,
                    None,
                );
                index = close + 1;
                continue;
            }
            if self.parse_callable(
                owner_id,
                owner_qualified_name,
                owner_name,
                index,
                delimiter,
                delimiter + 1,
            ) {
                index = delimiter + 1;
                continue;
            }
            if self.parse_fields(owner_id, owner_qualified_name, index, delimiter) {
                index = delimiter + 1;
                continue;
            }
            let excerpt = source_excerpt(&self.source, &self.tokens, index, delimiter + 1);
            let span = token_span(&self.path, &self.tokens, index, delimiter + 1);
            self.state.facts.add_unresolved(
                owner_id,
                "defines",
                &excerpt,
                "unsupported-form",
                Some(&self.path),
                span,
                None,
            );
            index = delimiter + 1;
        }
    }

    fn parse_callable(
        &mut self,
        owner_id: &str,
        owner_qualified_name: &str,
        owner_name: &str,
        start: usize,
        header_end: usize,
        declaration_end: usize,
    ) -> bool {
        let core = skip_prefix(&self.tokens, start, header_end);
        if core >= header_end {
            return false;
        }
        let mut compact = false;
        let (open_opt, close_opt, name_index) =
            if let Some((open, close)) = callable_parameters(&self.tokens, core, header_end) {
                if open == 0 || open - 1 < core || !identifier_token(&self.tokens[open - 1].text) {
                    return false;
                }
                (Some(open), Some(close), open - 1)
            } else if header_end == core + 1 && self.tokens[core].text == owner_name {
                compact = true;
                (None, None, core)
            } else {
                return false;
            };

        let name = self.tokens[name_index].text.clone();
        let constructor = name == owner_name;
        if !constructor && name_index == core {
            return false;
        }

        let mut parameter_types = Vec::new();
        let mut parameters = Vec::new();
        if compact {
            if let Some(types) = self.record_component_types.get(owner_qualified_name) {
                parameter_types.extend(types.iter().cloned());
            }
        } else {
            let open = open_opt.expect("open paren");
            let close = close_opt.expect("close paren");
            let Some(parsed_params) = parse_parameters(&self.tokens, open + 1, close) else {
                return false;
            };
            for param in &parsed_params {
                parameter_types.push(param.type_name.clone());
            }
            parameters = parsed_params;
        }

        let signature = parameter_types.join(",");
        let (kind, qualified_name, declaration_kind) = if constructor {
            (
                "constructor",
                format!("{owner_qualified_name}.<init>({signature})"),
                if compact {
                    "compact-constructor"
                } else {
                    "constructor"
                },
            )
        } else {
            (
                "method",
                format!("{owner_qualified_name}.{name}({signature})"),
                "method",
            )
        };

        let mut attrs = vec![
            ("declaration_kind", json!(declaration_kind)),
            ("parameter_types", json!(parameter_types)),
        ];
        let mut return_receiver_type = String::new();
        if !constructor {
            let return_type = normalized_tokens(&self.tokens[core..name_index]);
            if return_type.is_empty() {
                return false;
            }
            let return_start = if self.tokens[core].text == "<"
                && let Some(close) = matching_token(&self.tokens, core, name_index, "<", ">")
            {
                close + 1
            } else {
                core
            };
            return_receiver_type = receiver_declared_type(&self.tokens, return_start, name_index);
            attrs.push(("return_type", json!(return_type)));
        }
        let modifiers = modifier_list(&self.tokens, start, core);
        if !modifiers.is_empty() {
            attrs.push(("modifiers", json!(modifiers)));
        }

        let callable_span = token_span(&self.path, &self.tokens, core, declaration_end);
        let id = self.state.facts.add_node(
            kind,
            &name,
            &self.path,
            &qualified_name,
            &qualified_name,
            Some(&self.path),
            callable_span.clone(),
            Some(object_attributes(attrs)),
            None,
        );
        self.state.register_declaration(&qualified_name, &id);
        self.state.facts.add_edge(
            owner_id,
            &id,
            "contains",
            Some(&self.path),
            callable_span.clone(),
            None,
        );
        self.queue_annotations(&id, owner_qualified_name, start, core);
        if !return_receiver_type.is_empty() {
            self.queue_type_reference(
                &id,
                &return_receiver_type,
                owner_qualified_name,
                callable_span,
            );
        }

        let mut parameter_ids = HashMap::with_capacity(parameters.len());
        let mut parameter_receiver_types = HashMap::with_capacity(parameters.len());
        for (idx, param) in parameters.iter().enumerate() {
            let param_qname = format!("{qualified_name}#parameter:{idx}:{}", param.name);
            let param_span = token_span(&self.path, &self.tokens, param.start, param.end);
            let param_id = self.state.facts.add_node(
                "parameter",
                &param.name,
                &self.path,
                &param_qname,
                &param_qname,
                Some(&self.path),
                param_span.clone(),
                Some(object_attributes([
                    ("index", json!(idx)),
                    ("type", json!(param.type_name)),
                    ("varargs", json!(param.varargs)),
                ])),
                None,
            );
            self.state.register_declaration(&param_qname, &param_id);
            parameter_ids.insert(param.name.clone(), param_id.clone());
            parameter_receiver_types.insert(param.name.clone(), param.receiver_type.clone());
            self.state.facts.add_edge(
                &id,
                &param_id,
                "contains",
                Some(&self.path),
                param_span.clone(),
                None,
            );
            let param_core = skip_prefix(&self.tokens, param.start, param.end);
            self.queue_annotations(&param_id, owner_qualified_name, param.start, param_core);
            if !param.receiver_type.is_empty() {
                self.queue_type_reference(
                    &param_id,
                    &param.receiver_type,
                    owner_qualified_name,
                    param_span,
                );
            }
        }

        let body_range = if header_end < declaration_end && self.tokens[header_end].text == "{" {
            Some((header_end + 1, declaration_end - 1))
        } else {
            None
        };

        self.state.register_callable(CallableDeclaration {
            arity: parameter_types.len(),
            body_range,
            constructor,
            context: self.resolution.clone(),
            id,
            modifiers,
            name,
            owner_id: owner_id.to_owned(),
            owner_qualified_name: owner_qualified_name.to_owned(),
            parameter_ids,
            parameter_receiver_types,
            parameter_types,
            path: self.path.clone(),
            signature,
            source: Arc::clone(&self.source),
            tokens: Arc::clone(&self.tokens),
        });
        true
    }

    fn parse_fields(
        &mut self,
        owner_id: &str,
        owner_qualified_name: &str,
        start: usize,
        end: usize,
    ) -> bool {
        let core = skip_prefix(&self.tokens, start, end);
        let segments = split_top_level(&self.tokens, core, end, ",");
        if segments.is_empty() {
            return false;
        }
        let Some(first_name) = variable_name(&self.tokens, segments[0].0, segments[0].1) else {
            return false;
        };
        if first_name == core {
            return false;
        }
        let type_name = normalized_tokens(&self.tokens[core..first_name]);
        if type_name.is_empty() {
            return false;
        }
        let receiver_type = receiver_declared_type(&self.tokens, core, first_name);
        let modifiers = modifier_list(&self.tokens, start, core);
        let mut parsed = Vec::with_capacity(segments.len());
        for (idx, (seg_start, seg_end)) in segments.into_iter().enumerate() {
            let Some(name_index) = variable_name(&self.tokens, seg_start, seg_end) else {
                return false;
            };
            parsed.push((
                idx,
                seg_start,
                seg_end,
                self.tokens[name_index].text.clone(),
            ));
        }
        for (idx, seg_start, seg_end, name) in parsed {
            let qualified_name = format!("{owner_qualified_name}.{name}");
            let mut attrs = vec![
                ("declaration_kind", json!("field")),
                ("type", json!(type_name)),
            ];
            if !modifiers.is_empty() {
                attrs.push(("modifiers", json!(modifiers)));
            }
            let field_span = token_span(&self.path, &self.tokens, seg_start, seg_end);
            let id = self.state.facts.add_node(
                "field",
                &name,
                &self.path,
                &qualified_name,
                &qualified_name,
                Some(&self.path),
                field_span.clone(),
                Some(object_attributes(attrs)),
                None,
            );
            self.state.register_declaration(&qualified_name, &id);
            self.state.register_field(FieldDeclaration {
                declared_type: receiver_type.clone(),
                id: id.clone(),
                modifiers: modifiers.clone(),
                name,
                owner_id: owner_id.to_owned(),
            });
            self.state.facts.add_edge(
                owner_id,
                &id,
                "contains",
                Some(&self.path),
                field_span.clone(),
                Some(object_attributes([("declarator_index", json!(idx))])),
            );
            self.queue_annotations(&id, owner_qualified_name, start, core);
            if !receiver_type.is_empty() {
                self.queue_type_reference(&id, &receiver_type, owner_qualified_name, field_span);
            }
        }
        true
    }

    fn parse_record_components(
        &mut self,
        owner_id: &str,
        owner_qualified_name: &str,
        start: usize,
        end: usize,
    ) -> Vec<String> {
        let Some(open) = find_token(&self.tokens, start, end, "(") else {
            return Vec::new();
        };
        let Some(close) = matching_token(&self.tokens, open, end, "(", ")") else {
            let span = token_span(&self.path, &self.tokens, open, end.min(open + 1));
            self.state.facts.add_unresolved(
                owner_id,
                "defines",
                "record component list",
                "unsupported-form",
                Some(&self.path),
                span,
                None,
            );
            return Vec::new();
        };
        let Some(components) = parse_parameters(&self.tokens, open + 1, close) else {
            if close > open + 1 {
                let excerpt = source_excerpt(&self.source, &self.tokens, open, close + 1);
                let span = token_span(&self.path, &self.tokens, open, close + 1);
                self.state.facts.add_unresolved(
                    owner_id,
                    "defines",
                    &excerpt,
                    "unsupported-form",
                    Some(&self.path),
                    span,
                    None,
                );
            }
            return Vec::new();
        };
        let mut types = Vec::with_capacity(components.len());
        for (idx, component) in components.iter().enumerate() {
            types.push(component.type_name.clone());
            let qualified_name = format!("{owner_qualified_name}.{}", component.name);
            let component_span =
                token_span(&self.path, &self.tokens, component.start, component.end);
            let id = self.state.facts.add_node(
                "field",
                &component.name,
                &self.path,
                &qualified_name,
                &qualified_name,
                Some(&self.path),
                component_span.clone(),
                Some(object_attributes([
                    ("declaration_kind", json!("record-component")),
                    ("index", json!(idx)),
                    ("type", json!(component.type_name)),
                ])),
                None,
            );
            self.state.register_declaration(&qualified_name, &id);
            self.state.register_field(FieldDeclaration {
                declared_type: component.receiver_type.clone(),
                id: id.clone(),
                modifiers: Vec::new(),
                name: component.name.clone(),
                owner_id: owner_id.to_owned(),
            });
            self.state.facts.add_edge(
                owner_id,
                &id,
                "contains",
                Some(&self.path),
                component_span.clone(),
                None,
            );
            let component_core = skip_prefix(&self.tokens, component.start, component.end);
            self.queue_annotations(&id, owner_qualified_name, component.start, component_core);
            if !component.receiver_type.is_empty() {
                self.queue_type_reference(
                    &id,
                    &component.receiver_type,
                    owner_qualified_name,
                    component_span,
                );
            }
        }
        types
    }
}
