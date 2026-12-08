use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::{
    EdgeRecord, FactRecord, NodeRecord, SourceSpan, UnresolvedRecord, content_id, node_id,
};

pub(super) const LANGUAGE: &str = "java";

#[derive(Debug, Default)]
pub(super) struct FactSet {
    nodes: HashMap<String, NodeRecord>,
    edges: HashMap<EdgeDedupKey, EdgeRecord>,
    unresolved: HashMap<UnresolvedDedupKey, UnresolvedRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct EdgeDedupKey {
    source: String,
    target: String,
    relation: String,
    owner: Option<String>,
    span: Option<SpanKey>,
    attributes: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct UnresolvedDedupKey {
    source: String,
    relation: String,
    expression: String,
    reason: String,
    owner: Option<String>,
    span: Option<SpanKey>,
    attributes: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SpanKey {
    path: String,
    start_line: u64,
    start_column: u64,
    end_line: u64,
    end_column: u64,
}

impl From<&SourceSpan> for SpanKey {
    fn from(span: &SourceSpan) -> Self {
        Self {
            path: span.path.clone(),
            start_line: span.start_line,
            start_column: span.start_column,
            end_line: span.end_line,
            end_column: span.end_column,
        }
    }
}

impl FactSet {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn add_node(
        &mut self,
        kind: &str,
        name: &str,
        path: &str,
        qualified_name: &str,
        identity: &str,
        owner: Option<&str>,
        span: Option<SourceSpan>,
        attributes: Option<Value>,
        content: Option<&[u8]>,
    ) -> String {
        let id = node_id(LANGUAGE, kind, identity);
        let record = NodeRecord {
            attributes: non_empty_attributes(attributes),
            content_id: content.map(content_id),
            id: id.clone(),
            kind: kind.to_owned(),
            name: name.to_owned(),
            owner: owner.filter(|s| !s.is_empty()).map(str::to_owned),
            path: path.to_owned(),
            qualified_name: qualified_name.to_owned(),
            span,
        };
        match self.nodes.get(&id) {
            None => {
                self.nodes.insert(id.clone(), record);
            }
            Some(existing) => {
                if node_tie_break(&record) < node_tie_break(existing) {
                    self.nodes.insert(id.clone(), record);
                }
            }
        }
        id
    }

    pub(super) fn add_edge(
        &mut self,
        source: &str,
        target: &str,
        relation: &str,
        owner: Option<&str>,
        span: Option<SourceSpan>,
        attributes: Option<Value>,
    ) {
        let owner = owner.filter(|s| !s.is_empty()).map(str::to_owned);
        let attributes = non_empty_attributes(attributes);
        let key = EdgeDedupKey {
            source: source.to_owned(),
            target: target.to_owned(),
            relation: relation.to_owned(),
            owner: owner.clone(),
            span: span.as_ref().map(SpanKey::from),
            attributes: attributes_json_key(attributes.as_ref()),
        };
        self.edges.entry(key).or_insert_with(|| EdgeRecord {
            attributes,
            owner,
            relation: relation.to_owned(),
            source: source.to_owned(),
            span,
            target: target.to_owned(),
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn add_unresolved(
        &mut self,
        source: &str,
        relation: &str,
        expression: &str,
        reason: &str,
        owner: Option<&str>,
        span: Option<SourceSpan>,
        attributes: Option<Value>,
    ) {
        let owner = owner.filter(|s| !s.is_empty()).map(str::to_owned);
        let attributes = non_empty_attributes(attributes);
        let key = UnresolvedDedupKey {
            source: source.to_owned(),
            relation: relation.to_owned(),
            expression: expression.to_owned(),
            reason: reason.to_owned(),
            owner: owner.clone(),
            span: span.as_ref().map(SpanKey::from),
            attributes: attributes_json_key(attributes.as_ref()),
        };
        self.unresolved
            .entry(key)
            .or_insert_with(|| UnresolvedRecord {
                attributes,
                candidate_name: None,
                candidate_namespace: None,
                expression: expression.to_owned(),
                owner,
                reason: reason.to_owned(),
                relation: relation.to_owned(),
                source: source.to_owned(),
                span,
            });
    }

    pub(super) fn edges(&self) -> impl Iterator<Item = &EdgeRecord> {
        self.edges.values()
    }

    pub(super) fn into_records(self) -> Vec<FactRecord> {
        let mut records =
            Vec::with_capacity(self.nodes.len() + self.edges.len() + self.unresolved.len());
        records.extend(self.nodes.into_values().map(FactRecord::Node));
        records.extend(self.edges.into_values().map(FactRecord::Edge));
        records.extend(self.unresolved.into_values().map(FactRecord::Unresolved));
        records
    }
}

pub(super) fn object_attributes(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let mut map = Map::new();
    for (k, v) in entries {
        map.insert(k.to_owned(), v);
    }
    Value::Object(map)
}

pub(super) fn insert_attribute(attributes: Option<Value>, key: &str, value: Value) -> Value {
    let mut map = match attributes {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    map.insert(key.to_owned(), value);
    Value::Object(map)
}

fn non_empty_attributes(attributes: Option<Value>) -> Option<Value> {
    match attributes {
        Some(Value::Object(map)) if map.is_empty() => None,
        other => other,
    }
}

fn attributes_json_key(attributes: Option<&Value>) -> String {
    match attributes {
        None => String::new(),
        Some(value) => serde_json::to_string(value).unwrap_or_default(),
    }
}

fn node_tie_break(record: &NodeRecord) -> String {
    serde_json::to_string(record).unwrap_or_default()
}
