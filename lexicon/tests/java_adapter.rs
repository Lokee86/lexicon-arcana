mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use lexicon::{
    AdapterHost, AdapterRequest, Analysis, EdgeRecord, FactRecord, Lexicon, NodeRecord,
    UnresolvedRecord, node_id,
};
use serde_json::Value;
use support::TestDirectory;

fn fixture_dir(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("adapters")
        .join("java")
        .join("testdata")
        .join(name)
}

fn analyze(repository: &Path) -> Analysis {
    let adapters = TestDirectory::new("java-adapters");
    let host = AdapterHost::new(&adapters.path);
    host.analyze(&AdapterRequest {
        language: "java".into(),
        repository: repository.to_path_buf(),
        ..Default::default()
    })
    .unwrap()
}

fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let src_path = entry.path();
        let dst_path = destination.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&src_path, &dst_path);
        } else {
            fs::copy(&src_path, &dst_path).unwrap();
        }
    }
}

fn node_index(records: &[FactRecord]) -> BTreeMap<&str, &NodeRecord> {
    records
        .iter()
        .filter_map(|record| match record {
            FactRecord::Node(node) => Some((node.qualified_name.as_str(), node)),
            _ => None,
        })
        .collect()
}

fn assert_all_endpoints(records: &[FactRecord]) {
    let ids: BTreeSet<&str> = records
        .iter()
        .filter_map(|record| match record {
            FactRecord::Node(node) => Some(node.id.as_str()),
            _ => None,
        })
        .collect();
    for record in records {
        match record {
            FactRecord::Edge(edge) => {
                assert!(
                    ids.contains(edge.source.as_str()),
                    "missing edge source {edge:?}"
                );
                assert!(
                    ids.contains(edge.target.as_str()),
                    "missing edge target {edge:?}"
                );
            }
            FactRecord::Unresolved(item) => {
                assert!(
                    ids.contains(item.source.as_str()),
                    "missing unresolved source {item:?}"
                );
            }
            FactRecord::Node(_) => {}
        }
    }
}

fn attr<'a>(attrs: &'a Option<Value>, key: &str) -> Option<&'a Value> {
    attrs.as_ref()?.as_object()?.get(key)
}

fn assert_declaration(
    nodes: &BTreeMap<&str, &NodeRecord>,
    qname: &str,
    kind: &str,
    declaration_kind: &str,
) {
    let node = nodes
        .get(qname)
        .unwrap_or_else(|| panic!("missing declaration {qname}"));
    assert_eq!(node.kind, kind, "declaration {qname} kind");
    assert_eq!(
        attr(&node.attributes, "declaration_kind").and_then(Value::as_str),
        Some(declaration_kind),
        "declaration {qname} declaration_kind"
    );
}

fn assert_edge(
    records: &[FactRecord],
    nodes: &BTreeMap<&str, &NodeRecord>,
    source_qname: &str,
    target_qname: &str,
    relation: &str,
) {
    let source = nodes
        .get(source_qname)
        .unwrap_or_else(|| panic!("missing source {source_qname}"));
    let target = nodes
        .get(target_qname)
        .unwrap_or_else(|| panic!("missing target {target_qname}"));
    assert!(
        records.iter().any(|record| matches!(
            record,
            FactRecord::Edge(EdgeRecord { source: s, target: t, relation: r, .. })
                if s == &source.id && t == &target.id && r == relation
        )),
        "missing {relation} edge {source_qname} -> {target_qname}"
    );
}

fn assert_no_edge(
    records: &[FactRecord],
    nodes: &BTreeMap<&str, &NodeRecord>,
    source_qname: &str,
    target_qname: &str,
    relation: &str,
) {
    let source = nodes.get(source_qname);
    let target = nodes.get(target_qname);
    if let (Some(source), Some(target)) = (source, target) {
        assert!(
            !records.iter().any(|record| matches!(
                record,
                FactRecord::Edge(EdgeRecord { source: s, target: t, relation: r, .. })
                    if s == &source.id && t == &target.id && r == relation
            )),
            "unexpected {relation} edge {source_qname} -> {target_qname}"
        );
    }
}

fn assert_named_edge(
    records: &[FactRecord],
    nodes: &BTreeMap<&str, &NodeRecord>,
    source_qname: &str,
    target_qname: &str,
    relation: &str,
    attr_key: &str,
    attr_val: &str,
) {
    let source = nodes
        .get(source_qname)
        .unwrap_or_else(|| panic!("missing source {source_qname}"));
    let target = nodes
        .get(target_qname)
        .unwrap_or_else(|| panic!("missing target {target_qname}"));
    assert!(
        records.iter().any(|record| matches!(
            record,
            FactRecord::Edge(edge)
                if edge.source == source.id
                    && edge.target == target.id
                    && edge.relation == relation
                    && attr(&edge.attributes, attr_key).and_then(Value::as_str) == Some(attr_val)
        )),
        "missing {relation} edge {source_qname} -> {target_qname} ({attr_key}={attr_val})"
    );
}

fn assert_named_unresolved(
    records: &[FactRecord],
    nodes: &BTreeMap<&str, &NodeRecord>,
    source_qname: &str,
    relation: &str,
    expression: &str,
    reason: &str,
    candidate_count: Option<u64>,
) {
    let source = nodes
        .get(source_qname)
        .unwrap_or_else(|| panic!("missing source {source_qname}"));
    assert!(
        records.iter().any(|record| matches!(
            record,
            FactRecord::Unresolved(item)
                if item.source == source.id
                    && item.relation == relation
                    && item.expression == expression
                    && item.reason == reason
                    && candidate_count.is_none_or(|c| {
                        attr(&item.attributes, "candidate_count").and_then(Value::as_u64) == Some(c)
                    })
        )),
        "missing unresolved {source_qname} {relation} {expression:?} ({reason})"
    );
}

fn assert_no_unresolved(
    records: &[FactRecord],
    nodes: &BTreeMap<&str, &NodeRecord>,
    source_qname: &str,
    relation: &str,
    expression: &str,
) {
    let source = nodes
        .get(source_qname)
        .unwrap_or_else(|| panic!("missing source {source_qname}"));
    assert!(
        !records.iter().any(|record| matches!(
            record,
            FactRecord::Unresolved(item)
                if item.source == source.id
                    && item.relation == relation
                    && item.expression == expression
        )),
        "unexpected unresolved {source_qname} {relation} {expression:?}"
    );
}

#[test]
fn java_foundation_declarations_imports_containment_and_determinism() {
    let fixture = fixture_dir("foundation");
    let analysis = analyze(&fixture);
    assert_eq!(analysis.header.language, "java");
    assert_eq!(analysis.header.schema_version, 1);

    let nodes = node_index(&analysis.records);
    assert_declaration(&nodes, "com.acme.Service", "type", "class");
    assert_declaration(&nodes, "com.acme.Worker", "interface", "interface");
    assert_declaration(&nodes, "com.acme.Mode", "type", "enum");
    assert_declaration(&nodes, "com.acme.Result", "type", "record");
    assert_declaration(&nodes, "com.acme.Marker", "interface", "annotation");
    assert_declaration(
        &nodes,
        "com.acme.Service.<init>(Helper)",
        "constructor",
        "constructor",
    );
    assert_declaration(
        &nodes,
        "com.acme.Result.<init>(String,int)",
        "constructor",
        "compact-constructor",
    );
    assert_declaration(
        &nodes,
        "com.acme.Service.execute(String,int...)",
        "method",
        "method",
    );
    assert_declaration(&nodes, "com.acme.Service.helper", "field", "field");
    assert_declaration(&nodes, "com.acme.Service.count", "field", "field");
    assert_declaration(&nodes, "com.acme.Service.limit", "field", "field");
    assert_declaration(&nodes, "com.acme.Result.value", "field", "record-component");
    assert_declaration(&nodes, "com.acme.Result.count", "field", "record-component");
    assert_declaration(&nodes, "com.acme.Service.Nested", "type", "class");

    let param_names: BTreeSet<&str> = nodes
        .values()
        .filter(|node| node.kind == "parameter")
        .map(|node| node.name.as_str())
        .collect();
    for expected in ["helper", "input", "retries", "value"] {
        assert!(
            param_names.contains(expected),
            "missing parameter {expected}"
        );
    }

    assert_all_endpoints(&analysis.records);
    assert_edge(
        &analysis.records,
        &nodes,
        "com.acme.Service",
        "com.acme.Service.execute(String,int...)",
        "contains",
    );
    assert_edge(
        &analysis.records,
        &nodes,
        "com.acme.Service.execute(String,int...)",
        "com.acme.Service.execute(String,int...)#parameter:0:input",
        "contains",
    );
    assert_edge(
        &analysis.records,
        &nodes,
        "com.acme.Service",
        "com.acme.Service.Nested",
        "contains",
    );

    // Imports
    for target_qname in [
        "com.acme.support.Helper",
        "com.acme.support.Helper.DEFAULT_NAME",
        "com.acme.support",
    ] {
        let target = nodes[target_qname];
        assert!(
            analysis.records.iter().any(|record| matches!(
                record,
                FactRecord::Edge(edge) if edge.relation == "imports" && edge.target == target.id
            )),
            "missing imports edge to {target_qname}"
        );
    }
    assert!(analysis.records.iter().any(|record| matches!(
        record,
        FactRecord::Unresolved(UnresolvedRecord { relation, expression, reason, .. })
            if relation == "imports" && expression == "import java.util.List;" && reason == "external-target"
    )));
    assert!(analysis.records.iter().any(|record| matches!(
        record,
        FactRecord::Unresolved(UnresolvedRecord { relation, reason, owner, .. })
            if relation == "defines"
                && reason == "unsupported-form"
                && owner.as_deref() == Some("src/main/java/com/acme/broken/Broken.java")
    )));

    // Normalized paths, vendor exclusions, and exact v1 SHA-256 identity
    for node in nodes.values() {
        assert!(!node.path.contains('\\'), "unnormalized path {}", node.path);
        assert!(
            !node.path.contains("vendor") && node.name != "IgnoredVendorSource",
            "excluded vendor source emitted: {node:?}"
        );
    }
    assert_eq!(
        nodes["com.acme.Service"].id,
        node_id("java", "type", "com.acme.Service")
    );

    // Determinism & checkout independence
    let repeat = analyze(&fixture);
    assert_eq!(analysis, repeat);
    let temp = TestDirectory::new("java-checkout-indep");
    let left = temp.path.join("left").join("foundation");
    let right = temp.path.join("right").join("foundation");
    copy_tree(&fixture, &left);
    copy_tree(&fixture, &right);
    assert_eq!(analyze(&left), analyze(&right));
}

#[test]
fn java_maven_and_gradle_dependencies_match_contract() {
    let fixture = fixture_dir("dependencies");
    let analysis = analyze(&fixture);
    let nodes = node_index(&analysis.records);
    assert_all_endpoints(&analysis.records);
    assert!(nodes.contains_key("demo.App"));

    let expected_edges = [
        (
            "org.slf4j:slf4j-api",
            "pom.xml",
            "compile",
            "2.0.13",
            "runtime",
            2usize,
        ),
        ("junit:junit", "pom.xml", "test", "4.13.2", "test", 1),
        (
            "org.example:optional-tool",
            "pom.xml",
            "compile",
            "",
            "optional",
            1,
        ),
        (
            "com.google.guava:guava",
            "groovy/build.gradle",
            "implementation",
            "33.2.1-jre",
            "runtime",
            2,
        ),
        (
            "org.apache.commons:commons-lang3",
            "groovy/build.gradle",
            "implementation",
            "3.14.0",
            "runtime",
            1,
        ),
        (
            "com.squareup.okio:okio",
            "groovy/build.gradle",
            "api",
            "3.9.0",
            "runtime",
            1,
        ),
        (
            "org.jetbrains:annotations",
            "groovy/build.gradle",
            "compileOnly",
            "24.1.0",
            "build",
            1,
        ),
        (
            "ch.qos.logback:logback-classic",
            "groovy/build.gradle",
            "runtimeOnly",
            "1.5.6",
            "runtime",
            1,
        ),
        (
            "org.junit.jupiter:junit-jupiter",
            "groovy/build.gradle",
            "testImplementation",
            "5.10.2",
            "test",
            1,
        ),
        (
            "io.ktor:ktor-server-core",
            "kotlin/build.gradle.kts",
            "implementation",
            "2.3.11",
            "runtime",
            1,
        ),
        (
            "io.ktor:ktor-server-test-host",
            "kotlin/build.gradle.kts",
            "api",
            "2.3.11",
            "runtime",
            1,
        ),
        (
            "javax.servlet:javax.servlet-api",
            "kotlin/build.gradle.kts",
            "compileOnly",
            "4.0.1",
            "build",
            1,
        ),
        (
            "org.postgresql:postgresql",
            "kotlin/build.gradle.kts",
            "runtimeOnly",
            "42.7.3",
            "runtime",
            1,
        ),
        (
            "org.assertj:assertj-core",
            "kotlin/build.gradle.kts",
            "testImplementation",
            "3.26.0",
            "test",
            1,
        ),
        (
            "com.google.dagger:dagger-compiler",
            "groovy/build.gradle",
            "kapt",
            "2.51.1",
            "build",
            1,
        ),
        (
            "com.google.dagger:dagger-compiler",
            "kotlin/build.gradle.kts",
            "kapt",
            "2.51.1",
            "build",
            1,
        ),
    ];

    for (coord, manifest, cfg, constraint, category, count) in expected_edges {
        let target_key = format!("dependency:maven:{coord}");
        let source_key = format!("build-module:{manifest}");
        let target = nodes
            .get(target_key.as_str())
            .unwrap_or_else(|| panic!("missing dep node {coord}"));
        assert_eq!(
            target.path,
            format!("@dependencies/maven/{}", coord.replace(':', "/"))
        );
        let source = nodes[source_key.as_str()];
        let matches = analysis
            .records
            .iter()
            .filter(|record| matches!(
                record,
                FactRecord::Edge(edge)
                    if edge.relation == "depends-on"
                        && edge.source == source.id
                        && edge.target == target.id
                        && attr(&edge.attributes, "manifest").and_then(Value::as_str) == Some(manifest)
                        && attr(&edge.attributes, "configuration").and_then(Value::as_str) == Some(cfg)
                        && attr(&edge.attributes, "constraint").and_then(Value::as_str) == Some(constraint)
                        && attr(&edge.attributes, "category").and_then(Value::as_str) == Some(category)
            ))
            .count();
        assert_eq!(matches, count, "dep edge {coord} in {manifest}");
    }

    for (manifest, expr, cfg) in [
        ("pom.xml", "${revision}", "compile"),
        ("groovy/build.gradle", "libs.guava", "implementation"),
        ("groovy/build.gradle", "$version", "implementation"),
        (
            "groovy/build.gradle",
            "project(\":local\")",
            "implementation",
        ),
        ("groovy/build.gradle", "platform(", "implementation"),
        (
            "kotlin/build.gradle.kts",
            "libs.ktor.server.core",
            "implementation",
        ),
        ("kotlin/build.gradle.kts", "${property", "implementation"),
        (
            "kotlin/build.gradle.kts",
            "project(\":shared\")",
            "implementation",
        ),
    ] {
        assert!(
            analysis.records.iter().any(|record| matches!(
                record,
                FactRecord::Unresolved(item)
                    if item.relation == "depends-on"
                        && item.reason == "unsupported-form"
                        && item.owner.as_deref() == Some(manifest)
                        && item.expression.contains(expr)
                        && attr(&item.attributes, "configuration").and_then(Value::as_str) == Some(cfg)
            )),
            "missing unsupported dep {expr} in {manifest}"
        );
    }

    let serialized = format!("{:?}", analysis.records);
    for forbidden in [
        "ignored:managed-bom",
        "ignored:profile-only",
        "ignored:plugin-helper",
        "ignored:commented",
        "ignored:string",
        "ignored:commented-kts",
        "ignored:string-kts",
        "vendor/",
        "build/build.gradle",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "forbidden token emitted: {forbidden}"
        );
    }
}

#[test]
fn java_relationships_resolve_local_ambiguous_and_external_targets() {
    let fixture = fixture_dir("relationships");
    let analysis = analyze(&fixture);
    let nodes = node_index(&analysis.records);
    assert_all_endpoints(&analysis.records);

    assert_named_edge(
        &analysis.records,
        &nodes,
        "demo.app.Positive",
        "demo.base.ImportedBase",
        "extends",
        "clause",
        "extends",
    );
    assert_named_edge(
        &analysis.records,
        &nodes,
        "demo.app.Positive",
        "demo.api.Contract",
        "implements",
        "clause",
        "implements",
    );
    assert_named_edge(
        &analysis.records,
        &nodes,
        "demo.app.SameChild",
        "demo.app.SameBase",
        "extends",
        "clause",
        "extends",
    );
    assert_named_edge(
        &analysis.records,
        &nodes,
        "demo.app.QualifiedChild",
        "demo.base.QualifiedBase",
        "extends",
        "clause",
        "extends",
    );
    assert_named_edge(
        &analysis.records,
        &nodes,
        "demo.app.Positive.WildChild",
        "demo.wild.WildBase",
        "extends",
        "clause",
        "extends",
    );
    assert_named_edge(
        &analysis.records,
        &nodes,
        "demo.nested.Outer.Child",
        "demo.nested.Outer.NestedBase",
        "extends",
        "clause",
        "extends",
    );
    assert_named_edge(
        &analysis.records,
        &nodes,
        "demo.api.Combined",
        "demo.api.ParentOne",
        "extends",
        "clause",
        "extends",
    );
    assert_named_edge(
        &analysis.records,
        &nodes,
        "demo.api.Combined",
        "demo.api.ParentTwo",
        "extends",
        "clause",
        "extends",
    );
    assert_named_edge(
        &analysis.records,
        &nodes,
        "demo.sealed.Circle",
        "demo.sealed.Shape",
        "implements",
        "clause",
        "implements",
    );
    assert_named_edge(
        &analysis.records,
        &nodes,
        "demo.sealed.Shape",
        "demo.sealed.Circle",
        "references",
        "role",
        "permitted-subtype",
    );

    for source in [
        "demo.app.Positive",
        "demo.app.Positive.<init>()",
        "demo.app.Positive.value",
        "demo.app.Positive.apply(String)",
        "demo.app.Positive.apply(String)#parameter:0:input",
        "demo.app.AnnotatedRecord.value",
    ] {
        assert_named_edge(
            &analysis.records,
            &nodes,
            source,
            "demo.api.ImportedAnnotation",
            "annotates",
            "expression",
            "@ImportedAnnotation",
        );
    }
    assert_named_edge(
        &analysis.records,
        &nodes,
        "demo.app.Positive.WildAnnotated",
        "demo.wild.WildAnnotation",
        "annotates",
        "expression",
        "@WildAnnotation",
    );
    assert_named_edge(
        &analysis.records,
        &nodes,
        "demo.nested.Outer.Child",
        "demo.nested.Outer.NestedAnnotation",
        "annotates",
        "expression",
        "@NestedAnnotation",
    );

    assert_named_unresolved(
        &analysis.records,
        &nodes,
        "demo.ambiguous.Ambiguous",
        "extends",
        "Twin",
        "ambiguous-target",
        Some(2),
    );
    assert_named_unresolved(
        &analysis.records,
        &nodes,
        "demo.ambiguous.Ambiguous",
        "annotates",
        "@Tag",
        "ambiguous-target",
        Some(2),
    );
    assert_named_unresolved(
        &analysis.records,
        &nodes,
        "demo.external.External",
        "extends",
        "vendor.ExternalBase",
        "external-target",
        None,
    );
    assert_named_unresolved(
        &analysis.records,
        &nodes,
        "demo.external.External",
        "implements",
        "vendor.ExternalContract",
        "external-target",
        None,
    );
    assert_named_unresolved(
        &analysis.records,
        &nodes,
        "demo.external.External",
        "annotates",
        "@vendor.ExternalAnnotation",
        "external-target",
        None,
    );
    assert_named_unresolved(
        &analysis.records,
        &nodes,
        "demo.sealed.Shape",
        "references",
        "missing.ExternalShape",
        "external-target",
        None,
    );
}

#[test]
fn java_runtime_calls_receivers_overloads_overrides_and_dataflow() {
    let fixture = fixture_dir("runtime");
    let analysis = analyze(&fixture);
    let nodes = node_index(&analysis.records);
    assert_all_endpoints(&analysis.records);

    let caller = "demo.runtime.RuntimeSlice.exercise(int,ExternalReceiver)";
    for target in [
        "demo.runtime.RuntimeSlice.definite(int)",
        "demo.runtime.RuntimeSlice.overloaded(int)",
        "demo.runtime.Helper.staticCall(int)",
        "demo.runtime.Helper.<init>(int)",
        "demo.runtime.Choice.<init>(int)",
        "demo.runtime.RuntimeSlice.<init>(int)",
    ] {
        assert_edge(&analysis.records, &nodes, caller, target, "calls");
    }
    for target in [
        "demo.runtime.RuntimeSlice.overloaded(String)",
        "demo.runtime.Choice.<init>(String)",
    ] {
        assert_no_edge(&analysis.records, &nodes, caller, target, "possible-calls");
    }
    assert_named_unresolved(
        &analysis.records,
        &nodes,
        caller,
        "calls",
        "external.run()",
        "external-target",
        None,
    );
    assert_named_unresolved(
        &analysis.records,
        &nodes,
        caller,
        "calls",
        "missing(value)",
        "dynamic-target",
        None,
    );
    assert_named_unresolved(
        &analysis.records,
        &nodes,
        caller,
        "calls",
        "vendor.External.staticCall()",
        "external-target",
        None,
    );
    assert_named_unresolved(
        &analysis.records,
        &nodes,
        caller,
        "calls",
        "new vendor.External(value)",
        "external-target",
        None,
    );

    // Typed receivers, inheritance, scoping, and static fallback
    let target = "demo.receivers.ReceiverTarget.unique(int)";
    let param_caller = "demo.receivers.ReceiverCalls.parameter(ReceiverTarget)";
    assert_edge(&analysis.records, &nodes, param_caller, target, "calls");
    assert_edge(
        &analysis.records,
        &nodes,
        param_caller,
        "demo.receivers.ReceiverBase.inherited()",
        "calls",
    );
    assert_no_unresolved(
        &analysis.records,
        &nodes,
        param_caller,
        "calls",
        "receiver.inherited()",
    );
    assert_edge(
        &analysis.records,
        &nodes,
        "demo.receivers.ReceiverCalls.local()",
        target,
        "calls",
    );
    let overloaded_caller = "demo.receivers.ReceiverCalls.overloaded(ReceiverTarget)";
    assert_edge(
        &analysis.records,
        &nodes,
        overloaded_caller,
        "demo.receivers.ReceiverTarget.overloaded(int)",
        "calls",
    );
    assert_no_edge(
        &analysis.records,
        &nodes,
        overloaded_caller,
        "demo.receivers.ReceiverTarget.overloaded(String)",
        "possible-calls",
    );

    assert_named_unresolved(
        &analysis.records,
        &nodes,
        "demo.receivers.ReceiverCalls.external(vendor.External)",
        "calls",
        "receiver.run()",
        "external-target",
        None,
    );
    assert_named_unresolved(
        &analysis.records,
        &nodes,
        "demo.receivers.ReceiverCalls.ambiguous(SharedReceiver)",
        "calls",
        "receiver.run()",
        "ambiguous-target",
        None,
    );

    let scope = "demo.receivers.ReceiverCalls.scope()";
    assert_edge(&analysis.records, &nodes, scope, target, "calls");
    assert_named_unresolved(
        &analysis.records,
        &nodes,
        scope,
        "calls",
        "future.unique(1)",
        "dynamic-target",
        None,
    );
    assert_named_unresolved(
        &analysis.records,
        &nodes,
        scope,
        "calls",
        "inner.unique(1)",
        "dynamic-target",
        None,
    );
    assert_edge(
        &analysis.records,
        &nodes,
        scope,
        "demo.receivers.ReceiverTarget.staticOnly()",
        "calls",
    );
    assert_no_unresolved(
        &analysis.records,
        &nodes,
        scope,
        "calls",
        "ReceiverTarget.staticOnly()",
    );
    assert_named_unresolved(
        &analysis.records,
        &nodes,
        scope,
        "calls",
        "unique(1)",
        "dynamic-target",
        None,
    );
    assert_named_unresolved(
        &analysis.records,
        &nodes,
        scope,
        "calls",
        "unknown.unique(1)",
        "dynamic-target",
        None,
    );

    // Conservative overload ranking on JsonWriterLike + PairTarget
    let value_types = [
        "Boolean",
        "Number",
        "ReceiverTarget",
        "String",
        "boolean",
        "char",
        "double",
        "float",
        "long",
    ];
    for (overload_caller, expected_type) in [
        (
            "demo.receivers.OverloadCalls.booleanLiteral(JsonWriterLike)",
            "boolean",
        ),
        (
            "demo.receivers.OverloadCalls.charLiteral(JsonWriterLike)",
            "char",
        ),
        (
            "demo.receivers.OverloadCalls.floatLiteral(JsonWriterLike)",
            "float",
        ),
        (
            "demo.receivers.OverloadCalls.floatingLiteral(JsonWriterLike)",
            "double",
        ),
        (
            "demo.receivers.OverloadCalls.integralLiteral(JsonWriterLike)",
            "long",
        ),
        (
            "demo.receivers.OverloadCalls.stringLiteral(JsonWriterLike)",
            "String",
        ),
        (
            "demo.receivers.OverloadCalls.typedBoolean(JsonWriterLike,Boolean)",
            "Boolean",
        ),
        (
            "demo.receivers.OverloadCalls.typedLocal(JsonWriterLike)",
            "long",
        ),
        (
            "demo.receivers.OverloadCalls.typedRepositoryType(JsonWriterLike,ReceiverTarget)",
            "ReceiverTarget",
        ),
        (
            "demo.receivers.OverloadCalls.typedString(JsonWriterLike,String)",
            "String",
        ),
    ] {
        for cand in value_types {
            let target_qname = format!("demo.receivers.JsonWriterLike.value({cand})");
            if cand == expected_type {
                assert_edge(
                    &analysis.records,
                    &nodes,
                    overload_caller,
                    &target_qname,
                    "calls",
                );
                assert_no_edge(
                    &analysis.records,
                    &nodes,
                    overload_caller,
                    &target_qname,
                    "possible-calls",
                );
            } else {
                assert_no_edge(
                    &analysis.records,
                    &nodes,
                    overload_caller,
                    &target_qname,
                    "calls",
                );
                assert_no_edge(
                    &analysis.records,
                    &nodes,
                    overload_caller,
                    &target_qname,
                    "possible-calls",
                );
            }
        }
    }

    let null_caller = "demo.receivers.OverloadCalls.nullLiteral(JsonWriterLike)";
    for cand in ["Boolean", "Number", "ReceiverTarget", "String"] {
        assert_edge(
            &analysis.records,
            &nodes,
            null_caller,
            &format!("demo.receivers.JsonWriterLike.value({cand})"),
            "possible-calls",
        );
    }
    for cand in ["boolean", "char", "double", "float", "long"] {
        assert_no_edge(
            &analysis.records,
            &nodes,
            null_caller,
            &format!("demo.receivers.JsonWriterLike.value({cand})"),
            "possible-calls",
        );
    }

    let unknown_caller = "demo.receivers.OverloadCalls.unknownExpression(JsonWriterLike)";
    for cand in value_types {
        assert_edge(
            &analysis.records,
            &nodes,
            unknown_caller,
            &format!("demo.receivers.JsonWriterLike.value({cand})"),
            "possible-calls",
        );
    }

    let ambig_caller = "demo.receivers.OverloadCalls.ambiguousArguments(PairTarget,int,int)";
    assert_edge(
        &analysis.records,
        &nodes,
        ambig_caller,
        "demo.receivers.PairTarget.pair(int,long)",
        "possible-calls",
    );
    assert_edge(
        &analysis.records,
        &nodes,
        ambig_caller,
        "demo.receivers.PairTarget.pair(long,int)",
        "possible-calls",
    );

    // Constructor chaining & overrides
    assert_edge(
        &analysis.records,
        &nodes,
        "demo.runtime.RuntimeSlice.<init>()",
        "demo.runtime.RuntimeSlice.<init>(int)",
        "calls",
    );
    assert_edge(
        &analysis.records,
        &nodes,
        "demo.runtime.RuntimeSlice.<init>(int)",
        "demo.runtime.Base.<init>(int)",
        "calls",
    );
    assert_edge(
        &analysis.records,
        &nodes,
        "demo.runtime.RuntimeSlice.match(String)",
        "demo.runtime.Base.match(String)",
        "overrides",
    );
    assert_edge(
        &analysis.records,
        &nodes,
        "demo.runtime.RuntimeSlice.match(String)",
        "demo.runtime.Contract.match(String)",
        "overrides",
    );

    // Reads & writes + local shadow suppression + nested body isolation
    let param = format!("{caller}#parameter:0:value");
    for (rel, tgt) in [
        ("reads", "demo.runtime.RuntimeSlice.field"),
        ("writes", "demo.runtime.RuntimeSlice.field"),
        ("reads", param.as_str()),
        ("writes", param.as_str()),
        ("reads", "demo.runtime.Helper.shared"),
        ("writes", "demo.runtime.Helper.shared"),
    ] {
        assert_edge(&analysis.records, &nodes, caller, tgt, rel);
    }
    let shadow = "demo.runtime.RuntimeSlice.shadow(int)";
    assert_no_edge(
        &analysis.records,
        &nodes,
        shadow,
        "demo.runtime.RuntimeSlice.field",
        "reads",
    );
    assert_no_edge(
        &analysis.records,
        &nodes,
        shadow,
        "demo.runtime.RuntimeSlice.field",
        "writes",
    );
    assert_no_unresolved(&analysis.records, &nodes, shadow, "writes", "field");
    assert_no_edge(
        &analysis.records,
        &nodes,
        "demo.runtime.RuntimeSlice.nestedBodies()",
        "demo.runtime.RuntimeSlice.definite(int)",
        "calls",
    );
}

#[test]
fn java_var_field_receivers_static_imports_method_refs_and_incremental_scans() {
    let root = TestDirectory::new("java-extended-incremental");
    let repo = root.path.join("repo");
    let adapters = root.path.join("adapters");
    fs::create_dir_all(repo.join("src/demo")).unwrap();
    fs::create_dir_all(&adapters).unwrap();

    fs::write(
        repo.join("src/demo/Helper.java"),
        "package demo;\n\npublic class Helper {\n    public int compute(int x) { return x + 1; }\n    public static int util(int x) { return x * 2; }\n}\n",
    )
    .unwrap();
    fs::write(
        repo.join("src/demo/App.java"),
        "package demo;\n\nimport static demo.Helper.util;\nimport java.util.function.IntUnaryOperator;\n\npublic class App {\n    private final Helper helper = new Helper();\n\n    public int run(int x) {\n        var local = new Helper();\n        IntUnaryOperator fn = Helper::util;\n        return helper.compute(x) + this.helper.compute(x) + local.compute(x) + util(x);\n    }\n}\n",
    )
    .unwrap();

    let analysis = analyze(&repo);
    let nodes = node_index(&analysis.records);
    assert_all_endpoints(&analysis.records);
    let run = "demo.App.run(int)";
    assert_edge(
        &analysis.records,
        &nodes,
        run,
        "demo.Helper.compute(int)",
        "calls",
    );
    assert_edge(
        &analysis.records,
        &nodes,
        run,
        "demo.Helper.util(int)",
        "calls",
    );
    assert_edge(
        &analysis.records,
        &nodes,
        run,
        "demo.Helper.util(int)",
        "references",
    );
    assert_edge(
        &analysis.records,
        &nodes,
        "demo.App.helper",
        "demo.Helper",
        "references",
    );

    // Incremental scan: comment edit & adding a new parameterized method keep shared_object_id stable
    let languages = vec!["java".to_owned()];
    let (lex, _) =
        Lexicon::initialize_with_host_and_languages(&repo, AdapterHost::new(&adapters), &languages)
            .unwrap();
    let (_, before) = lex.store().current().unwrap();
    let before_shared = before.language("java").unwrap().shared_object_id.clone();
    let before_interstack = before
        .language("interstack")
        .unwrap()
        .shared_object_id
        .clone();

    fs::write(
        repo.join("src/demo/Helper.java"),
        "package demo;\n\npublic class Helper {\n    public int compute(int x) { return x + 1; }\n    public static int util(int x) { return x * 2; }\n}\n// trailing comment\n",
    )
    .unwrap();
    lex.scan().unwrap();
    let (_, after_comment) = lex.store().current().unwrap();
    assert_eq!(
        after_comment.language("java").unwrap().shared_object_id,
        before_shared
    );
    assert_eq!(
        after_comment
            .language("interstack")
            .unwrap()
            .shared_object_id,
        before_interstack
    );

    fs::write(
        repo.join("src/demo/Helper.java"),
        "package demo;\n\npublic class Helper {\n    public int compute(int x) { return x + 1; }\n    public static int util(int x) { return x * 2; }\n    public int extra(int a, String b) { return a; }\n}\n",
    )
    .unwrap();
    lex.scan().unwrap();
    let (_, after_method) = lex.store().current().unwrap();
    assert_eq!(
        after_method.language("java").unwrap().shared_object_id,
        before_shared
    );
}
