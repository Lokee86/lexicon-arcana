use std::hash::{Hash, Hasher};

use serde_json::Value;

use crate::fast_hash::{FastHashMap, FastHashSet};
use crate::{
    EdgeRecord, FactRecord, NodeRecord, SourceSpan, UnresolvedRecord, content_id, node_id,
};

use super::model::{
    CallInfo, ClassInfo, FunctionInfo, ImportInfo, InheritanceInfo, LocalAssignmentInfo,
    LoopBindingInfo,
};

pub struct EdgeEntry(pub EdgeRecord);

impl PartialEq for EdgeEntry {
    fn eq(&self, other: &Self) -> bool {
        self.0.source == other.0.source
            && self.0.target == other.0.target
            && self.0.relation == other.0.relation
            && self.0.span == other.0.span
            && self.0.attributes == other.0.attributes
    }
}

impl Eq for EdgeEntry {}

impl Hash for EdgeEntry {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.source.hash(state);
        self.0.target.hash(state);
        self.0.relation.hash(state);
        hash_span(self.0.span.as_ref(), state);
        if let Some(attributes) = &self.0.attributes {
            1u8.hash(state);
            hash_json(attributes, state);
        } else {
            0u8.hash(state);
        }
    }
}

pub struct UnresolvedEntry(pub UnresolvedRecord);

impl PartialEq for UnresolvedEntry {
    fn eq(&self, other: &Self) -> bool {
        self.0.source == other.0.source
            && self.0.relation == other.0.relation
            && self.0.expression == other.0.expression
            && self.0.reason == other.0.reason
            && self.0.span == other.0.span
            && self.0.candidate_name == other.0.candidate_name
    }
}

impl Eq for UnresolvedEntry {}

impl Hash for UnresolvedEntry {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.source.hash(state);
        self.0.relation.hash(state);
        self.0.expression.hash(state);
        self.0.reason.hash(state);
        hash_span(self.0.span.as_ref(), state);
        self.0.candidate_name.hash(state);
    }
}

fn hash_span<H: Hasher>(span: Option<&SourceSpan>, state: &mut H) {
    match span {
        Some(span) => {
            1u8.hash(state);
            span.path.hash(state);
            span.start_line.hash(state);
            span.start_column.hash(state);
            span.end_line.hash(state);
            span.end_column.hash(state);
        }
        None => 0u8.hash(state),
    }
}

fn hash_json<H: Hasher>(value: &Value, state: &mut H) {
    match value {
        Value::Null => 0u8.hash(state),
        Value::Bool(flag) => {
            1u8.hash(state);
            flag.hash(state);
        }
        Value::Number(number) => {
            2u8.hash(state);
            number.to_string().hash(state);
        }
        Value::String(text) => {
            3u8.hash(state);
            text.hash(state);
        }
        Value::Array(items) => {
            4u8.hash(state);
            items.len().hash(state);
            for item in items {
                hash_json(item, state);
            }
        }
        Value::Object(map) => {
            5u8.hash(state);
            map.len().hash(state);
            for (key, item) in map {
                key.hash(state);
                hash_json(item, state);
            }
        }
    }
}

pub struct Facts {
    pub repository: String,
    pub nodes: FastHashMap<String, NodeRecord>,
    pub edges: FastHashSet<EdgeEntry>,
    pub unresolved: FastHashSet<UnresolvedEntry>,
    pub modules: FastHashMap<String, String>,
    pub symbols: FastHashMap<String, String>,
    pub qnames: FastHashMap<String, String>,
    pub imports: Vec<ImportInfo>,
    pub inheritances: Vec<InheritanceInfo>,
    pub functions: FastHashMap<String, FunctionInfo>,
    pub classes: FastHashMap<String, ClassInfo>,
    pub lambda_ids: FastHashMap<(String, u32), String>,
    pub calls: Vec<CallInfo>,
    pub local_assignments: Vec<LocalAssignmentInfo>,
    pub loop_bindings: Vec<LoopBindingInfo>,
    pub module_bindings: FastHashMap<(String, String), (Option<String>, String)>,
    pub scope_bindings: FastHashMap<(String, String), (Option<String>, String)>,
    pub scope_parents: FastHashMap<String, String>,
    pub data_symbols: FastHashMap<(String, String), String>,
}

impl Facts {
    pub fn new(repository: String) -> Self {
        Self {
            repository,
            nodes: FastHashMap::default(),
            edges: FastHashSet::default(),
            unresolved: FastHashSet::default(),
            modules: FastHashMap::default(),
            symbols: FastHashMap::default(),
            qnames: FastHashMap::default(),
            imports: Vec::new(),
            inheritances: Vec::new(),
            functions: FastHashMap::default(),
            classes: FastHashMap::default(),
            lambda_ids: FastHashMap::default(),
            calls: Vec::new(),
            local_assignments: Vec::new(),
            loop_bindings: Vec::new(),
            module_bindings: FastHashMap::default(),
            scope_bindings: FastHashMap::default(),
            scope_parents: FastHashMap::default(),
            data_symbols: FastHashMap::default(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_node(
        &mut self,
        kind: &str,
        name: &str,
        path: &str,
        qname: &str,
        identity: Option<&str>,
        span: Option<SourceSpan>,
        attributes: Option<Value>,
        content: Option<&[u8]>,
    ) -> String {
        let id = node_id("python", kind, identity.unwrap_or(qname));
        self.nodes.insert(
            id.clone(),
            NodeRecord {
                attributes,
                content_id: content.map(content_id),
                id: id.clone(),
                kind: kind.into(),
                name: name.into(),
                owner: None,
                path: path.into(),
                qualified_name: qname.into(),
                span,
            },
        );
        self.qnames.insert(id.clone(), qname.into());
        id
    }

    pub fn add_edge(
        &mut self,
        source: &str,
        target: &str,
        relation: &str,
        span: Option<SourceSpan>,
        attributes: Option<Value>,
    ) {
        self.edges.insert(EdgeEntry(EdgeRecord {
            attributes,
            owner: None,
            relation: relation.into(),
            source: source.into(),
            span,
            target: target.into(),
        }));
    }

    pub fn add_unresolved(
        &mut self,
        source: &str,
        relation: &str,
        expression: &str,
        reason: &str,
        span: Option<SourceSpan>,
        candidate: Option<String>,
    ) {
        self.unresolved.insert(UnresolvedEntry(UnresolvedRecord {
            attributes: None,
            candidate_name: candidate,
            candidate_namespace: None,
            expression: expression.into(),
            owner: None,
            reason: reason.into(),
            relation: relation.into(),
            source: source.into(),
            span,
        }));
    }

    pub fn merge_all(mut fragments: Vec<Facts>) -> Facts {
        let mut iter = fragments.drain(..);
        let Some(mut target) = iter.next() else {
            return Facts::new(String::new());
        };
        let rest: Vec<Facts> = iter.collect();
        if rest.is_empty() {
            return target;
        }
        target
            .nodes
            .reserve(rest.iter().map(|f| f.nodes.len()).sum());
        target
            .edges
            .reserve(rest.iter().map(|f| f.edges.len()).sum());
        target
            .unresolved
            .reserve(rest.iter().map(|f| f.unresolved.len()).sum());
        target
            .modules
            .reserve(rest.iter().map(|f| f.modules.len()).sum());
        target
            .symbols
            .reserve(rest.iter().map(|f| f.symbols.len()).sum());
        target
            .qnames
            .reserve(rest.iter().map(|f| f.qnames.len()).sum());
        target
            .imports
            .reserve(rest.iter().map(|f| f.imports.len()).sum());
        target
            .inheritances
            .reserve(rest.iter().map(|f| f.inheritances.len()).sum());
        target
            .functions
            .reserve(rest.iter().map(|f| f.functions.len()).sum());
        target
            .classes
            .reserve(rest.iter().map(|f| f.classes.len()).sum());
        target
            .lambda_ids
            .reserve(rest.iter().map(|f| f.lambda_ids.len()).sum());
        target
            .calls
            .reserve(rest.iter().map(|f| f.calls.len()).sum());
        target
            .local_assignments
            .reserve(rest.iter().map(|f| f.local_assignments.len()).sum());
        target
            .loop_bindings
            .reserve(rest.iter().map(|f| f.loop_bindings.len()).sum());
        target
            .module_bindings
            .reserve(rest.iter().map(|f| f.module_bindings.len()).sum());
        target
            .scope_bindings
            .reserve(rest.iter().map(|f| f.scope_bindings.len()).sum());
        target
            .scope_parents
            .reserve(rest.iter().map(|f| f.scope_parents.len()).sum());
        target
            .data_symbols
            .reserve(rest.iter().map(|f| f.data_symbols.len()).sum());

        // Merge distinct maps/sets/vecs in parallel across threads so nodes, edges,
        // symbols/qnames/bindings, and vecs merge simultaneously in one pre-sized pass.
        let mut nodes_parts = Vec::with_capacity(rest.len());
        let mut edges_parts = Vec::with_capacity(rest.len());
        let mut unresolved_parts = Vec::with_capacity(rest.len());
        let mut aux_a = Vec::with_capacity(rest.len());
        let mut aux_b = Vec::with_capacity(rest.len());
        for source in rest {
            nodes_parts.push((source.nodes, source.qnames));
            edges_parts.push((source.edges, source.unresolved));
            unresolved_parts.push((
                source.modules,
                source.symbols,
                source.functions,
                source.classes,
            ));
            aux_a.push((
                source.lambda_ids,
                source.module_bindings,
                source.scope_bindings,
                source.scope_parents,
                source.data_symbols,
            ));
            aux_b.push((
                source.imports,
                source.inheritances,
                source.calls,
                source.local_assignments,
                source.loop_bindings,
            ));
        }

        let target_nodes = &mut target.nodes;
        let target_qnames = &mut target.qnames;
        let target_edges = &mut target.edges;
        let target_unresolved = &mut target.unresolved;
        let target_modules = &mut target.modules;
        let target_symbols = &mut target.symbols;
        let target_functions = &mut target.functions;
        let target_classes = &mut target.classes;
        let target_lambda_ids = &mut target.lambda_ids;
        let target_module_bindings = &mut target.module_bindings;
        let target_scope_bindings = &mut target.scope_bindings;
        let target_scope_parents = &mut target.scope_parents;
        let target_data_symbols = &mut target.data_symbols;
        let target_imports = &mut target.imports;
        let target_inheritances = &mut target.inheritances;
        let target_calls = &mut target.calls;
        let target_local_assignments = &mut target.local_assignments;
        let target_loop_bindings = &mut target.loop_bindings;

        std::thread::scope(|scope| {
            scope.spawn(move || {
                for (nodes, qnames) in nodes_parts {
                    target_nodes.extend(nodes);
                    target_qnames.extend(qnames);
                }
            });
            scope.spawn(move || {
                for (edges, unresolved) in edges_parts {
                    target_edges.extend(edges);
                    target_unresolved.extend(unresolved);
                }
            });
            scope.spawn(move || {
                for (modules, symbols, functions, classes) in unresolved_parts {
                    target_modules.extend(modules);
                    target_symbols.extend(symbols);
                    target_functions.extend(functions);
                    target_classes.extend(classes);
                }
            });
            scope.spawn(move || {
                for (lambda_ids, module_bindings, scope_bindings, scope_parents, data_symbols) in
                    aux_a
                {
                    target_lambda_ids.extend(lambda_ids);
                    target_module_bindings.extend(module_bindings);
                    target_scope_bindings.extend(scope_bindings);
                    target_scope_parents.extend(scope_parents);
                    target_data_symbols.extend(data_symbols);
                }
            });
            for (imports, inheritances, calls, local_assignments, loop_bindings) in aux_b {
                target_imports.extend(imports);
                target_inheritances.extend(inheritances);
                target_calls.extend(calls);
                target_local_assignments.extend(local_assignments);
                target_loop_bindings.extend(loop_bindings);
            }
        });
        target
    }

    pub fn merge_from(&mut self, source: Facts) {
        self.nodes.extend(source.nodes);
        self.edges.extend(source.edges);
        self.unresolved.extend(source.unresolved);
        self.modules.extend(source.modules);
        self.symbols.extend(source.symbols);
        self.qnames.extend(source.qnames);
        self.imports.extend(source.imports);
        self.inheritances.extend(source.inheritances);
        self.functions.extend(source.functions);
        self.classes.extend(source.classes);
        self.lambda_ids.extend(source.lambda_ids);
        self.calls.extend(source.calls);
        self.local_assignments.extend(source.local_assignments);
        self.loop_bindings.extend(source.loop_bindings);
        self.module_bindings.extend(source.module_bindings);
        self.scope_bindings.extend(source.scope_bindings);
        self.scope_parents.extend(source.scope_parents);
        self.data_symbols.extend(source.data_symbols);
    }

    pub fn release_analysis_state(&mut self) {
        let modules = std::mem::take(&mut self.modules);
        let symbols = std::mem::take(&mut self.symbols);
        let qnames = std::mem::take(&mut self.qnames);
        let imports = std::mem::take(&mut self.imports);
        let inheritances = std::mem::take(&mut self.inheritances);
        let functions = std::mem::take(&mut self.functions);
        let classes = std::mem::take(&mut self.classes);
        let lambda_ids = std::mem::take(&mut self.lambda_ids);
        let calls = std::mem::take(&mut self.calls);
        let local_assignments = std::mem::take(&mut self.local_assignments);
        let loop_bindings = std::mem::take(&mut self.loop_bindings);
        let module_bindings = std::mem::take(&mut self.module_bindings);
        let scope_bindings = std::mem::take(&mut self.scope_bindings);
        let scope_parents = std::mem::take(&mut self.scope_parents);
        let data_symbols = std::mem::take(&mut self.data_symbols);

        std::thread::scope(|scope| {
            scope.spawn(move || drop((modules, symbols, qnames, imports, inheritances)));
            scope.spawn(move || drop((functions, classes, lambda_ids, calls)));
            scope.spawn(move || drop((local_assignments, loop_bindings, module_bindings)));
            drop((scope_bindings, scope_parents, data_symbols));
        });
    }

    pub fn into_records(self) -> Vec<FactRecord> {
        let total = self.nodes.len() + self.edges.len() + self.unresolved.len();
        let mut records = Vec::with_capacity(total);
        // Drain and radix-sort each record rank sequentially so hash tables are freed
        // immediately before the next rank is expanded, keeping peak memory low.
        extend_radix_sorted(
            &mut records,
            self.nodes.into_values().map(FactRecord::Node),
            |record| match record {
                FactRecord::Node(node) => sha256_nibble(&node.id),
                _ => 0,
            },
        );
        extend_radix_sorted(
            &mut records,
            self.edges
                .into_iter()
                .map(|entry| FactRecord::Edge(entry.0)),
            |record| match record {
                FactRecord::Edge(edge) => sha256_nibble(&edge.source),
                _ => 0,
            },
        );
        extend_radix_sorted(
            &mut records,
            self.unresolved
                .into_iter()
                .map(|entry| FactRecord::Unresolved(entry.0)),
            |record| match record {
                FactRecord::Unresolved(item) => sha256_nibble(&item.source),
                _ => 0,
            },
        );
        records
    }
}

fn sha256_nibble(id: &str) -> usize {
    let bytes = id.as_bytes();
    if bytes.starts_with(b"sha256:") && bytes.len() > 7 {
        match bytes[7] {
            b'0'..=b'9' => (bytes[7] - b'0') as usize + 1,
            b'a'..=b'f' => (bytes[7] - b'a') as usize + 11,
            _ => 17,
        }
    } else if bytes < b"sha256:".as_slice() {
        0
    } else {
        17
    }
}

fn extend_radix_sorted(
    out: &mut Vec<FactRecord>,
    items: impl ExactSizeIterator<Item = FactRecord>,
    bucket_of: impl Fn(&FactRecord) -> usize,
) {
    let count = items.len();
    if count == 0 {
        return;
    }
    if count < 16_384 {
        let start = out.len();
        out.extend(items);
        let _ = crate::facts::sort_records(&mut out[start..]);
        return;
    }
    let mut buckets: Vec<Vec<FactRecord>> = (0..18).map(|_| Vec::new()).collect();
    for item in items {
        let idx = bucket_of(&item);
        buckets[idx].push(item);
    }
    let sorted_buckets: Vec<Vec<FactRecord>> = std::thread::scope(|scope| {
        let handles = buckets
            .into_iter()
            .map(|mut bucket| {
                scope.spawn(move || {
                    if bucket.len() > 1 {
                        let _ = crate::facts::sort_records(&mut bucket);
                    }
                    bucket
                })
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("radix bucket sort worker"))
            .collect()
    });
    for bucket in sorted_buckets {
        out.extend(bucket);
    }
}
