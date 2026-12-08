use std::collections::{BTreeMap, HashSet};

use serde_json::json;

use super::facts::{insert_attribute, object_attributes};
use super::lexer::Token;
use super::parser_helpers::{
    identifier_token, is_java_keyword, is_primitive_type, qualified_chain_start,
    qualified_token_name, source_excerpt, token_span,
};
use super::relationships::{AnalysisState, CallableDeclaration};
use super::runtime_calls::{ReceiverTypes, collect_receiver_types, type_like_qualifier};

#[derive(Debug, Clone)]
struct FieldAccess {
    end: usize,
    name: String,
    receiver: String,
    start: usize,
    target: usize,
}

#[derive(Debug, Clone)]
struct WriteAccess {
    access: FieldAccess,
    compound: bool,
}

impl AnalysisState {
    pub(super) fn emit_dataflow_for(&mut self, callable_index: usize, ignored: &HashSet<usize>) {
        let Some((body_start, body_end)) = self.callables[callable_index].body_range else {
            return;
        };
        let (declaration_tokens, local_names, writes, receivers) = {
            let callable = &self.callables[callable_index];
            let (decl_tokens, locals) = local_declarations(callable, ignored, body_start, body_end);
            let writes = find_writes(callable, ignored, body_start, body_end);
            let receivers = collect_receiver_types(callable, ignored);
            (decl_tokens, locals, writes, receivers)
        };

        for write in writes.values() {
            self.emit_access(
                callable_index,
                &write.access,
                "writes",
                &local_names,
                &receivers,
            );
            if write.compound {
                self.emit_access(
                    callable_index,
                    &write.access,
                    "reads",
                    &local_names,
                    &receivers,
                );
            }
        }

        let mut reads = Vec::new();
        {
            let callable = &self.callables[callable_index];
            let tokens = &callable.tokens;
            for index in body_start..body_end {
                if ignored.contains(&index)
                    || !identifier_token(&tokens[index].text)
                    || is_java_keyword(&tokens[index].text)
                    || declaration_tokens.contains(&index)
                    || writes.contains_key(&index)
                {
                    continue;
                }
                if index + 1 < body_end
                    && (tokens[index + 1].text == "."
                        || tokens[index + 1].text == "("
                        || (index + 2 < body_end
                            && tokens[index + 1].text == ":"
                            && tokens[index + 2].text == ":"))
                {
                    continue;
                }
                if index >= body_start + 2
                    && tokens[index - 1].text == ":"
                    && tokens[index - 2].text == ":"
                {
                    continue;
                }
                let Some(access) = access_ending_at(tokens, body_start, index) else {
                    continue;
                };
                if access.receiver.is_empty()
                    && !callable.parameter_ids.contains_key(&access.name)
                    && self
                        .field_candidates_with_ancestors(&callable.owner_id, &access.name, false)
                        .is_empty()
                    && !local_names.contains(&access.name)
                {
                    continue;
                }
                reads.push(access);
            }
        }
        for access in reads {
            self.emit_access(callable_index, &access, "reads", &local_names, &receivers);
        }
    }

    fn emit_access(
        &mut self,
        callable_index: usize,
        access: &FieldAccess,
        relation: &'static str,
        local_names: &HashSet<String>,
        receivers: &ReceiverTypes,
    ) {
        // Local variable accesses shadow fields/parameters and are not modeled as
        // graph nodes; suppress them cleanly rather than emitting bogus unresolveds.
        if access.receiver.is_empty() && local_names.contains(&access.name) {
            return;
        }
        let (candidates, mut reason, source_id, path, access_span, excerpt) = {
            let callable = &self.callables[callable_index];
            let (candidates, reason) =
                self.access_candidates(callable, access, local_names, receivers);
            let span = token_span(&callable.path, &callable.tokens, access.start, access.end);
            let excerpt =
                source_excerpt(&callable.source, &callable.tokens, access.start, access.end);
            (
                candidates,
                reason,
                callable.id.clone(),
                callable.path.clone(),
                span,
                excerpt,
            )
        };
        let attributes = if access.receiver.is_empty() {
            object_attributes([("access_form", json!("identifier"))])
        } else {
            object_attributes([
                ("access_form", json!("member")),
                ("receiver", json!(access.receiver)),
            ])
        };
        if candidates.len() == 1 {
            self.facts.add_edge(
                &source_id,
                &candidates[0],
                relation,
                Some(&path),
                access_span,
                Some(attributes),
            );
            return;
        }
        let attrs = if candidates.len() > 1 {
            reason = "ambiguous-target";
            insert_attribute(Some(attributes), "candidate_count", json!(candidates.len()))
        } else {
            attributes
        };
        self.facts.add_unresolved(
            &source_id,
            relation,
            &excerpt,
            reason,
            Some(&path),
            access_span,
            Some(attrs),
        );
    }

    fn access_candidates(
        &self,
        callable: &CallableDeclaration,
        access: &FieldAccess,
        local_names: &HashSet<String>,
        receivers: &ReceiverTypes,
    ) -> (Vec<String>, &'static str) {
        if access.receiver.is_empty() {
            if let Some(parameter_id) = callable.parameter_ids.get(&access.name) {
                return (vec![parameter_id.clone()], "");
            }
            let ids = self
                .field_candidates_with_ancestors(&callable.owner_id, &access.name, false)
                .into_iter()
                .map(|f| f.id)
                .collect();
            return (ids, "dynamic-target");
        }
        if access.receiver == "this" {
            let ids = self
                .field_candidates_with_ancestors(&callable.owner_id, &access.name, false)
                .into_iter()
                .map(|f| f.id)
                .collect();
            return (ids, "unsupported-form");
        }
        if access.receiver == "super" {
            let mut ids = Vec::new();
            for parent_id in self.direct_superclasses(&callable.owner_id) {
                ids.extend(
                    self.field_candidates_with_ancestors(parent_id, &access.name, false)
                        .into_iter()
                        .map(|f| f.id),
                );
            }
            ids.sort();
            ids.dedup();
            return (ids, "unsupported-form");
        }
        if !access.receiver.contains('.')
            && let Some(type_name) = receivers.declared_type(&access.receiver, access.start)
            && !type_name.is_empty()
            && !is_primitive_type(type_name)
        {
            let types = self.resolve_type_declarations(
                type_name,
                &callable.owner_qualified_name,
                &callable.context,
            );
            if types.len() == 1 {
                let ids: Vec<String> = self
                    .field_candidates_with_ancestors(&types[0].id, &access.name, false)
                    .into_iter()
                    .map(|f| f.id)
                    .collect();
                if !ids.is_empty() {
                    return (ids, "unsupported-form");
                }
            }
        }
        if local_names.contains(&access.receiver)
            || callable.parameter_ids.contains_key(&access.receiver)
        {
            return (Vec::new(), "dynamic-target");
        }
        let types = self.resolve_type_declarations(
            &access.receiver,
            &callable.owner_qualified_name,
            &callable.context,
        );
        match types.len() {
            0 => {
                if type_like_qualifier(&access.receiver) {
                    (Vec::new(), "external-target")
                } else {
                    (Vec::new(), "dynamic-target")
                }
            }
            1 => {
                let ids = self
                    .field_candidates_with_ancestors(&types[0].id, &access.name, true)
                    .into_iter()
                    .map(|f| f.id)
                    .collect();
                (ids, "unsupported-form")
            }
            _ => (Vec::new(), "ambiguous-target"),
        }
    }
}

fn find_writes(
    callable: &CallableDeclaration,
    ignored: &HashSet<usize>,
    body_start: usize,
    body_end: usize,
) -> BTreeMap<usize, WriteAccess> {
    let mut result = BTreeMap::new();
    let tokens = &callable.tokens;
    let mut index = body_start;
    while index < body_end {
        if ignored.contains(&index) {
            index += 1;
            continue;
        }
        if tokens[index].text == "="
            && let Some((target_end, compound)) =
                assignment_target_end(tokens, body_start, index, body_end)
            && let Some(access) = access_ending_at(tokens, body_start, target_end)
        {
            result.insert(access.target, WriteAccess { access, compound });
        }
        if index + 1 < body_end
            && (tokens[index].text == "+" || tokens[index].text == "-")
            && tokens[index + 1].text == tokens[index].text
        {
            let target = if index > body_start && identifier_token(&tokens[index - 1].text) {
                Some(index - 1)
            } else if index + 2 < body_end {
                Some(index + 2)
            } else {
                None
            };
            if let Some(target_idx) = target
                && let Some(access) = access_ending_at(tokens, body_start, target_idx)
            {
                result.insert(
                    access.target,
                    WriteAccess {
                        access,
                        compound: true,
                    },
                );
            }
            index += 2;
            continue;
        }
        index += 1;
    }
    result
}

fn assignment_target_end(
    tokens: &[Token],
    start: usize,
    equals: usize,
    end: usize,
) -> Option<(usize, bool)> {
    if equals + 1 < end && matches!(tokens[equals + 1].text.as_str(), "=" | ">") {
        return None;
    }
    if equals == start {
        return None;
    }
    let previous = tokens[equals - 1].text.as_str();
    if matches!(previous, "=" | "!") {
        return None;
    }
    if matches!(previous, "<" | ">") {
        if equals < start + 3 || tokens[equals - 2].text != previous {
            return None;
        }
        return Some((equals - 3, true));
    }
    if previous.len() == 1 && "+-*/%&|^".contains(previous) {
        return (equals >= start + 2).then_some((equals - 2, true));
    }
    Some((equals - 1, false))
}

fn access_ending_at(tokens: &[Token], body_start: usize, target: usize) -> Option<FieldAccess> {
    if target < body_start
        || target >= tokens.len()
        || !identifier_token(&tokens[target].text)
        || is_java_keyword(&tokens[target].text)
    {
        return None;
    }
    let mut access = FieldAccess {
        end: target + 1,
        name: tokens[target].text.clone(),
        receiver: String::new(),
        start: target,
        target,
    };
    if target >= body_start + 2 && tokens[target - 1].text == "." {
        let start = qualified_chain_start(tokens, target - 2);
        let receiver = qualified_token_name(&tokens[start..target - 1])?;
        access.receiver = receiver;
        access.start = start;
    }
    Some(access)
}

fn local_declarations(
    callable: &CallableDeclaration,
    ignored: &HashSet<usize>,
    body_start: usize,
    body_end: usize,
) -> (HashSet<usize>, HashSet<String>) {
    let mut declaration_tokens = HashSet::new();
    let mut names = HashSet::new();
    let tokens = &callable.tokens;
    for index in (body_start + 1)..body_end {
        if ignored.contains(&index)
            || !identifier_token(&tokens[index].text)
            || is_java_keyword(&tokens[index].text)
        {
            continue;
        }
        let previous = tokens[index - 1].text.as_str();
        let type_before = is_primitive_type(previous)
            || (identifier_token(previous) && !is_java_keyword(previous))
            || previous == "]"
            || previous == ">";
        if !type_before || index + 1 >= body_end {
            continue;
        }
        let next = tokens[index + 1].text.as_str();
        if !matches!(next, "=" | ";" | "," | ":" | ")" | "[") {
            continue;
        }
        declaration_tokens.insert(index);
        names.insert(tokens[index].text.clone());
        mark_additional_local_declarations(
            tokens,
            index + 1,
            body_end,
            &mut declaration_tokens,
            &mut names,
        );
    }
    (declaration_tokens, names)
}

fn mark_additional_local_declarations(
    tokens: &[Token],
    start: usize,
    end: usize,
    declaration_tokens: &mut HashSet<usize>,
    names: &mut HashSet<String>,
) {
    let (mut paren, mut bracket, mut braces) = (0usize, 0usize, 0usize);
    for (index, token) in tokens.iter().enumerate().take(end).skip(start) {
        match token.text.as_str() {
            "(" => paren += 1,
            ")" => {
                if paren == 0 {
                    return;
                }
                paren -= 1;
            }
            "[" => bracket += 1,
            "]" => bracket = bracket.saturating_sub(1),
            "{" => braces += 1,
            "}" => braces = braces.saturating_sub(1),
            ";" | ":" if paren == 0 && bracket == 0 && braces == 0 => return,
            "," if paren == 0 && bracket == 0 && braces == 0 => {
                for (candidate, cand_tok) in tokens.iter().enumerate().take(end).skip(index + 1) {
                    if identifier_token(&cand_tok.text) && !is_java_keyword(&cand_tok.text) {
                        declaration_tokens.insert(candidate);
                        names.insert(cand_tok.text.clone());
                        break;
                    }
                    if matches!(cand_tok.text.as_str(), ";" | "=") {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
}
