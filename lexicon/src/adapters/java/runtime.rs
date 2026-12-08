use std::collections::{HashSet, VecDeque};

use serde_json::json;

use super::facts::object_attributes;
use super::lexer::Token;
use super::parser_helpers::{
    find_type_body, identifier_token, matching_open_token, matching_token, qualified_chain_start,
};
use super::relationships::{
    AnalysisState, CallableDeclaration, CallableIndexKey, CallableLookupKey, FieldDeclaration,
};

impl AnalysisState {
    pub(super) fn resolve_runtime_semantics(&mut self) {
        self.callables.sort_by(|a, b| a.id.cmp(&b.id));
        self.index_direct_parents();
        self.index_callables();
        self.emit_overrides();
        let callable_count = self.callables.len();
        for index in 0..callable_count {
            if self.callables[index].body_range.is_none() {
                continue;
            }
            let ignored = ignored_runtime_tokens(&self.callables[index]);
            self.emit_calls_for(index, &ignored);
            self.emit_method_references_for(index, &ignored);
            self.emit_dataflow_for(index, &ignored);
        }
    }

    pub(super) fn index_callables(&mut self) {
        self.callables_by_owner_kind_name.clear();
        self.callables_by_owner_name_signature.clear();
        for (index, decl) in self.callables.iter().enumerate() {
            let override_key = CallableIndexKey {
                owner_id: decl.owner_id.clone(),
                name: decl.name.clone(),
                signature: decl.signature.clone(),
            };
            self.callables_by_owner_name_signature
                .entry(override_key)
                .or_default()
                .push(index);
            let lookup_name = if decl.constructor {
                String::new()
            } else {
                decl.name.clone()
            };
            let lookup_key = CallableLookupKey {
                owner_id: decl.owner_id.clone(),
                constructor: decl.constructor,
                name: lookup_name,
            };
            self.callables_by_owner_kind_name
                .entry(lookup_key)
                .or_default()
                .push(index);
        }
    }

    pub(super) fn index_direct_parents(&mut self) {
        self.parent_ids.clear();
        self.superclass_ids.clear();
        let mut parent_pairs: Vec<(String, String, bool)> = Vec::new();
        for edge in self.facts.edges() {
            if edge.relation == "extends" || edge.relation == "implements" {
                parent_pairs.push((
                    edge.source.clone(),
                    edge.target.clone(),
                    edge.relation == "extends",
                ));
            }
        }
        for (source, target, is_extends) in parent_pairs {
            let entry = self.parent_ids.entry(source.clone()).or_default();
            if !entry.iter().any(|existing| existing == &target) {
                entry.push(target.clone());
            }
            if is_extends {
                let sc = self.superclass_ids.entry(source).or_default();
                if !sc.iter().any(|existing| existing == &target) {
                    sc.push(target);
                }
            }
        }
        for values in self.parent_ids.values_mut() {
            values.sort();
        }
        for values in self.superclass_ids.values_mut() {
            values.sort();
        }
    }

    pub(super) fn direct_parents(&self, owner_id: &str) -> &[String] {
        self.parent_ids.get(owner_id).map_or(&[], Vec::as_slice)
    }

    pub(super) fn direct_superclasses(&self, owner_id: &str) -> &[String] {
        self.superclass_ids.get(owner_id).map_or(&[], Vec::as_slice)
    }

    /// Breadth-first traversal of all ancestor types (excluding `owner_id`).
    pub(super) fn ancestor_types(&self, owner_id: &str) -> Vec<String> {
        let mut visited = HashSet::new();
        visited.insert(owner_id.to_owned());
        let mut queue = VecDeque::new();
        let mut ancestors = Vec::new();
        for parent in self.direct_parents(owner_id) {
            if visited.insert(parent.clone()) {
                queue.push_back(parent.clone());
            }
        }
        while let Some(current) = queue.pop_front() {
            ancestors.push(current.clone());
            for parent in self.direct_parents(&current) {
                if visited.insert(parent.clone()) {
                    queue.push_back(parent.clone());
                }
            }
        }
        ancestors
    }

    pub(super) fn interface_type(&self, id: &str) -> bool {
        matches!(
            self.type_kinds_by_id.get(id).copied(),
            Some("interface" | "annotation")
        )
    }

    pub(super) fn override_candidates(
        &self,
        owner_id: &str,
        name: &str,
        signature: &str,
    ) -> Vec<usize> {
        self.callables_by_owner_name_signature
            .get(&CallableIndexKey {
                owner_id: owner_id.to_owned(),
                name: name.to_owned(),
                signature: signature.to_owned(),
            })
            .cloned()
            .unwrap_or_default()
    }

    fn emit_overrides(&mut self) {
        let mut edges_to_add = Vec::new();
        for method in &self.callables {
            if method.constructor
                || has_modifier(&method.modifiers, "static")
                || has_modifier(&method.modifiers, "private")
            {
                continue;
            }
            let mut visited_parents = HashSet::new();
            let mut queue = VecDeque::new();
            for direct in self.direct_parents(&method.owner_id) {
                if visited_parents.insert(direct.clone()) {
                    queue.push_back((direct.clone(), true));
                }
            }
            while let Some((parent_id, is_direct)) = queue.pop_front() {
                let mut matched_here = false;
                for target_idx in
                    self.override_candidates(&parent_id, &method.name, &method.signature)
                {
                    let target = &self.callables[target_idx];
                    if !self.override_signatures_match(method, target, &parent_id) {
                        continue;
                    }
                    matched_here = true;
                    let mut attrs = vec![(
                        "declared_signature",
                        json!(format!("{}({})", method.name, method.signature)),
                    )];
                    if is_direct {
                        attrs.push(("direct_parent", json!(parent_id)));
                    } else {
                        attrs.push(("ancestor_parent", json!(parent_id)));
                    }
                    edges_to_add.push((
                        method.id.clone(),
                        target.id.clone(),
                        method.path.clone(),
                        object_attributes(attrs),
                    ));
                }
                if !matched_here {
                    for next_parent in self.direct_parents(&parent_id) {
                        if visited_parents.insert(next_parent.clone()) {
                            queue.push_back((next_parent.clone(), false));
                        }
                    }
                }
            }
        }
        for (source, target, path, attrs) in edges_to_add {
            self.facts.add_edge(
                &source,
                &target,
                "overrides",
                Some(&path),
                None,
                Some(attrs),
            );
        }
    }

    fn override_signatures_match(
        &self,
        method: &CallableDeclaration,
        target: &CallableDeclaration,
        parent_id: &str,
    ) -> bool {
        if target.constructor
            || target.owner_id != parent_id
            || target.name != method.name
            || target.signature != method.signature
        {
            return false;
        }
        if has_modifier(&target.modifiers, "static")
            || has_modifier(&target.modifiers, "private")
            || has_modifier(&target.modifiers, "final")
        {
            return false;
        }
        if has_modifier(&target.modifiers, "public")
            || has_modifier(&target.modifiers, "protected")
            || self.interface_type(&target.owner_id)
        {
            return true;
        }
        method.context.package_name == target.context.package_name
    }

    pub(super) fn callable_candidates(
        &self,
        owner_id: &str,
        name: &str,
        arity: usize,
        constructor: bool,
        static_only: bool,
    ) -> Vec<usize> {
        let lookup_name = if constructor { "" } else { name };
        let key = CallableLookupKey {
            owner_id: owner_id.to_owned(),
            constructor,
            name: lookup_name.to_owned(),
        };
        let Some(indices) = self.callables_by_owner_kind_name.get(&key) else {
            return Vec::new();
        };
        let mut seen = HashSet::new();
        let mut result = Vec::new();
        for &idx in indices {
            let decl = &self.callables[idx];
            if !seen.insert(decl.id.as_str()) {
                continue;
            }
            if static_only && !has_modifier(&decl.modifiers, "static") {
                continue;
            }
            if !callable_accepts_arity(decl, arity) {
                continue;
            }
            result.push(idx);
        }
        result.sort_by(|&a, &b| self.callables[a].id.cmp(&self.callables[b].id));
        result
    }

    pub(super) fn instance_callable_candidates(
        &self,
        owner_id: &str,
        name: &str,
        arity: usize,
    ) -> Vec<usize> {
        self.callable_candidates(owner_id, name, arity, false, false)
            .into_iter()
            .filter(|&idx| !has_modifier(&self.callables[idx].modifiers, "static"))
            .collect()
    }

    /// Searches `owner_id` first, then walks ancestor superclasses/interfaces.
    /// Inherited methods with the same signature as an already-seen subclass method
    /// are shadowed, while additional overloads from ancestors remain visible.
    pub(super) fn callable_candidates_with_ancestors(
        &self,
        owner_id: &str,
        name: &str,
        arity: usize,
        instance_only: bool,
        static_only: bool,
    ) -> Vec<usize> {
        let mut result = if instance_only {
            self.instance_callable_candidates(owner_id, name, arity)
        } else {
            self.callable_candidates(owner_id, name, arity, false, static_only)
        };
        let mut seen_signatures: HashSet<String> = result
            .iter()
            .map(|&idx| self.callables[idx].signature.clone())
            .collect();
        let mut seen_ids: HashSet<String> = result
            .iter()
            .map(|&idx| self.callables[idx].id.clone())
            .collect();

        for ancestor in self.ancestor_types(owner_id) {
            let ancestor_candidates = if instance_only {
                self.instance_callable_candidates(&ancestor, name, arity)
            } else {
                self.callable_candidates(&ancestor, name, arity, false, static_only)
            };
            for idx in ancestor_candidates {
                let decl = &self.callables[idx];
                if has_modifier(&decl.modifiers, "private") {
                    continue;
                }
                if seen_signatures.contains(&decl.signature) || !seen_ids.insert(decl.id.clone()) {
                    continue;
                }
                seen_signatures.insert(decl.signature.clone());
                result.push(idx);
            }
        }
        result.sort_by(|&a, &b| self.callables[a].id.cmp(&self.callables[b].id));
        result
    }

    pub(super) fn field_candidates(
        &self,
        owner_id: &str,
        name: &str,
        static_only: bool,
    ) -> Vec<FieldDeclaration> {
        let Some(by_name) = self.fields.get(owner_id) else {
            return Vec::new();
        };
        let Some(list) = by_name.get(name) else {
            return Vec::new();
        };
        let mut seen = HashSet::new();
        let mut result = Vec::new();
        for decl in list {
            if !seen.insert(decl.id.as_str()) {
                continue;
            }
            if static_only && !has_modifier(&decl.modifiers, "static") {
                continue;
            }
            result.push(decl.clone());
        }
        result.sort_by(|a, b| a.id.cmp(&b.id));
        result
    }

    pub(super) fn field_candidates_with_ancestors(
        &self,
        owner_id: &str,
        name: &str,
        static_only: bool,
    ) -> Vec<FieldDeclaration> {
        let direct = self.field_candidates(owner_id, name, static_only);
        if !direct.is_empty() {
            return direct;
        }
        for ancestor in self.ancestor_types(owner_id) {
            let inherited: Vec<FieldDeclaration> = self
                .field_candidates(&ancestor, name, static_only)
                .into_iter()
                .filter(|field| !has_modifier(&field.modifiers, "private"))
                .collect();
            if !inherited.is_empty() {
                return inherited;
            }
        }
        Vec::new()
    }
}

pub(super) fn has_modifier(modifiers: &[String], wanted: &str) -> bool {
    modifiers.iter().any(|m| m == wanted)
}

pub(super) fn callable_accepts_arity(declaration: &CallableDeclaration, arity: usize) -> bool {
    if declaration.arity == arity {
        return true;
    }
    if declaration.arity == 0 || declaration.parameter_types.is_empty() {
        return false;
    }
    declaration
        .parameter_types
        .last()
        .is_some_and(|last| last.contains("...") && arity >= declaration.arity - 1)
}

pub(super) fn ignored_runtime_tokens(callable: &CallableDeclaration) -> HashSet<usize> {
    let mut ignored = HashSet::new();
    let Some((body_start, body_end)) = callable.body_range else {
        return ignored;
    };
    let tokens = &callable.tokens;
    let mut index = body_start;
    while index < body_end {
        if local_type_keyword(tokens, index)
            && let Some(open) = find_type_body(tokens, index + 1, body_end)
            && let Some(close) = matching_token(tokens, open, body_end, "{", "}")
        {
            mark_ignored(&mut ignored, index, close + 1);
            index = close + 1;
            continue;
        }
        if tokens[index].text == "{"
            && anonymous_class_body(tokens, body_start, index)
            && let Some(close) = matching_token(tokens, index, body_end, "{", "}")
        {
            mark_ignored(&mut ignored, index, close + 1);
            index = close + 1;
            continue;
        }
        if index + 1 < body_end && tokens[index].text == "-" && tokens[index + 1].text == ">" {
            let end = lambda_body_end(tokens, index + 2, body_end);
            mark_ignored(&mut ignored, index + 2, end);
            if end > index + 2 {
                index = end;
                continue;
            }
        }
        index += 1;
    }
    ignored
}

fn local_type_keyword(tokens: &[Token], index: usize) -> bool {
    let Some(token) = tokens.get(index) else {
        return false;
    };
    if index > 0 && tokens[index - 1].text == "." {
        return false;
    }
    matches!(
        token.text.as_str(),
        "class" | "interface" | "enum" | "record"
    ) || (token.text == "@"
        && tokens
            .get(index + 1)
            .is_some_and(|next| next.text == "interface"))
}

fn anonymous_class_body(tokens: &[Token], body_start: usize, brace: usize) -> bool {
    if brace <= body_start || tokens[brace - 1].text != ")" {
        return false;
    }
    let Some(open) = matching_open_token(tokens, brace - 1, body_start, "(", ")") else {
        return false;
    };
    if open <= body_start || !identifier_token(&tokens[open - 1].text) {
        return false;
    }
    let start = qualified_chain_start(tokens, open - 1);
    start > body_start && tokens[start - 1].text == "new"
}

fn lambda_body_end(tokens: &[Token], start: usize, end: usize) -> usize {
    if start < end
        && tokens[start].text == "{"
        && let Some(close) = matching_token(tokens, start, end, "{", "}")
    {
        return close + 1;
    }
    let (mut paren, mut bracket, mut braces) = (0usize, 0usize, 0usize);
    for (index, token) in tokens.iter().enumerate().take(end).skip(start) {
        match token.text.as_str() {
            "(" => paren += 1,
            ")" => {
                if paren == 0 && bracket == 0 && braces == 0 {
                    return index;
                }
                paren = paren.saturating_sub(1);
            }
            "[" => bracket += 1,
            "]" => bracket = bracket.saturating_sub(1),
            "{" => braces += 1,
            "}" => braces = braces.saturating_sub(1),
            "," | ";" if paren == 0 && bracket == 0 && braces == 0 => return index,
            _ => {}
        }
    }
    end
}

fn mark_ignored(ignored: &mut HashSet<usize>, start: usize, end: usize) {
    for index in start..end {
        ignored.insert(index);
    }
}
