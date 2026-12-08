use std::collections::{HashMap, HashSet};

use serde_json::json;

use crate::SourceSpan;

use super::facts::{insert_attribute, object_attributes};
use super::lexer::Token;
use super::parser_helpers::{
    identifier_token, is_primitive_type, matching_token, qualified_chain_start,
    qualified_token_name, receiver_type_prefix, simple_name, source_excerpt, split_top_level,
    token_span,
};
use super::relationships::{AnalysisState, CallableDeclaration};

const NON_CALL_KEYWORDS: &[&str] = &[
    "assert",
    "catch",
    "do",
    "for",
    "if",
    "return",
    "switch",
    "synchronized",
    "throw",
    "try",
    "while",
];

#[derive(Debug, Clone)]
pub(super) struct InvocationEvidence {
    pub(super) arguments: Vec<(usize, usize)>,
    pub(super) arity: Option<usize>,
    pub(super) end: usize,
    pub(super) expression: String,
    pub(super) kind: &'static str,
    pub(super) name: String,
    pub(super) qualifier: String,
    pub(super) start: usize,
}

#[derive(Debug, Clone)]
pub(super) struct LocalReceiverDeclaration {
    pub(super) declared_at: usize,
    pub(super) name: String,
    pub(super) scope_end: usize,
    pub(super) scope_start: usize,
    pub(super) type_name: String,
}

#[derive(Debug, Clone)]
pub(super) struct ReceiverTypes {
    pub(super) locals: Vec<LocalReceiverDeclaration>,
    pub(super) parameters: HashMap<String, String>,
}

impl ReceiverTypes {
    pub(super) fn declared_type(&self, name: &str, use_index: usize) -> Option<&str> {
        let mut best: Option<&LocalReceiverDeclaration> = None;
        for decl in &self.locals {
            if decl.name != name
                || decl.declared_at >= use_index
                || use_index >= decl.scope_end
                || use_index < decl.scope_start
            {
                continue;
            }
            let replace = match best {
                None => true,
                Some(prev) => {
                    decl.scope_start > prev.scope_start
                        || (decl.scope_start == prev.scope_start
                            && decl.declared_at > prev.declared_at)
                }
            };
            if replace {
                best = Some(decl);
            }
        }
        if let Some(local) = best {
            return Some(local.type_name.as_str());
        }
        self.parameters.get(name).map(String::as_str)
    }
}

pub(super) fn collect_receiver_types(
    callable: &CallableDeclaration,
    ignored: &HashSet<usize>,
) -> ReceiverTypes {
    let mut result = ReceiverTypes {
        locals: Vec::new(),
        parameters: callable.parameter_receiver_types.clone(),
    };
    let Some((body_start, body_end)) = callable.body_range else {
        return result;
    };
    let tokens = &callable.tokens;
    let mut blocks = vec![(body_start, body_end)];
    let (mut paren, mut bracket) = (0usize, 0usize);
    let mut statement_start = true;
    for index in body_start..body_end {
        let text = tokens[index].text.as_str();
        if !ignored.contains(&index) && statement_start && paren == 0 && bracket == 0 {
            if let Some(declarations) = simple_local_receiver_declarations(tokens, index, body_end)
            {
                let &(scope_start, scope_end) = blocks.last().expect("block stack");
                for mut decl in declarations {
                    decl.scope_start = scope_start;
                    decl.scope_end = scope_end;
                    result.locals.push(decl);
                }
            }
            statement_start = false;
        }
        match text {
            "(" => paren += 1,
            ")" => paren = paren.saturating_sub(1),
            "[" => bracket += 1,
            "]" => bracket = bracket.saturating_sub(1),
            "{" => {
                if let Some(close) = matching_token(tokens, index, body_end, "{", "}") {
                    blocks.push((index + 1, close));
                }
                statement_start = true;
            }
            "}" => {
                if blocks.len() > 1 && blocks.last().is_some_and(|&(_, end)| end == index) {
                    blocks.pop();
                }
                statement_start = true;
            }
            ";" if paren == 0 && bracket == 0 => {
                statement_start = true;
            }
            _ => {}
        }
    }
    result
}

fn simple_local_receiver_declarations(
    tokens: &[Token],
    start: usize,
    end: usize,
) -> Option<Vec<LocalReceiverDeclaration>> {
    let statement_end = local_statement_end(tokens, start, end)?;
    let mut core = start;
    if tokens[core].text == "final" {
        core += 1;
    }
    let (mut type_name, name_index) = receiver_type_prefix(tokens, core, statement_end)?;
    if name_index >= statement_end || !identifier_token(&tokens[name_index].text) {
        return None;
    }
    let next = name_index + 1;
    if next < statement_end && tokens[next].text != "=" && tokens[next].text != "," {
        return None;
    }
    // Infer `var x = new Type(...)` directly.
    if type_name == "var"
        && next + 2 < statement_end
        && tokens[next].text == "="
        && tokens[next + 1].text == "new"
        && let Some((inferred, _)) = receiver_type_prefix(tokens, next + 2, statement_end)
        && !is_primitive_type(&inferred)
    {
        type_name = inferred;
    }
    let mut result = vec![LocalReceiverDeclaration {
        declared_at: name_index,
        name: tokens[name_index].text.clone(),
        scope_end: 0,
        scope_start: 0,
        type_name: type_name.clone(),
    }];
    let (mut paren, mut bracket, mut braces) = (0usize, 0usize, 0usize);
    for index in (name_index + 1)..statement_end {
        match tokens[index].text.as_str() {
            "(" => paren += 1,
            ")" => paren = paren.saturating_sub(1),
            "[" => bracket += 1,
            "]" => bracket = bracket.saturating_sub(1),
            "{" => braces += 1,
            "}" => braces = braces.saturating_sub(1),
            "," if paren == 0 && bracket == 0 && braces == 0 => {
                let candidate = index + 1;
                if candidate < statement_end && identifier_token(&tokens[candidate].text) {
                    result.push(LocalReceiverDeclaration {
                        declared_at: candidate,
                        name: tokens[candidate].text.clone(),
                        scope_end: 0,
                        scope_start: 0,
                        type_name: type_name.clone(),
                    });
                }
            }
            _ => {}
        }
    }
    Some(result)
}

fn local_statement_end(tokens: &[Token], start: usize, end: usize) -> Option<usize> {
    let (mut paren, mut bracket, mut braces) = (0usize, 0usize, 0usize);
    for (index, token) in tokens.iter().enumerate().take(end).skip(start) {
        match token.text.as_str() {
            "(" => paren += 1,
            ")" => paren = paren.saturating_sub(1),
            "[" => bracket += 1,
            "]" => bracket = bracket.saturating_sub(1),
            "{" => braces += 1,
            "}" => {
                if braces == 0 {
                    return None;
                }
                braces -= 1;
            }
            ";" if paren == 0 && bracket == 0 && braces == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

impl AnalysisState {
    pub(super) fn emit_calls_for(&mut self, callable_index: usize, ignored: &HashSet<usize>) {
        let Some((body_start, body_end)) = self.callables[callable_index].body_range else {
            return;
        };
        let receivers = collect_receiver_types(&self.callables[callable_index], ignored);
        let mut invocations = Vec::new();
        for index in body_start..body_end {
            if ignored.contains(&index) {
                continue;
            }
            if let Some(invocation) =
                callable_invocation(&self.callables[callable_index], index, body_start, body_end)
            {
                invocations.push(invocation);
            }
        }
        for invocation in invocations {
            self.emit_invocation(callable_index, invocation, &receivers);
        }
    }

    pub(super) fn emit_method_references_for(
        &mut self,
        callable_index: usize,
        ignored: &HashSet<usize>,
    ) {
        let Some((body_start, body_end)) = self.callables[callable_index].body_range else {
            return;
        };
        let receivers = collect_receiver_types(&self.callables[callable_index], ignored);
        let mut refs_to_emit: Vec<(String, String, String, Option<SourceSpan>)> = Vec::new();
        {
            let callable = &self.callables[callable_index];
            let tokens = &callable.tokens;
            let mut index = body_start;
            while index + 2 < body_end {
                if ignored.contains(&index)
                    || tokens[index].text != ":"
                    || tokens[index + 1].text != ":"
                {
                    index += 1;
                    continue;
                }
                let member_index = index + 2;
                if member_index >= body_end
                    || (!identifier_token(&tokens[member_index].text)
                        && tokens[member_index].text != "new")
                {
                    index += 2;
                    continue;
                }
                if index == body_start || !identifier_token(&tokens[index - 1].text) {
                    index += 2;
                    continue;
                }
                let chain_start = qualified_chain_start(tokens, index - 1);
                let Some(qualifier) = qualified_token_name(&tokens[chain_start..index]) else {
                    index += 2;
                    continue;
                };
                let member = tokens[member_index].text.as_str();
                let target_type_id =
                    self.resolve_member_ref_owner(callable, &qualifier, chain_start, &receivers);
                if let Some(owner_id) = target_type_id {
                    let matches: Vec<usize> = if member == "new" {
                        self.callables
                            .iter()
                            .enumerate()
                            .filter(|(_, c)| c.constructor && c.owner_id == owner_id)
                            .map(|(i, _)| i)
                            .collect()
                    } else {
                        let mut found: Vec<usize> = self
                            .callables
                            .iter()
                            .enumerate()
                            .filter(|(_, c)| {
                                !c.constructor && c.owner_id == owner_id && c.name == member
                            })
                            .map(|(i, _)| i)
                            .collect();
                        if found.is_empty() {
                            for ancestor in self.ancestor_types(&owner_id) {
                                found = self
                                    .callables
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, c)| {
                                        !c.constructor && c.owner_id == ancestor && c.name == member
                                    })
                                    .map(|(i, _)| i)
                                    .collect();
                                if !found.is_empty() {
                                    break;
                                }
                            }
                        }
                        found
                    };
                    if matches.len() == 1 {
                        let span =
                            token_span(&callable.path, tokens, chain_start, member_index + 1);
                        refs_to_emit.push((
                            callable.id.clone(),
                            self.callables[matches[0]].id.clone(),
                            callable.path.clone(),
                            span,
                        ));
                    }
                }
                index += 2;
            }
        }
        for (source, target, path, span) in refs_to_emit {
            self.facts
                .add_edge(&source, &target, "references", Some(&path), span, None);
        }
    }

    fn resolve_member_ref_owner(
        &self,
        callable: &CallableDeclaration,
        qualifier: &str,
        use_index: usize,
        receivers: &ReceiverTypes,
    ) -> Option<String> {
        if qualifier == "this" {
            return Some(callable.owner_id.clone());
        }
        if qualifier == "super" {
            let parents = self.direct_superclasses(&callable.owner_id);
            return (parents.len() == 1).then(|| parents[0].clone());
        }
        if !qualifier.contains('.')
            && let Some(type_name) = receivers.declared_type(qualifier, use_index)
            && !type_name.is_empty()
            && !is_primitive_type(type_name)
        {
            let types = self.resolve_type_declarations(
                type_name,
                &callable.owner_qualified_name,
                &callable.context,
            );
            if types.len() == 1 {
                return Some(types[0].id.clone());
            }
        }
        let types = self.resolve_type_declarations(
            qualifier,
            &callable.owner_qualified_name,
            &callable.context,
        );
        (types.len() == 1).then(|| types[0].id.clone())
    }

    fn emit_invocation(
        &mut self,
        callable_index: usize,
        invocation: InvocationEvidence,
        receivers: &ReceiverTypes,
    ) {
        let arity_json = invocation.arity.map_or(-1_i64, |n| n as i64);
        let attributes = object_attributes([
            ("arity", json!(arity_json)),
            ("invocation_kind", json!(invocation.kind)),
        ]);
        let invocation_span = token_span(
            &self.callables[callable_index].path,
            &self.callables[callable_index].tokens,
            invocation.start,
            invocation.end,
        );
        if invocation.kind == "unsupported" {
            let source_id = self.callables[callable_index].id.clone();
            let path = self.callables[callable_index].path.clone();
            self.facts.add_unresolved(
                &source_id,
                "calls",
                &invocation.expression,
                "unsupported-form",
                Some(&path),
                invocation_span,
                Some(attributes),
            );
            return;
        }
        let arity = invocation.arity.unwrap_or(0);
        let (mut candidates, reason) = {
            let callable = &self.callables[callable_index];
            match invocation.kind {
                "unqualified" => self.unqualified_call_candidates(callable, &invocation, arity),
                "qualified" => {
                    self.qualified_call_candidates(callable, &invocation, receivers, arity)
                }
                "constructor" => {
                    let types = self.resolve_type_declarations(
                        &invocation.qualifier,
                        &callable.owner_qualified_name,
                        &callable.context,
                    );
                    match types.len() {
                        0 => (Vec::new(), "external-target"),
                        1 => (
                            self.callable_candidates(&types[0].id, "", arity, true, false),
                            "unsupported-form",
                        ),
                        _ => (Vec::new(), "ambiguous-target"),
                    }
                }
                "this-constructor" => {
                    let mut list =
                        self.callable_candidates(&callable.owner_id, "", arity, true, false);
                    list.retain(|&idx| self.callables[idx].id != callable.id);
                    (list, "unsupported-form")
                }
                "super-constructor" => {
                    let parents = self.direct_superclasses(&callable.owner_id);
                    match parents.len() {
                        0 => (Vec::new(), "external-target"),
                        1 => (
                            self.callable_candidates(&parents[0], "", arity, true, false),
                            "unsupported-form",
                        ),
                        _ => (Vec::new(), "ambiguous-target"),
                    }
                }
                _ => (Vec::new(), "dynamic-target"),
            }
        };

        if candidates.len() >= 2 {
            let callable = &self.callables[callable_index];
            candidates =
                self.narrow_argument_candidates(callable, &invocation, receivers, candidates);
        }

        let source_id = self.callables[callable_index].id.clone();
        let path = self.callables[callable_index].path.clone();
        if candidates.is_empty() {
            self.facts.add_unresolved(
                &source_id,
                "calls",
                &invocation.expression,
                reason,
                Some(&path),
                invocation_span,
                Some(attributes),
            );
            return;
        }
        let (relation, edge_attrs) = if candidates.len() > 1 {
            (
                "possible-calls",
                insert_attribute(Some(attributes), "candidate_count", json!(candidates.len())),
            )
        } else {
            ("calls", attributes)
        };
        let target_ids: Vec<String> = candidates
            .into_iter()
            .map(|idx| self.callables[idx].id.clone())
            .collect();
        for target_id in target_ids {
            self.facts.add_edge(
                &source_id,
                &target_id,
                relation,
                Some(&path),
                invocation_span.clone(),
                Some(edge_attrs.clone()),
            );
        }
    }

    fn unqualified_call_candidates(
        &self,
        callable: &CallableDeclaration,
        invocation: &InvocationEvidence,
        arity: usize,
    ) -> (Vec<usize>, &'static str) {
        let local = self.callable_candidates_with_ancestors(
            &callable.owner_id,
            &invocation.name,
            arity,
            false,
            false,
        );
        if !local.is_empty() {
            return (local, "dynamic-target");
        }
        // Check static explicit imports (`import static pkg.Helper.staticCall;`)
        let mut static_targets = Vec::new();
        for imported in &callable.context.static_explicit_imports {
            if simple_name(imported) == invocation.name
                && let Some(dot) = imported.rfind('.')
            {
                let type_name = &imported[..dot];
                let types = self.resolve_type_declarations(
                    type_name,
                    &callable.owner_qualified_name,
                    &callable.context,
                );
                if types.len() == 1 {
                    static_targets.extend(self.callable_candidates(
                        &types[0].id,
                        &invocation.name,
                        arity,
                        false,
                        true,
                    ));
                }
            }
        }
        if static_targets.is_empty() {
            // Check static wildcard imports (`import static pkg.Helper.*;`)
            for imported_type in &callable.context.static_wildcard_imports {
                let types = self.resolve_type_declarations(
                    imported_type,
                    &callable.owner_qualified_name,
                    &callable.context,
                );
                if types.len() == 1 {
                    static_targets.extend(self.callable_candidates(
                        &types[0].id,
                        &invocation.name,
                        arity,
                        false,
                        true,
                    ));
                }
            }
        }
        static_targets.sort_by(|&a, &b| self.callables[a].id.cmp(&self.callables[b].id));
        static_targets.dedup();
        (static_targets, "dynamic-target")
    }

    fn qualified_call_candidates(
        &self,
        callable: &CallableDeclaration,
        invocation: &InvocationEvidence,
        receivers: &ReceiverTypes,
        arity: usize,
    ) -> (Vec<usize>, &'static str) {
        if invocation.qualifier == "this" {
            return (
                self.callable_candidates_with_ancestors(
                    &callable.owner_id,
                    &invocation.name,
                    arity,
                    false,
                    false,
                ),
                "dynamic-target",
            );
        }
        if invocation.qualifier == "super" {
            let parents = self.direct_superclasses(&callable.owner_id);
            return match parents.len() {
                0 => (Vec::new(), "external-target"),
                1 => (
                    self.callable_candidates_with_ancestors(
                        &parents[0],
                        &invocation.name,
                        arity,
                        true,
                        false,
                    ),
                    "unsupported-form",
                ),
                _ => (Vec::new(), "ambiguous-target"),
            };
        }

        // Single-identifier receiver: local/parameter first, then enclosing field, then static type.
        if !invocation.qualifier.contains('.') {
            if let Some(type_name) =
                receivers.declared_type(&invocation.qualifier, invocation.start)
            {
                if type_name.is_empty() || is_primitive_type(type_name) {
                    return (Vec::new(), "dynamic-target");
                }
                let (instance_candidates, reason) =
                    self.typed_receiver_candidates(callable, invocation, type_name, arity);
                if !instance_candidates.is_empty() {
                    return (instance_candidates, reason);
                }
                // Java allows calling a static method through a typed local/parameter
                // or when a local shadows a type of the same name (`ReceiverTarget.staticOnly()`).
                let types = self.resolve_type_declarations(
                    type_name,
                    &callable.owner_qualified_name,
                    &callable.context,
                );
                if types.len() == 1 {
                    let static_candidates = self.callable_candidates_with_ancestors(
                        &types[0].id,
                        &invocation.name,
                        arity,
                        false,
                        true,
                    );
                    if !static_candidates.is_empty() {
                        return (static_candidates, "unsupported-form");
                    }
                }
                return (Vec::new(), reason);
            }
            // Enclosing class field receiver (`helper.run()`).
            let fields = self.field_candidates_with_ancestors(
                &callable.owner_id,
                &invocation.qualifier,
                false,
            );
            if fields.len() == 1
                && !fields[0].declared_type.is_empty()
                && !is_primitive_type(&fields[0].declared_type)
            {
                return self.typed_receiver_candidates(
                    callable,
                    invocation,
                    &fields[0].declared_type,
                    arity,
                );
            }
        } else if let Some(field_name) = invocation.qualifier.strip_prefix("this.")
            && !field_name.contains('.')
        {
            let fields =
                self.field_candidates_with_ancestors(&callable.owner_id, field_name, false);
            if fields.len() == 1
                && !fields[0].declared_type.is_empty()
                && !is_primitive_type(&fields[0].declared_type)
            {
                return self.typed_receiver_candidates(
                    callable,
                    invocation,
                    &fields[0].declared_type,
                    arity,
                );
            }
        } else {
            let root = invocation
                .qualifier
                .split('.')
                .next()
                .unwrap_or(&invocation.qualifier);
            if receivers.declared_type(root, invocation.start).is_some() {
                return (Vec::new(), "dynamic-target");
            }
        }

        let types = self.resolve_type_declarations(
            &invocation.qualifier,
            &callable.owner_qualified_name,
            &callable.context,
        );
        match types.len() {
            0 => {
                if type_like_qualifier(&invocation.qualifier) {
                    (Vec::new(), "external-target")
                } else {
                    (Vec::new(), "dynamic-target")
                }
            }
            1 => (
                self.callable_candidates_with_ancestors(
                    &types[0].id,
                    &invocation.name,
                    arity,
                    false,
                    true,
                ),
                "unsupported-form",
            ),
            _ => (Vec::new(), "ambiguous-target"),
        }
    }

    fn typed_receiver_candidates(
        &self,
        callable: &CallableDeclaration,
        invocation: &InvocationEvidence,
        type_name: &str,
        arity: usize,
    ) -> (Vec<usize>, &'static str) {
        let types = self.resolve_type_declarations(
            type_name,
            &callable.owner_qualified_name,
            &callable.context,
        );
        match types.len() {
            0 => (Vec::new(), "external-target"),
            1 => (
                self.callable_candidates_with_ancestors(
                    &types[0].id,
                    &invocation.name,
                    arity,
                    true,
                    false,
                ),
                "unsupported-form",
            ),
            _ => (Vec::new(), "ambiguous-target"),
        }
    }
}

fn callable_invocation(
    callable: &CallableDeclaration,
    name_index: usize,
    body_start: usize,
    body_end: usize,
) -> Option<InvocationEvidence> {
    let tokens = &callable.tokens;
    if name_index + 1 >= body_end
        || !identifier_token(&tokens[name_index].text)
        || tokens[name_index + 1].text != "("
    {
        return None;
    }
    let name = tokens[name_index].text.as_str();
    if NON_CALL_KEYWORDS.contains(&name)
        || (name_index > body_start && tokens[name_index - 1].text == "@")
    {
        return None;
    }
    let Some(close) = matching_token(tokens, name_index + 1, body_end, "(", ")") else {
        return Some(InvocationEvidence {
            arguments: Vec::new(),
            arity: None,
            end: name_index + 2,
            expression: source_excerpt(&callable.source, tokens, name_index, name_index + 2),
            kind: "unsupported",
            name: name.to_owned(),
            qualifier: String::new(),
            start: name_index,
        });
    };
    let arguments = split_top_level(tokens, name_index + 2, close, ",");
    let arity = if name_index + 2 == close {
        0
    } else {
        arguments.len()
    };

    let mut start = name_index;
    let mut kind = "unqualified";
    let mut qualifier = String::new();
    let chain_start = qualified_chain_start(tokens, name_index);

    if chain_start > body_start && tokens[chain_start - 1].text == "new" {
        start = chain_start - 1;
        kind = "constructor";
        let prefix = if chain_start < name_index {
            qualified_token_name(&tokens[chain_start..name_index - 1]).unwrap_or_default()
        } else {
            String::new()
        };
        qualifier = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}.{name}")
        };
    } else if name == "this" {
        kind = "this-constructor";
    } else if name == "super" {
        kind = "super-constructor";
    } else if name_index > body_start && tokens[name_index - 1].text == "." {
        let qualifier_end = name_index - 1;
        if qualifier_end > body_start {
            start = qualified_chain_start(tokens, qualifier_end - 1);
            if start > body_start && tokens[start - 1].text == "@" {
                return None;
            }
            if let Some(value) = qualified_token_name(&tokens[start..qualifier_end]) {
                qualifier = value;
                kind = "qualified";
            } else {
                kind = "dynamic";
                start = name_index;
            }
        } else {
            kind = "dynamic";
            start = name_index;
        }
    }

    Some(InvocationEvidence {
        arguments,
        arity: Some(arity),
        end: close + 1,
        expression: source_excerpt(&callable.source, tokens, start, close + 1),
        kind,
        name: name.to_owned(),
        qualifier,
        start,
    })
}

pub(super) fn type_like_qualifier(qualifier: &str) -> bool {
    simple_name(qualifier)
        .as_bytes()
        .first()
        .is_some_and(|&b| b.is_ascii_uppercase())
}
