use std::collections::BTreeSet;

use crate::SourceSpan;

use super::lexer::{Token, is_identifier_part, is_identifier_start};

pub(super) const JAVA_MODIFIERS: &[&str] = &[
    "abstract",
    "default",
    "final",
    "native",
    "private",
    "protected",
    "public",
    "sealed",
    "static",
    "strictfp",
    "synchronized",
    "transient",
    "volatile",
];

pub(super) const JAVA_KEYWORDS: &[&str] = &[
    "abstract",
    "assert",
    "boolean",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "false",
    "final",
    "finally",
    "float",
    "for",
    "goto",
    "if",
    "implements",
    "import",
    "instanceof",
    "int",
    "interface",
    "long",
    "native",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "record",
    "return",
    "sealed",
    "short",
    "static",
    "strictfp",
    "super",
    "switch",
    "synchronized",
    "this",
    "throw",
    "throws",
    "transient",
    "true",
    "try",
    "var",
    "void",
    "volatile",
    "while",
];

pub(super) const PRIMITIVE_TYPES: &[&str] = &[
    "boolean", "byte", "char", "double", "float", "int", "long", "short", "var",
];

pub(super) fn is_java_modifier(text: &str) -> bool {
    JAVA_MODIFIERS.contains(&text)
}

pub(super) fn is_java_keyword(text: &str) -> bool {
    JAVA_KEYWORDS.contains(&text)
}

pub(super) fn is_primitive_type(text: &str) -> bool {
    PRIMITIVE_TYPES.contains(&text)
}

#[derive(Debug, Clone)]
pub(super) struct ParameterDeclaration {
    pub(super) end: usize,
    pub(super) name: String,
    pub(super) receiver_type: String,
    pub(super) start: usize,
    pub(super) type_name: String,
    pub(super) varargs: bool,
}

#[derive(Debug, Clone)]
pub(super) struct HeaderClause {
    pub(super) end: usize,
    pub(super) keyword: &'static str,
    pub(super) start: usize,
}

#[derive(Debug, Clone)]
pub(super) struct AnnotationReference {
    pub(super) end: usize,
    pub(super) expression: String,
    pub(super) name: String,
    pub(super) start: usize,
}

pub(super) fn skip_prefix(tokens: &[Token], start: usize, end: usize) -> usize {
    let mut index = start;
    while index < end {
        if tokens[index].text == "@" && index + 1 < end && tokens[index + 1].text != "interface" {
            index += 2;
            while index + 1 < end
                && tokens[index].text == "."
                && identifier_token(&tokens[index + 1].text)
            {
                index += 2;
            }
            if index < end && tokens[index].text == "(" {
                let Some(close) = matching_token(tokens, index, end, "(", ")") else {
                    return index;
                };
                index = close + 1;
            }
            continue;
        }
        if is_java_modifier(&tokens[index].text) {
            index += 1;
            continue;
        }
        if index + 2 < end
            && tokens[index].text == "non"
            && tokens[index + 1].text == "-"
            && tokens[index + 2].text == "sealed"
        {
            index += 3;
            continue;
        }
        break;
    }
    index
}

pub(super) fn modifier_list(tokens: &[Token], start: usize, end: usize) -> Vec<String> {
    let mut values = BTreeSet::new();
    for index in start..end {
        if is_java_modifier(&tokens[index].text) {
            values.insert(tokens[index].text.clone());
        }
        if index + 2 < end
            && tokens[index].text == "non"
            && tokens[index + 1].text == "-"
            && tokens[index + 2].text == "sealed"
        {
            values.insert("non-sealed".to_owned());
        }
    }
    values.into_iter().collect()
}

pub(super) fn type_keyword_at(
    tokens: &[Token],
    index: usize,
) -> Option<(&'static str, &'static str)> {
    let token = tokens.get(index)?;
    match token.text.as_str() {
        "class" => Some(("class", "class")),
        "interface" => Some(("interface", "interface")),
        "enum" => Some(("enum", "enum")),
        "record" => Some(("record", "record")),
        "@" if tokens
            .get(index + 1)
            .is_some_and(|next| next.text == "interface") =>
        {
            Some(("annotation", "annotation"))
        }
        _ => None,
    }
}

pub(super) fn variable_name(tokens: &[Token], start: usize, end: usize) -> Option<usize> {
    let mut limit = end;
    let (mut paren, mut bracket, mut braces, mut angle) = (0usize, 0usize, 0usize, 0usize);
    for (index, token) in tokens.iter().enumerate().take(end).skip(start) {
        match token.text.as_str() {
            "(" => paren += 1,
            ")" => paren = paren.saturating_sub(1),
            "[" => bracket += 1,
            "]" => bracket = bracket.saturating_sub(1),
            "{" => braces += 1,
            "}" => braces = braces.saturating_sub(1),
            "<" => angle += 1,
            ">" => angle = angle.saturating_sub(1),
            "=" if paren == 0 && bracket == 0 && braces == 0 && angle == 0 => {
                limit = index;
                break;
            }
            _ => {}
        }
    }
    if limit > start && tokens[limit - 1].text == "this" {
        return Some(limit - 1);
    }
    (start..limit)
        .rev()
        .find(|&index| identifier_token(&tokens[index].text))
}

pub(super) fn split_top_level(
    tokens: &[Token],
    start: usize,
    end: usize,
    separator: &str,
) -> Vec<(usize, usize)> {
    if start >= end {
        return Vec::new();
    }
    let mut result = Vec::new();
    let mut segment_start = start;
    let (mut paren, mut bracket, mut braces, mut angle) = (0usize, 0usize, 0usize, 0usize);
    for (index, token) in tokens.iter().enumerate().take(end).skip(start) {
        match token.text.as_str() {
            "(" => paren += 1,
            ")" => paren = paren.saturating_sub(1),
            "[" => bracket += 1,
            "]" => bracket = bracket.saturating_sub(1),
            "{" => braces += 1,
            "}" => braces = braces.saturating_sub(1),
            "<" => angle += 1,
            ">" => angle = angle.saturating_sub(1),
            text if text == separator
                && paren == 0
                && bracket == 0
                && braces == 0
                && angle == 0 =>
            {
                result.push((segment_start, index));
                segment_start = index + 1;
            }
            _ => {}
        }
    }
    if segment_start < end {
        result.push((segment_start, end));
    }
    result
}

pub(super) fn parse_parameters(
    tokens: &[Token],
    start: usize,
    end: usize,
) -> Option<Vec<ParameterDeclaration>> {
    if start >= end {
        return Some(Vec::new());
    }
    let segments = split_top_level(tokens, start, end, ",");
    let mut result = Vec::with_capacity(segments.len());
    for (seg_start, seg_end) in segments {
        let core = skip_prefix(tokens, seg_start, seg_end);
        let name_index = variable_name(tokens, core, seg_end)?;
        if name_index == core {
            return None;
        }
        let mut type_name = String::new();
        for (index, token) in tokens.iter().enumerate().take(seg_end).skip(core) {
            if index != name_index {
                type_name.push_str(&token.text);
            }
        }
        if type_name.is_empty() {
            return None;
        }
        result.push(ParameterDeclaration {
            end: seg_end,
            name: tokens[name_index].text.clone(),
            receiver_type: receiver_declared_type(tokens, core, name_index),
            start: seg_start,
            type_name,
            varargs: contains_token(tokens, core, name_index, "..."),
        });
    }
    Some(result)
}

pub(super) fn receiver_declared_type(tokens: &[Token], start: usize, end: usize) -> String {
    match receiver_type_prefix(tokens, start, end) {
        Some((type_name, next)) if next == end => type_name,
        _ => String::new(),
    }
}

pub(super) fn receiver_type_prefix(
    tokens: &[Token],
    start: usize,
    end: usize,
) -> Option<(String, usize)> {
    if start >= end || !identifier_token(&tokens[start].text) {
        return None;
    }
    let first = tokens[start].text.as_str();
    if is_java_keyword(first) && !is_primitive_type(first) {
        return None;
    }
    let mut type_name = first.to_owned();
    let mut index = start + 1;
    loop {
        if index < end && tokens[index].text == "<" {
            let close = matching_token(tokens, index, end, "<", ">")?;
            index = close + 1;
        }
        if index + 1 >= end
            || tokens[index].text != "."
            || !identifier_token(&tokens[index + 1].text)
        {
            break;
        }
        type_name.push('.');
        type_name.push_str(&tokens[index + 1].text);
        index += 2;
    }
    Some((type_name, index))
}

pub(super) fn callable_parameters(
    tokens: &[Token],
    start: usize,
    end: usize,
) -> Option<(usize, usize)> {
    let mut best = None;
    let mut index = start;
    while index < end {
        if tokens[index].text == "=" {
            break;
        }
        if tokens[index].text == "("
            && index > start
            && identifier_token(&tokens[index - 1].text)
            && let Some(close) = matching_token(tokens, index, end, "(", ")")
        {
            best = Some((index, close));
            index = close + 1;
            continue;
        }
        index += 1;
    }
    best
}

pub(super) fn find_member_delimiter(
    tokens: &[Token],
    start: usize,
    end: usize,
) -> Option<(usize, &'static str)> {
    let (mut paren, mut bracket) = (0usize, 0usize);
    let mut has_equals = false;
    let mut index = start;
    while index < end {
        match tokens[index].text.as_str() {
            "(" => paren += 1,
            ")" => paren = paren.saturating_sub(1),
            "[" => bracket += 1,
            "]" => bracket = bracket.saturating_sub(1),
            "=" if paren == 0 && bracket == 0 => has_equals = true,
            "{" if paren == 0 && bracket == 0 => {
                if has_equals {
                    if let Some(close) = matching_token(tokens, index, end, "{", "}") {
                        index = close + 1;
                        continue;
                    }
                    return Some((index, "{"));
                }
                return Some((index, "{"));
            }
            ";" if paren == 0 && bracket == 0 => return Some((index, ";")),
            _ => {}
        }
        index += 1;
    }
    None
}

pub(super) fn find_type_body(tokens: &[Token], start: usize, end: usize) -> Option<usize> {
    let (mut paren, mut bracket) = (0usize, 0usize);
    for (index, token) in tokens.iter().enumerate().take(end).skip(start) {
        match token.text.as_str() {
            "(" => paren += 1,
            ")" => paren = paren.saturating_sub(1),
            "[" => bracket += 1,
            "]" => bracket = bracket.saturating_sub(1),
            "{" if paren == 0 && bracket == 0 => return Some(index),
            ";" if paren == 0 && bracket == 0 => return None,
            _ => {}
        }
    }
    None
}

pub(super) fn enum_member_start(tokens: &[Token], start: usize, end: usize) -> usize {
    let (mut paren, mut bracket, mut braces) = (0usize, 0usize, 0usize);
    for (index, token) in tokens.iter().enumerate().take(end).skip(start) {
        match token.text.as_str() {
            "(" => paren += 1,
            ")" => paren = paren.saturating_sub(1),
            "[" => bracket += 1,
            "]" => bracket = bracket.saturating_sub(1),
            "{" => braces += 1,
            "}" => braces = braces.saturating_sub(1),
            ";" if paren == 0 && bracket == 0 && braces == 0 => return index + 1,
            _ => {}
        }
    }
    end
}

pub(super) fn next_top_level_terminator(tokens: &[Token], start: usize, end: usize) -> usize {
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
                    return index + 1;
                }
                braces -= 1;
            }
            ";" if paren == 0 && bracket == 0 && braces == 0 => return index + 1,
            _ => {}
        }
    }
    end
}

pub(super) fn matching_token(
    tokens: &[Token],
    open: usize,
    end: usize,
    left: &str,
    right: &str,
) -> Option<usize> {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().take(end).skip(open) {
        if token.text == left {
            depth += 1;
        } else if token.text == right {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

pub(super) fn matching_open_token(
    tokens: &[Token],
    close: usize,
    start: usize,
    left: &str,
    right: &str,
) -> Option<usize> {
    let mut depth = 0usize;
    for index in (start..=close).rev() {
        if tokens[index].text == right {
            depth += 1;
        } else if tokens[index].text == left {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

pub(super) fn qualified_token_name(tokens: &[Token]) -> Option<String> {
    if tokens.is_empty() || tokens.len().is_multiple_of(2) {
        return None;
    }
    let mut out = String::new();
    for (index, token) in tokens.iter().enumerate() {
        if index.is_multiple_of(2) {
            if !identifier_token(&token.text) {
                return None;
            }
            out.push_str(&token.text);
        } else if token.text == "." {
            out.push('.');
        } else {
            return None;
        }
    }
    Some(out)
}

pub(super) fn normalized_tokens(tokens: &[Token]) -> String {
    let mut out = String::new();
    for token in tokens {
        out.push_str(&token.text);
    }
    out
}

pub(super) fn identifier_token(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    is_identifier_start(first) && chars.all(is_identifier_part)
}

pub(super) fn initializer_header(tokens: &[Token], start: usize, end: usize) -> bool {
    start == end || (start + 1 == end && tokens[start].text == "static")
}

pub(super) fn contains_token(tokens: &[Token], start: usize, end: usize, text: &str) -> bool {
    tokens[start..end.min(tokens.len())]
        .iter()
        .any(|token| token.text == text)
}

pub(super) fn find_token(tokens: &[Token], start: usize, end: usize, text: &str) -> Option<usize> {
    tokens
        .iter()
        .enumerate()
        .take(end.min(tokens.len()))
        .skip(start)
        .find_map(|(index, token)| (token.text == text).then_some(index))
}

pub(super) fn token_span(
    path: &str,
    tokens: &[Token],
    start: usize,
    end: usize,
) -> Option<SourceSpan> {
    if start >= tokens.len() || end <= start {
        return None;
    }
    let clamped_end = end.min(tokens.len());
    let first = &tokens[start];
    let last = &tokens[clamped_end - 1];
    Some(SourceSpan {
        end_column: last.end_column as u64,
        end_line: last.end_line as u64,
        path: path.to_owned(),
        start_column: first.column as u64,
        start_line: first.line as u64,
    })
}

pub(super) fn source_excerpt(source: &str, tokens: &[Token], start: usize, end: usize) -> String {
    if start >= tokens.len() || end <= start {
        return "unrecognized Java syntax".to_owned();
    }
    let clamped_end = end.min(tokens.len());
    let raw = source
        .get(tokens[start].offset..tokens[clamped_end - 1].end_offset)
        .unwrap_or("")
        .trim();
    if raw.chars().count() > 240 {
        let prefix: String = raw.chars().take(240).collect();
        format!("{prefix}...")
    } else {
        raw.to_owned()
    }
}

pub(super) fn type_header_clauses(tokens: &[Token], start: usize, end: usize) -> Vec<HeaderClause> {
    let mut positions: Vec<(usize, &'static str)> = Vec::new();
    let (mut paren, mut bracket, mut angle) = (0usize, 0usize, 0usize);
    for (index, token) in tokens.iter().enumerate().take(end).skip(start) {
        if paren == 0 && bracket == 0 && angle == 0 {
            match token.text.as_str() {
                "extends" => {
                    positions.push((index, "extends"));
                    continue;
                }
                "implements" => {
                    positions.push((index, "implements"));
                    continue;
                }
                "permits" => {
                    positions.push((index, "permits"));
                    continue;
                }
                _ => {}
            }
        }
        match token.text.as_str() {
            "(" => paren += 1,
            ")" => paren = paren.saturating_sub(1),
            "[" => bracket += 1,
            "]" => bracket = bracket.saturating_sub(1),
            "<" => angle += 1,
            ">" => angle = angle.saturating_sub(1),
            _ => {}
        }
    }
    let mut result = Vec::with_capacity(positions.len());
    for (idx, &(pos, keyword)) in positions.iter().enumerate() {
        let clause_end = positions
            .get(idx + 1)
            .map_or(end, |&(next_pos, _)| next_pos);
        result.push(HeaderClause {
            end: clause_end,
            keyword,
            start: pos + 1,
        });
    }
    result
}

pub(super) fn header_type_name(tokens: &[Token], mut start: usize, end: usize) -> Option<String> {
    while start < end && tokens[start].text == "@" {
        let (_, next) = annotation_name(tokens, start, end)?;
        start = next;
        if start < end && tokens[start].text == "(" {
            let close = matching_token(tokens, start, end, "(", ")")?;
            start = close + 1;
        }
    }
    let mut name_tokens = Vec::new();
    let mut index = start;
    while index < end {
        if !identifier_token(&tokens[index].text) {
            return None;
        }
        name_tokens.push(tokens[index].clone());
        index += 1;
        if index < end && tokens[index].text == "<" {
            let close = matching_token(tokens, index, end, "<", ">")?;
            index = close + 1;
        }
        if index == end {
            return qualified_token_name(&name_tokens);
        }
        if tokens[index].text != "." {
            return None;
        }
        name_tokens.push(tokens[index].clone());
        index += 1;
    }
    None
}

pub(super) fn annotation_references(
    source: &str,
    tokens: &[Token],
    start: usize,
    end: usize,
) -> Vec<AnnotationReference> {
    let mut result = Vec::new();
    let mut index = start;
    while index < end {
        if tokens[index].text != "@" || index + 1 >= end || tokens[index + 1].text == "interface" {
            index += 1;
            continue;
        }
        let Some((name, next)) = annotation_name(tokens, index, end) else {
            index += 1;
            continue;
        };
        let mut annotation_end = next;
        if next < end
            && tokens[next].text == "("
            && let Some(close) = matching_token(tokens, next, end, "(", ")")
        {
            annotation_end = close + 1;
        }
        result.push(AnnotationReference {
            end: annotation_end,
            expression: source_excerpt(source, tokens, index, annotation_end),
            name,
            start: index,
        });
        index = annotation_end;
    }
    result
}

pub(super) fn annotation_name(
    tokens: &[Token],
    start: usize,
    end: usize,
) -> Option<(String, usize)> {
    if start + 1 >= end || tokens[start].text != "@" || !identifier_token(&tokens[start + 1].text) {
        return None;
    }
    let mut name_end = start + 2;
    while name_end + 1 < end
        && tokens[name_end].text == "."
        && identifier_token(&tokens[name_end + 1].text)
    {
        name_end += 2;
    }
    let name = qualified_token_name(&tokens[start + 1..name_end])?;
    Some((name, name_end))
}

pub(super) fn qualified_chain_start(tokens: &[Token], end: usize) -> usize {
    let mut start = end;
    while start >= 2 && tokens[start - 1].text == "." && identifier_token(&tokens[start - 2].text) {
        start -= 2;
    }
    start
}

pub(super) fn simple_name(qualified_name: &str) -> &str {
    match qualified_name.rfind('.') {
        Some(dot) => &qualified_name[dot + 1..],
        None => qualified_name,
    }
}
