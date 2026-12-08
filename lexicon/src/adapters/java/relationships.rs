use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::SourceSpan;

use super::discovery::file_stem;
use super::facts::{FactSet, insert_attribute, object_attributes};
use super::lexer::Token;
use super::parser_helpers::simple_name;

#[derive(Debug, Clone)]
pub(super) struct TypeDeclaration {
    pub(super) declaration_kind: &'static str,
    pub(super) id: String,
}

#[derive(Debug, Clone, Default)]
pub(super) struct ResolutionContext {
    pub(super) explicit_imports: Vec<String>,
    pub(super) package_name: String,
    pub(super) static_explicit_imports: Vec<String>,
    pub(super) static_wildcard_imports: Vec<String>,
    pub(super) wildcard_imports: Vec<String>,
}

#[derive(Debug, Clone)]
pub(super) struct ImportEvidence {
    pub(super) expression: String,
    pub(super) id: String,
    pub(super) is_static: bool,
    pub(super) owner: String,
    pub(super) span: Option<SourceSpan>,
    pub(super) target: String,
    pub(super) wildcard: bool,
}

#[derive(Debug, Clone)]
pub(super) struct RelationshipEvidence {
    pub(super) annotation: bool,
    pub(super) attributes: Option<Value>,
    pub(super) context: ResolutionContext,
    pub(super) expression: String,
    pub(super) lexical_owner: String,
    pub(super) lookup_name: String,
    pub(super) owner: String,
    pub(super) relation: &'static str,
    pub(super) source: String,
    pub(super) span: Option<SourceSpan>,
}

#[derive(Debug, Clone)]
pub(super) struct TypeReferenceEvidence {
    pub(super) context: ResolutionContext,
    pub(super) lexical_owner: String,
    pub(super) lookup_name: String,
    pub(super) owner: String,
    pub(super) source: String,
    pub(super) span: Option<SourceSpan>,
}

#[derive(Debug, Clone)]
pub(super) struct CallableDeclaration {
    pub(super) arity: usize,
    pub(super) body_range: Option<(usize, usize)>,
    pub(super) constructor: bool,
    pub(super) context: ResolutionContext,
    pub(super) id: String,
    pub(super) modifiers: Vec<String>,
    pub(super) name: String,
    pub(super) owner_id: String,
    pub(super) owner_qualified_name: String,
    pub(super) parameter_ids: HashMap<String, String>,
    pub(super) parameter_receiver_types: HashMap<String, String>,
    pub(super) parameter_types: Vec<String>,
    pub(super) path: String,
    pub(super) signature: String,
    pub(super) source: Arc<String>,
    pub(super) tokens: Arc<Vec<Token>>,
}

#[derive(Debug, Clone)]
pub(super) struct FieldDeclaration {
    pub(super) declared_type: String,
    pub(super) id: String,
    pub(super) modifiers: Vec<String>,
    pub(super) name: String,
    pub(super) owner_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct CallableIndexKey {
    pub(super) owner_id: String,
    pub(super) name: String,
    pub(super) signature: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct CallableLookupKey {
    pub(super) owner_id: String,
    pub(super) constructor: bool,
    pub(super) name: String,
}

pub(super) struct AnalysisState {
    pub(super) callables: Vec<CallableDeclaration>,
    pub(super) callables_by_owner_kind_name: HashMap<CallableLookupKey, Vec<usize>>,
    pub(super) callables_by_owner_name_signature: HashMap<CallableIndexKey, Vec<usize>>,
    pub(super) declarations: HashMap<String, Vec<String>>,
    pub(super) facts: FactSet,
    pub(super) fields: HashMap<String, HashMap<String, Vec<FieldDeclaration>>>,
    pub(super) imports: Vec<ImportEvidence>,
    pub(super) namespaces: HashMap<String, String>,
    pub(super) parent_ids: HashMap<String, Vec<String>>,
    pub(super) relationships: Vec<RelationshipEvidence>,
    pub(super) repository_id: String,
    pub(super) superclass_ids: HashMap<String, Vec<String>>,
    pub(super) type_kinds_by_id: HashMap<String, &'static str>,
    pub(super) type_references: Vec<TypeReferenceEvidence>,
    pub(super) types: HashMap<String, Vec<TypeDeclaration>>,
}

impl AnalysisState {
    pub(super) fn new(repository_id: String, facts: FactSet) -> Self {
        Self {
            callables: Vec::new(),
            callables_by_owner_kind_name: HashMap::new(),
            callables_by_owner_name_signature: HashMap::new(),
            declarations: HashMap::new(),
            facts,
            fields: HashMap::new(),
            imports: Vec::new(),
            namespaces: HashMap::new(),
            parent_ids: HashMap::new(),
            relationships: Vec::new(),
            repository_id,
            superclass_ids: HashMap::new(),
            type_kinds_by_id: HashMap::new(),
            type_references: Vec::new(),
            types: HashMap::new(),
        }
    }

    pub(super) fn add_module(&mut self, file_id: &str, path: &str, package_name: &str) -> String {
        let qualified_name = if package_name.is_empty() {
            path.to_owned()
        } else {
            format!("{package_name}::{path}")
        };
        let module_id = self.facts.add_node(
            "module",
            file_stem(path),
            path,
            &qualified_name,
            path,
            Some(path),
            None,
            Some(object_attributes([("package", json!(package_name))])),
            None,
        );
        self.facts
            .add_edge(file_id, &module_id, "contains", Some(path), None, None);
        module_id
    }

    pub(super) fn ensure_namespace(&mut self, package_name: &str) -> String {
        let (qualified_name, name, path) = if package_name.is_empty() {
            (
                "<default>".to_owned(),
                "<default>".to_owned(),
                ".".to_owned(),
            )
        } else {
            (
                package_name.to_owned(),
                simple_name(package_name).to_owned(),
                package_name.replace('.', "/"),
            )
        };
        if let Some(known) = self.namespaces.get(&qualified_name) {
            return known.clone();
        }
        let id = self.facts.add_node(
            "namespace",
            &name,
            &path,
            &qualified_name,
            &qualified_name,
            None,
            None,
            Some(object_attributes([("package", json!(package_name))])),
            None,
        );
        self.namespaces.insert(qualified_name.clone(), id.clone());
        self.register_declaration(&qualified_name, &id);
        let repo_id = self.repository_id.clone();
        self.facts
            .add_edge(&repo_id, &id, "contains", None, None, None);
        id
    }

    pub(super) fn register_declaration(&mut self, qualified_name: &str, id: &str) {
        let entry = self
            .declarations
            .entry(qualified_name.to_owned())
            .or_default();
        if !entry.iter().any(|existing| existing == id) {
            entry.push(id.to_owned());
        }
    }

    pub(super) fn register_type(
        &mut self,
        qualified_name: &str,
        id: &str,
        declaration_kind: &'static str,
    ) {
        self.register_declaration(qualified_name, id);
        self.types
            .entry(qualified_name.to_owned())
            .or_default()
            .push(TypeDeclaration {
                declaration_kind,
                id: id.to_owned(),
            });
        self.type_kinds_by_id
            .insert(id.to_owned(), declaration_kind);
    }

    pub(super) fn register_callable(&mut self, declaration: CallableDeclaration) {
        self.callables.push(declaration);
    }

    pub(super) fn register_field(&mut self, declaration: FieldDeclaration) {
        self.fields
            .entry(declaration.owner_id.clone())
            .or_default()
            .entry(declaration.name.clone())
            .or_default()
            .push(declaration);
    }

    pub(super) fn resolve_imports(&mut self) {
        let mut imports = std::mem::take(&mut self.imports);
        imports.sort_by(|a, b| {
            a.owner.cmp(&b.owner).then_with(|| {
                let a_line = a.span.as_ref().map_or(0, |s| s.start_line);
                let b_line = b.span.as_ref().map_or(0, |s| s.start_line);
                a_line.cmp(&b_line)
            })
        });
        for evidence in imports {
            let mut candidates = self
                .declarations
                .get(&evidence.target)
                .cloned()
                .unwrap_or_default();
            if evidence.is_static
                && !evidence.wildcard
                && candidates.is_empty()
                && let Some(split) = evidence.target.rfind('.')
                && split > 0
                && let Some(parent_decls) = self.declarations.get(&evidence.target[..split])
            {
                candidates.extend(parent_decls.iter().cloned());
            }
            candidates.sort();
            candidates.dedup();
            match candidates.len() {
                0 => {
                    self.facts.add_unresolved(
                        &evidence.id,
                        "imports",
                        &evidence.expression,
                        "external-target",
                        Some(&evidence.owner),
                        evidence.span,
                        Some(object_attributes([
                            ("static", json!(evidence.is_static)),
                            ("wildcard", json!(evidence.wildcard)),
                        ])),
                    );
                }
                1 => {
                    self.facts.add_edge(
                        &evidence.id,
                        &candidates[0],
                        "imports",
                        Some(&evidence.owner),
                        evidence.span,
                        Some(object_attributes([
                            ("static", json!(evidence.is_static)),
                            ("wildcard", json!(evidence.wildcard)),
                        ])),
                    );
                }
                count => {
                    self.facts.add_unresolved(
                        &evidence.id,
                        "imports",
                        &evidence.expression,
                        "ambiguous-target",
                        Some(&evidence.owner),
                        evidence.span,
                        Some(object_attributes([
                            ("candidate_count", json!(count)),
                            ("static", json!(evidence.is_static)),
                            ("wildcard", json!(evidence.wildcard)),
                        ])),
                    );
                }
            }
        }
    }

    pub(super) fn resolve_relationships(&mut self) {
        let mut relationships = std::mem::take(&mut self.relationships);
        relationships.sort_by(|a, b| relationship_sort_key(a).cmp(&relationship_sort_key(b)));
        for evidence in relationships {
            let candidates = self.relationship_candidates(&evidence);
            match candidates.len() {
                0 => {
                    self.facts.add_unresolved(
                        &evidence.source,
                        evidence.relation,
                        &evidence.expression,
                        "external-target",
                        Some(&evidence.owner),
                        evidence.span,
                        evidence.attributes,
                    );
                }
                1 => {
                    self.facts.add_edge(
                        &evidence.source,
                        &candidates[0],
                        evidence.relation,
                        Some(&evidence.owner),
                        evidence.span,
                        evidence.attributes,
                    );
                }
                count => {
                    let attrs =
                        insert_attribute(evidence.attributes, "candidate_count", json!(count));
                    self.facts.add_unresolved(
                        &evidence.source,
                        evidence.relation,
                        &evidence.expression,
                        "ambiguous-target",
                        Some(&evidence.owner),
                        evidence.span,
                        Some(attrs),
                    );
                }
            }
        }
    }

    pub(super) fn resolve_type_references(&mut self) {
        let type_refs = std::mem::take(&mut self.type_references);
        for item in type_refs {
            let types = self.resolve_type_declarations(
                &item.lookup_name,
                &item.lexical_owner,
                &item.context,
            );
            if types.len() == 1 {
                self.facts.add_edge(
                    &item.source,
                    &types[0].id,
                    "references",
                    Some(&item.owner),
                    item.span,
                    None,
                );
            }
        }
    }

    fn relationship_candidates(&self, evidence: &RelationshipEvidence) -> Vec<String> {
        let mut qualified_names = candidate_qualified_names(
            &evidence.lookup_name,
            &evidence.lexical_owner,
            &evidence.context,
        );
        if self.exact_qualified_reference(&evidence.lookup_name)
            && !qualified_names.iter().any(|n| n == &evidence.lookup_name)
        {
            qualified_names.push(evidence.lookup_name.clone());
        }
        let mut result = Vec::new();
        for qname in qualified_names {
            if let Some(decls) = self.types.get(&qname) {
                for decl in decls {
                    if !evidence.annotation || decl.declaration_kind == "annotation" {
                        result.push(decl.id.clone());
                    }
                }
            }
        }
        result.sort();
        result.dedup();
        result
    }

    pub(super) fn resolve_type_declarations(
        &self,
        name: &str,
        lexical_owner: &str,
        context: &ResolutionContext,
    ) -> Vec<TypeDeclaration> {
        let mut qualified_names = candidate_qualified_names(name, lexical_owner, context);
        if self.exact_qualified_reference(name) && !qualified_names.iter().any(|n| n == name) {
            qualified_names.push(name.to_owned());
        }
        let mut result = Vec::new();
        let mut seen = HashSet::new();
        for qname in qualified_names {
            if let Some(decls) = self.types.get(&qname) {
                for decl in decls {
                    if seen.insert(decl.id.clone()) {
                        result.push(decl.clone());
                    }
                }
            }
        }
        result.sort_by(|a, b| a.id.cmp(&b.id));
        result
    }

    pub(super) fn exact_qualified_reference(&self, name: &str) -> bool {
        if !name.contains('.') {
            return false;
        }
        self.namespaces.keys().any(|package_name| {
            package_name != "<default>"
                && name.starts_with(package_name)
                && name.as_bytes().get(package_name.len()) == Some(&b'.')
        })
    }
}

pub(super) fn candidate_qualified_names(
    name: &str,
    lexical_owner: &str,
    context: &ResolutionContext,
) -> Vec<String> {
    let mut candidates = BTreeSet::new();
    let mut add = |candidate: String| {
        if !candidate.is_empty() {
            candidates.insert(candidate);
        }
    };
    if context.package_name.is_empty() {
        add(name.to_owned());
    } else {
        add(format!("{}.{name}", context.package_name));
    }
    let mut scope = lexical_owner;
    while !scope.is_empty() && scope != context.package_name {
        add(format!("{scope}.{name}"));
        match scope.rfind('.') {
            Some(cut) => scope = &scope[..cut],
            None => break,
        }
    }
    let (first, suffix) = match name.find('.') {
        Some(dot) => (&name[..dot], &name[dot..]),
        None => (name, ""),
    };
    for imported in &context.explicit_imports {
        if simple_name(imported) == first {
            add(format!("{imported}{suffix}"));
        }
    }
    for imported in &context.wildcard_imports {
        add(format!("{imported}.{name}"));
    }
    candidates.into_iter().collect()
}

fn relationship_sort_key(
    evidence: &RelationshipEvidence,
) -> (String, u64, u64, String, &str, String) {
    let (line, col) = evidence
        .span
        .as_ref()
        .map_or((0, 0), |s| (s.start_line, s.start_column));
    (
        evidence.owner.clone(),
        line,
        col,
        evidence.source.clone(),
        evidence.relation,
        evidence.expression.clone(),
    )
}
