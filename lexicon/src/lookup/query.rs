use std::collections::BTreeSet;

use super::{
    FindFilter, LookupDirection, LookupEdge, LookupError, LookupNode, LookupReference,
    LookupUnresolved, SnapshotLookup,
};

impl SnapshotLookup {
    pub fn snapshot_id(&self) -> &str {
        &self.snapshot_id
    }

    pub fn find(&self, query: &str, limit: usize) -> Vec<LookupNode> {
        self.find_filtered(
            query,
            &FindFilter {
                include_locals: true,
                ..FindFilter::default()
            },
            limit,
        )
    }

    pub fn find_filtered(&self, query: &str, filter: &FindFilter, limit: usize) -> Vec<LookupNode> {
        let query = query.trim();
        if query.is_empty() || limit == 0 {
            return Vec::new();
        }
        let lower = query.to_lowercase();
        let lang_filter = filter.language.as_deref().map(str::to_lowercase);
        let kind_filter = filter.kind.as_deref().map(str::to_lowercase);
        let path_filter = filter
            .path
            .as_deref()
            .map(|value| value.replace('\\', "/").to_lowercase());
        let include_locals = filter.include_locals
            || matches!(kind_filter.as_deref(), Some("variable" | "parameter"));

        let mut matches = self
            .nodes
            .values()
            .filter(|node| {
                if !include_locals && is_local_noise_kind(&node.node.kind) {
                    return false;
                }
                if let Some(lang) = lang_filter.as_deref()
                    && node.language.to_lowercase() != lang
                {
                    return false;
                }
                if let Some(kind) = kind_filter.as_deref()
                    && node.node.kind.to_lowercase() != kind
                {
                    return false;
                }
                if let Some(path) = path_filter.as_deref()
                    && !node
                        .node
                        .path
                        .replace('\\', "/")
                        .to_lowercase()
                        .contains(path)
                {
                    return false;
                }
                true
            })
            .filter_map(|node| match_rank(node, query, &lower).map(|rank| (rank, node)))
            .collect::<Vec<_>>();
        matches.sort_by(|(left_rank, left), (right_rank, right)| {
            left_rank
                .cmp(right_rank)
                .then_with(|| left.node.qualified_name.cmp(&right.node.qualified_name))
                .then_with(|| left.node.path.cmp(&right.node.path))
                .then_with(|| left.node.id.cmp(&right.node.id))
        });
        matches
            .into_iter()
            .take(limit)
            .map(|(_, node)| node.clone())
            .collect()
    }

    pub fn resolve(&self, selector: &str) -> Result<LookupNode, LookupError> {
        if let Some(node) = self.nodes.get(selector) {
            return Ok(node.clone());
        }
        let candidates = self
            .nodes
            .values()
            .filter(|node| {
                node.node.qualified_name == selector
                    || node.node.name == selector
                    || node.node.path == selector
            })
            .collect::<Vec<_>>();
        match candidates.as_slice() {
            [node] => Ok((*node).clone()),
            [] => Err(LookupError::NotFound(selector.to_owned())),
            _ => Err(LookupError::Ambiguous {
                selector: selector.to_owned(),
                candidates: candidates
                    .iter()
                    .map(|node| node.node.id.clone())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
            }),
        }
    }

    pub fn refs(&self, selector: &str, limit: usize) -> Result<Vec<LookupReference>, LookupError> {
        if !self.relationships_loaded {
            return Err(LookupError::RelationshipsNotLoaded);
        }
        let node = self.resolve(selector)?;
        Ok(self.references_for(&node.node.id, limit, |_| true))
    }

    pub fn calls(&self, selector: &str, limit: usize) -> Result<Vec<LookupReference>, LookupError> {
        if !self.relationships_loaded {
            return Err(LookupError::RelationshipsNotLoaded);
        }
        let node = self.resolve(selector)?;
        Ok(self.references_for(&node.node.id, limit, is_call_relation))
    }

    fn references_for(
        &self,
        id: &str,
        limit: usize,
        include: impl Fn(&str) -> bool,
    ) -> Vec<LookupReference> {
        if limit == 0 {
            return Vec::new();
        }
        let mut values = Vec::new();
        for stored in &self.edges {
            if !include(&stored.record.relation) {
                continue;
            }
            let direction = if stored.record.source == id {
                Some(LookupDirection::Outgoing)
            } else if stored.record.target == id {
                Some(LookupDirection::Incoming)
            } else {
                None
            };
            if let Some(direction) = direction {
                values.push(LookupReference::Edge(Box::new(LookupEdge {
                    language: stored.language.clone(),
                    direction,
                    source: self.nodes.get(&stored.record.source).cloned(),
                    target: self.nodes.get(&stored.record.target).cloned(),
                    edge: stored.record.clone(),
                })));
            }
        }
        for stored in &self.unresolved {
            if stored.record.source == id && include(&stored.record.relation) {
                values.push(LookupReference::Unresolved(Box::new(LookupUnresolved {
                    language: stored.language.clone(),
                    record: stored.record.clone(),
                })));
            }
        }
        values.sort_by_key(reference_key);
        values.truncate(limit);
        values
    }
}

fn match_rank(node: &LookupNode, query: &str, lower: &str) -> Option<(u8, u8)> {
    match_rank_fields(
        node.node.qualified_name.as_str(),
        node.node.name.as_str(),
        node.node.path.as_str(),
        node.node.kind.as_str(),
        query,
        lower,
    )
}

pub(super) fn match_rank_fields(
    qname: &str,
    name: &str,
    path: &str,
    kind: &str,
    query: &str,
    lower: &str,
) -> Option<(u8, u8)> {
    let kind_tier = kind_priority(kind);
    if qname == query || name == query {
        return Some((0, kind_tier));
    }
    if path == query || kind == query {
        return Some((1, kind_tier));
    }
    // Fast ASCII case-insensitive reject before allocating lowercased strings.
    if lower.is_ascii() && qname.is_ascii() && name.is_ascii() && path.is_ascii() && kind.is_ascii()
    {
        if qname.eq_ignore_ascii_case(lower) || name.eq_ignore_ascii_case(lower) {
            return Some((1, kind_tier));
        }
        if path.eq_ignore_ascii_case(lower) || kind.eq_ignore_ascii_case(lower) {
            return Some((2, kind_tier));
        }
        if starts_with_ascii_ci(name, lower) || starts_with_ascii_ci(qname, lower) {
            return Some((2, kind_tier));
        }
        if contains_ascii_ci(name, lower) || contains_ascii_ci(qname, lower) {
            return Some((3, kind_tier));
        }
        if starts_with_ascii_ci(path, lower) || starts_with_ascii_ci(kind, lower) {
            return Some((4, kind_tier));
        }
        if contains_ascii_ci(path, lower) || contains_ascii_ci(kind, lower) {
            return Some((5, kind_tier));
        }
        return None;
    }

    let qname_low = qname.to_lowercase();
    let name_low = name.to_lowercase();
    if qname_low == lower || name_low == lower {
        return Some((1, kind_tier));
    }
    let path_low = path.to_lowercase();
    let kind_low = kind.to_lowercase();
    if path_low == lower || kind_low == lower {
        return Some((2, kind_tier));
    }
    if name_low.starts_with(lower) || qname_low.starts_with(lower) {
        return Some((2, kind_tier));
    }
    if name_low.contains(lower) || qname_low.contains(lower) {
        return Some((3, kind_tier));
    }
    if path_low.starts_with(lower) || kind_low.starts_with(lower) {
        return Some((4, kind_tier));
    }
    if path_low.contains(lower) || kind_low.contains(lower) {
        return Some((5, kind_tier));
    }
    None
}

fn starts_with_ascii_ci(haystack: &str, needle_lower: &str) -> bool {
    haystack
        .get(..needle_lower.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(needle_lower))
}

fn contains_ascii_ci(haystack: &str, needle_lower: &str) -> bool {
    let hay = haystack.as_bytes();
    let needle = needle_lower.as_bytes();
    if needle.is_empty() {
        return true;
    }
    if needle.len() > hay.len() {
        return false;
    }
    let first = needle[0];
    let last_start = hay.len() - needle.len();
    for i in 0..=last_start {
        if hay[i].to_ascii_lowercase() == first
            && hay[i..i + needle.len()]
                .iter()
                .zip(needle)
                .all(|(&h, &n)| h.to_ascii_lowercase() == n)
        {
            return true;
        }
    }
    false
}

pub(super) fn is_local_noise_kind(kind: &str) -> bool {
    matches!(kind, "variable" | "parameter")
}

fn kind_priority(kind: &str) -> u8 {
    match kind {
        "type" | "struct" | "enum" | "trait" | "interface" | "class" | "function" | "method"
        | "constructor" | "module" | "constant" | "protocol" | "endpoint" => 0,
        "file" | "field" | "property" | "macro" | "test" => 1,
        "import" | "directory" | "repository" | "package" | "dependency" => 2,
        _ => 3,
    }
}

fn is_call_relation(relation: &str) -> bool {
    matches!(relation, "calls" | "possible-calls" | "calls-endpoint")
}

fn reference_key(reference: &LookupReference) -> (u8, String, String, String) {
    match reference {
        LookupReference::Edge(value) => {
            let other = match value.direction {
                LookupDirection::Outgoing => value.edge.target.clone(),
                LookupDirection::Incoming => value.edge.source.clone(),
            };
            (
                match value.direction {
                    LookupDirection::Outgoing => 0,
                    LookupDirection::Incoming => 1,
                },
                value.edge.relation.clone(),
                other,
                value.language.clone(),
            )
        }
        LookupReference::Unresolved(value) => (
            2,
            value.record.relation.clone(),
            value.record.expression.clone(),
            value.language.clone(),
        ),
    }
}
