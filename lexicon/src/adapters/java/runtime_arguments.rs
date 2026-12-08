use super::parser_helpers::{identifier_token, is_primitive_type, normalized_tokens};
use super::relationships::{AnalysisState, CallableDeclaration};
use super::runtime_calls::{InvocationEvidence, ReceiverTypes};

const ARGUMENT_INCOMPATIBLE: i32 = -1;
const ARGUMENT_UNKNOWN: i32 = 100;

#[derive(Debug, Clone, Default)]
struct ArgumentEvidence {
    kind: &'static str,
    type_name: String,
}

impl AnalysisState {
    pub(super) fn narrow_argument_candidates(
        &self,
        callable: &CallableDeclaration,
        invocation: &InvocationEvidence,
        receivers: &ReceiverTypes,
        candidates: Vec<usize>,
    ) -> Vec<usize> {
        let Some(arity) = invocation.arity else {
            return candidates;
        };
        if candidates.len() < 2 || invocation.arguments.len() != arity {
            return candidates;
        }
        for &idx in &candidates {
            let candidate = &self.callables[idx];
            if candidate.arity != arity || candidate.parameter_types.len() != arity {
                return candidates;
            }
        }
        let mut evidence = Vec::with_capacity(invocation.arguments.len());
        let mut any_known = false;
        for &arg_bounds in &invocation.arguments {
            let item = self.invocation_argument_evidence(callable, receivers, arg_bounds);
            if !item.kind.is_empty() {
                any_known = true;
            }
            evidence.push(item);
        }
        if !any_known {
            return candidates;
        }

        let mut ranks = Vec::with_capacity(candidates.len());
        let mut viable = Vec::with_capacity(candidates.len());
        for &idx in &candidates {
            let candidate = &self.callables[idx];
            let (cand_ranks, is_viable) = self.argument_ranks(callable, candidate, &evidence);
            ranks.push(cand_ranks);
            viable.push(is_viable);
        }

        let mut result = Vec::with_capacity(candidates.len());
        for (pos, &idx) in candidates.iter().enumerate() {
            if !viable[pos] || dominated_argument_ranks(pos, &ranks, &viable) {
                continue;
            }
            result.push(idx);
        }
        if result.is_empty() {
            candidates
        } else {
            result
        }
    }

    fn invocation_argument_evidence(
        &self,
        callable: &CallableDeclaration,
        receivers: &ReceiverTypes,
        bounds: (usize, usize),
    ) -> ArgumentEvidence {
        let tokens = &callable.tokens[bounds.0..bounds.1];
        let text = normalized_tokens(tokens);
        if tokens.len() == 1 {
            match text.as_str() {
                "null" => {
                    return ArgumentEvidence {
                        kind: "null",
                        type_name: String::new(),
                    };
                }
                "true" | "false" => {
                    return ArgumentEvidence {
                        kind: "typed",
                        type_name: "boolean".to_owned(),
                    };
                }
                _ => {}
            }
            if text.starts_with('"') && text.ends_with('"') && text.len() >= 2 {
                return ArgumentEvidence {
                    kind: "typed",
                    type_name: "String".to_owned(),
                };
            }
            if text.starts_with('\'') && text.ends_with('\'') && text.len() >= 2 {
                return ArgumentEvidence {
                    kind: "typed",
                    type_name: "char".to_owned(),
                };
            }
            if identifier_token(&text) {
                if let Some(type_name) = receivers.declared_type(&text, bounds.0)
                    && !type_name.is_empty()
                    && type_name != "var"
                {
                    return ArgumentEvidence {
                        kind: "typed",
                        type_name: type_name.to_owned(),
                    };
                }
                // Check enclosing class fields if not shadowed by a local/parameter.
                let fields = self.field_candidates_with_ancestors(&callable.owner_id, &text, false);
                if fields.len() == 1
                    && !fields[0].declared_type.is_empty()
                    && fields[0].declared_type != "var"
                {
                    return ArgumentEvidence {
                        kind: "typed",
                        type_name: fields[0].declared_type.clone(),
                    };
                }
            }
        }
        if is_integral_literal(&text) {
            let type_name = if text.ends_with(['l', 'L']) {
                "long"
            } else {
                "int"
            };
            return ArgumentEvidence {
                kind: "typed",
                type_name: type_name.to_owned(),
            };
        }
        if is_floating_literal(&text) {
            let type_name = if text.ends_with(['f', 'F']) {
                "float"
            } else {
                "double"
            };
            return ArgumentEvidence {
                kind: "typed",
                type_name: type_name.to_owned(),
            };
        }
        ArgumentEvidence::default()
    }

    fn argument_ranks(
        &self,
        callable: &CallableDeclaration,
        candidate: &CallableDeclaration,
        evidence: &[ArgumentEvidence],
    ) -> (Vec<i32>, bool) {
        let mut ranks = Vec::with_capacity(evidence.len());
        for (idx, item) in evidence.iter().enumerate() {
            let rank = self.argument_conversion_rank(
                callable,
                candidate,
                item,
                &candidate.parameter_types[idx],
            );
            ranks.push(rank);
            if rank == ARGUMENT_INCOMPATIBLE {
                return (ranks, false);
            }
        }
        (ranks, true)
    }

    fn argument_conversion_rank(
        &self,
        callable: &CallableDeclaration,
        candidate: &CallableDeclaration,
        evidence: &ArgumentEvidence,
        parameter_type: &str,
    ) -> i32 {
        if evidence.kind.is_empty() || parameter_type.contains("...") {
            return ARGUMENT_UNKNOWN;
        }
        let parameter_primitive = is_primitive_type(parameter_type) && parameter_type != "var";
        if evidence.kind == "null" {
            return if parameter_primitive {
                ARGUMENT_INCOMPATIBLE
            } else {
                0
            };
        }
        if is_primitive_type(&evidence.type_name) {
            if !parameter_primitive
                && !unsafe_argument_type(parameter_type)
                && self
                    .resolve_type_declarations(
                        parameter_type,
                        &candidate.owner_qualified_name,
                        &candidate.context,
                    )
                    .len()
                    == 1
            {
                return ARGUMENT_INCOMPATIBLE;
            }
            return primitive_argument_rank(&evidence.type_name, parameter_type);
        }
        if parameter_primitive {
            return self.reference_to_primitive_rank(callable, &evidence.type_name, parameter_type);
        }
        if self.same_declared_argument_type(
            callable,
            candidate,
            &evidence.type_name,
            parameter_type,
        ) {
            return 0;
        }
        self.reference_argument_rank(callable, candidate, &evidence.type_name, parameter_type)
    }

    fn reference_to_primitive_rank(
        &self,
        callable: &CallableDeclaration,
        source: &str,
        target: &str,
    ) -> i32 {
        let source_types = self.resolve_type_declarations(
            source,
            &callable.owner_qualified_name,
            &callable.context,
        );
        if source_types.len() == 1 {
            return ARGUMENT_INCOMPATIBLE;
        }
        if source_types.len() > 1 {
            return ARGUMENT_UNKNOWN;
        }
        let source_name = java_lang_type(source);
        if source_name.is_empty() {
            return ARGUMENT_UNKNOWN;
        }
        let unboxed = unboxed_type(source_name);
        if unboxed.is_empty() {
            return ARGUMENT_INCOMPATIBLE;
        }
        let rank = primitive_argument_rank(unboxed, target);
        if (0..ARGUMENT_UNKNOWN).contains(&rank) {
            rank + 20
        } else {
            rank
        }
    }

    fn same_declared_argument_type(
        &self,
        callable: &CallableDeclaration,
        candidate: &CallableDeclaration,
        source: &str,
        target: &str,
    ) -> bool {
        if unsafe_argument_type(source) || unsafe_argument_type(target) {
            return false;
        }
        let source_types = self.resolve_type_declarations(
            source,
            &callable.owner_qualified_name,
            &callable.context,
        );
        let target_types = self.resolve_type_declarations(
            target,
            &candidate.owner_qualified_name,
            &candidate.context,
        );
        if source_types.len() == 1 && target_types.len() == 1 {
            return source_types[0].id == target_types[0].id;
        }
        if !source_types.is_empty() || !target_types.is_empty() {
            return false;
        }
        let src_lang = java_lang_type(source);
        !src_lang.is_empty() && src_lang == java_lang_type(target)
    }

    fn reference_argument_rank(
        &self,
        callable: &CallableDeclaration,
        candidate: &CallableDeclaration,
        source: &str,
        target: &str,
    ) -> i32 {
        if unsafe_argument_type(source) || unsafe_argument_type(target) {
            return ARGUMENT_UNKNOWN;
        }
        let source_types = self.resolve_type_declarations(
            source,
            &callable.owner_qualified_name,
            &callable.context,
        );
        let target_types = self.resolve_type_declarations(
            target,
            &candidate.owner_qualified_name,
            &candidate.context,
        );
        if source_types.len() == 1 && target_types.len() == 1 {
            return 10;
        }
        let source_known = source_types.len() == 1
            || (source_types.is_empty() && !java_lang_type(source).is_empty());
        let target_known = target_types.len() == 1
            || (target_types.is_empty() && !java_lang_type(target).is_empty());
        if source_known && target_known {
            return 10;
        }
        if !source_types.is_empty() || !target_types.is_empty() {
            return ARGUMENT_UNKNOWN;
        }
        let source_name = java_lang_type(source);
        let target_name = java_lang_type(target);
        if source_name.is_empty() || target_name.is_empty() {
            return ARGUMENT_UNKNOWN;
        }
        if target_name == "Object" {
            return 1;
        }
        if is_numeric_wrapper(source_name) && target_name == "Number" {
            return 1;
        }
        ARGUMENT_INCOMPATIBLE
    }
}

fn primitive_argument_rank(source: &str, target: &str) -> i32 {
    if source == target {
        return 0;
    }
    let target_name = java_lang_type(target);
    if !target_name.is_empty() {
        if target_name == boxed_type(source) {
            return 20;
        }
        if is_numeric_primitive(source) && target_name == "Number" {
            return 21;
        }
        if target_name == "Object" {
            return 22;
        }
        return ARGUMENT_INCOMPATIBLE;
    }
    if !is_primitive_type(target) {
        return ARGUMENT_UNKNOWN;
    }
    if source == "boolean" || target == "boolean" {
        return ARGUMENT_INCOMPATIBLE;
    }
    let Some(src_ord) = primitive_order(source) else {
        return ARGUMENT_INCOMPATIBLE;
    };
    let Some(tgt_ord) = primitive_order(target) else {
        return ARGUMENT_INCOMPATIBLE;
    };
    if target == "char" || tgt_ord <= src_ord || (source == "char" && target == "short") {
        return ARGUMENT_INCOMPATIBLE;
    }
    tgt_ord - src_ord
}

fn dominated_argument_ranks(index: usize, ranks: &[Vec<i32>], viable: &[bool]) -> bool {
    if ranks[index].contains(&ARGUMENT_UNKNOWN) {
        return false;
    }
    for (other, other_ranks) in ranks.iter().enumerate() {
        if other == index || !viable[other] || other_ranks.contains(&ARGUMENT_UNKNOWN) {
            continue;
        }
        let mut better = true;
        let mut strict = false;
        for (&other_rank, &my_rank) in other_ranks.iter().zip(ranks[index].iter()) {
            if other_rank > my_rank {
                better = false;
                break;
            }
            if other_rank < my_rank {
                strict = true;
            }
        }
        if better && strict {
            return true;
        }
    }
    false
}

fn unsafe_argument_type(type_name: &str) -> bool {
    type_name.is_empty() || type_name.contains(['<', '>', '?', '[', ']', '&'])
}

fn primitive_order(name: &str) -> Option<i32> {
    match name {
        "byte" => Some(0),
        "short" | "char" => Some(1),
        "int" => Some(2),
        "long" => Some(3),
        "float" => Some(4),
        "double" => Some(5),
        _ => None,
    }
}

fn java_lang_type(type_name: &str) -> &str {
    let name = type_name.strip_prefix("java.lang.").unwrap_or(type_name);
    match name {
        "Boolean" | "Byte" | "Character" | "Double" | "Float" | "Integer" | "Long" | "Number"
        | "Object" | "Short" | "String" => name,
        _ => "",
    }
}

fn boxed_type(primitive: &str) -> &'static str {
    match primitive {
        "boolean" => "Boolean",
        "byte" => "Byte",
        "char" => "Character",
        "double" => "Double",
        "float" => "Float",
        "int" => "Integer",
        "long" => "Long",
        "short" => "Short",
        _ => "",
    }
}

fn unboxed_type(reference: &str) -> &'static str {
    match reference {
        "Boolean" => "boolean",
        "Byte" => "byte",
        "Character" => "char",
        "Double" => "double",
        "Float" => "float",
        "Integer" => "int",
        "Long" => "long",
        "Short" => "short",
        _ => "",
    }
}

fn is_numeric_primitive(type_name: &str) -> bool {
    !type_name.is_empty()
        && type_name != "boolean"
        && type_name != "char"
        && type_name != "var"
        && is_primitive_type(type_name)
}

fn is_numeric_wrapper(type_name: &str) -> bool {
    matches!(
        type_name,
        "Byte" | "Double" | "Float" | "Integer" | "Long" | "Short"
    )
}

fn is_integral_literal(text: &str) -> bool {
    let s = text.strip_prefix(['+', '-']).unwrap_or(text);
    let s = s.strip_suffix(['l', 'L']).unwrap_or(s);
    if s.is_empty() {
        return false;
    }
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return valid_digits(hex, |c| c.is_ascii_hexdigit());
    }
    if let Some(bin) = s.strip_prefix("0b").or_else(|| s.strip_prefix("0B")) {
        return valid_digits(bin, |c| c == '0' || c == '1');
    }
    valid_digits(s, |c| c.is_ascii_digit())
}

fn is_floating_literal(text: &str) -> bool {
    let s = text.strip_prefix(['+', '-']).unwrap_or(text);
    let s = s.strip_suffix(['f', 'F', 'd', 'D']).unwrap_or(s);
    if s.is_empty() {
        return false;
    }
    let (mantissa, exponent) = match s.find(['e', 'E']) {
        Some(idx) => (&s[..idx], Some(&s[idx + 1..])),
        None => (s, None),
    };
    if let Some(exp) = exponent {
        let exp_digits = exp.strip_prefix(['+', '-']).unwrap_or(exp);
        if !valid_digits(exp_digits, |c| c.is_ascii_digit()) {
            return false;
        }
    }
    match mantissa.find('.') {
        Some(dot) => {
            let int_part = &mantissa[..dot];
            let frac_part = &mantissa[dot + 1..];
            if frac_part.contains('.') || (int_part.is_empty() && frac_part.is_empty()) {
                return false;
            }
            (int_part.is_empty() || valid_digits(int_part, |c| c.is_ascii_digit()))
                && (frac_part.is_empty() || valid_digits(frac_part, |c| c.is_ascii_digit()))
        }
        None => valid_digits(mantissa, |c| c.is_ascii_digit()),
    }
}

fn valid_digits(s: &str, pred: impl Fn(char) -> bool) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !pred(first) {
        return false;
    }
    let mut prev_underscore = false;
    for ch in chars {
        if ch == '_' {
            if prev_underscore {
                return false;
            }
            prev_underscore = true;
        } else if pred(ch) {
            prev_underscore = false;
        } else {
            return false;
        }
    }
    !prev_underscore
}
