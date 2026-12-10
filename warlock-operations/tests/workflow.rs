use std::collections::BTreeSet;
use std::fs;
use std::sync::Arc;

use serde_json::{Value, json};
use warlock_operations::{Configuration, Workspace, catalog, help, skills};

fn call(ws: &Arc<Workspace>, name: &str, args: Value) -> Value {
    ws.prepare(name, &args)
        .unwrap_or_else(|error| panic!("{name} prepare: {error}"))
        .execute(true)
        .unwrap_or_else(|error| panic!("{name} execute: {error}"))
}

#[test]
fn full_catalog_validates_and_exposes_five_skill_topics() {
    let names = catalog()
        .iter()
        .map(|op| op.name.as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(names.len(), 58);
    assert!(!names.contains("warlock_pitlord_docs"));
    assert_eq!(skills().len(), 5);
    for op in catalog() {
        let spec = help(&json!({"topic":op.name})).unwrap();
        assert_eq!(spec["input_schema"], op.input_schema);
        assert_eq!(spec["input_schema"]["additionalProperties"], false);
    }
}

#[test]
fn native_index_graph_refactor_and_policy_workflow() {
    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path().join("repo");
    let profile = fixture.path().join("profile");
    let bundle = fixture.path().join("bundle");
    let entry = repo.join("src/lib.rs");
    fs::create_dir_all(repo.join("src")).unwrap();
    fs::create_dir_all(&profile).unwrap();
    fs::create_dir_all(bundle.join("adapters")).unwrap();
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"warlock-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    fs::write(
        &entry,
        "mod worker;\npub fn route() -> i32 { worker::respond() }\n",
    )
    .unwrap();
    fs::write(
        repo.join("src/worker.rs"),
        "pub fn respond() -> i32 { 200 }\n",
    )
    .unwrap();
    let ws = Workspace::open(
        &repo,
        &profile,
        Configuration {
            bundle: Some(bundle),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(call(&ws, "warlock_status", json!({}))["state"]["lexicon"].is_null());
    let init = || {
        ws.prepare("warlock_lexicon_init", &json!({"languages":["rust"]}))
            .unwrap()
    };
    assert!(init().approval().is_some());
    assert_eq!(init().execute(false).unwrap_err().code, "approval_required");
    assert!(!repo.join(".lexicon").exists());

    let setup = init().execute(true).unwrap();
    assert_eq!(setup["state"]["graph_matches_lexicon"], true, "{setup}");
    let before = &setup["state"]["arcana"];
    let facts = call(
        &ws,
        "warlock_lexicon_find",
        json!({"query":"respond","snapshot":before}),
    );
    assert_eq!(facts["result"][0]["path"], "src/worker.rs");
    let owner = |name| {
        call(&ws, "warlock_arcana_resolve_symbol", json!({"name":name}))["result"]["nodes"][0]["node_id"].clone()
    };
    let worker = owner("respond");
    let route = owner("route");
    let chain = call(
        &ws,
        "warlock_arcana_shortest_call_chain",
        json!({
            "snapshot": before, "from_node_id": route, "to_node_id": worker,
        }),
    );
    assert_eq!(chain["result"]["found"], true, "{chain}");
    for (tool, args) in [
        ("stats", json!({})),
        ("search_nodes", json!({"query":"route"})),
        ("resolve_file", json!({"path":"src/lib.rs"})),
        ("list_nodes", json!({"limit":3})),
        ("export_graph", json!({"limit":3})),
        (
            "neighbors",
            json!({"snapshot":before,"node_id":worker,"direction":"incoming"}),
        ),
        (
            "paths",
            json!({"snapshot":before,"from_node_id":route,"to_node_id":worker}),
        ),
        (
            "reachability",
            json!({"snapshot":before,"entry_node_ids":[route]}),
        ),
        ("impact", json!({"snapshot":before,"node_id":worker})),
        (
            "dead_symbols",
            json!({"snapshot":before,"entry_node_ids":[route]}),
        ),
        (
            "operational_role",
            json!({"snapshot":before,"node_id":worker}),
        ),
        ("architecture_summary", json!({})),
        ("unresolved", json!({})),
    ] {
        let result = call(&ws, &format!("warlock_arcana_{tool}"), args);
        assert_eq!(result["snapshot"], *before);
    }
    for tool in ["show", "refs", "calls"] {
        let result = call(
            &ws,
            &format!("warlock_lexicon_{tool}"),
            json!({"selector":"respond","snapshot":before}),
        );
        assert_eq!(result["snapshot"], *before);
    }
    call(&ws, "warlock_pitlord_inspect", json!({}));
    call(&ws, "warlock_pitlord_scan", json!({}));
    call(&ws, "warlock_pitlord_schema", json!({"kind":"policy"}));
    let clippy = ws
        .prepare("warlock_pitlord_scan", &json!({"analyzers":["all"]}))
        .unwrap();
    assert!(clippy.approval().is_some());
    assert_eq!(clippy.execute(false).unwrap_err().code, "approval_required");
    let graph_caps = call(&ws, "warlock_arcana_capabilities", json!({}));
    for name in graph_caps["result"]["operations"].as_array().unwrap() {
        assert!(
            catalog()
                .iter()
                .any(|op| op.name == format!("warlock_arcana_{}", name.as_str().unwrap()))
        );
    }
    assert_eq!(
        ws.prepare("warlock_arcana_stats", &json!({"unrecognized": 3}))
            .err()
            .unwrap()
            .code,
        "invalid_arguments"
    );

    let policy = json!({"version": 1, "areas": [{"id":"entry","paths":["src/lib.rs"]}],
        "rules":[{"id":"missing-doc","type":"require_path","path":"README.md"}]});
    let save = json!({"kind":"policy","path":"policy.json","document":policy});
    let candidate = ws.prepare("warlock_pitlord_save", &save).unwrap();
    assert_eq!(candidate.approval().unwrap()["candidate"], policy);
    fs::write(repo.join("policy.json"), b"{}").unwrap();
    assert_eq!(
        candidate.execute(true).unwrap_err().code,
        "changed_destination"
    );
    fs::remove_file(repo.join("policy.json")).unwrap();
    call(&ws, "warlock_pitlord_save", save);
    call(
        &ws,
        "warlock_pitlord_validate",
        json!({"kind":"policy","path":"policy.json"}),
    );
    call(
        &ws,
        "warlock_pitlord_analyze",
        json!({"policy":"policy.json"}),
    );
    let baseline = call(
        &ws,
        "warlock_pitlord_baseline",
        json!({"policy":"policy.json"}),
    );
    call(
        &ws,
        "warlock_pitlord_save",
        json!({"kind":"baseline","path":"baseline.json","document":baseline["result"]}),
    );
    let gate = call(
        &ws,
        "warlock_pitlord_check",
        json!({"policy":"policy.json","save_report":true,"format":"sarif"}),
    );
    assert_eq!(gate["passed"], false);
    assert_eq!(gate["result"]["version"], "2.1.0");
    assert!(std::path::Path::new(gate["artifact"]["path"].as_str().unwrap()).is_file());

    fs::write(&entry, "pub fn route() -> i32 { 200 }\n").unwrap();
    let after = call(&ws, "warlock_lexicon_scan", json!({}));
    assert_eq!(after["state"]["graph_matches_lexicon"], true, "{after}");
    assert_ne!(after["state"]["arcana"], *before);
    let diff = call(&ws, "warlock_arcana_diff", json!({"other_snapshot":before}));
    assert_eq!(diff["snapshot"], after["state"]["arcana"]);
    call(
        &ws,
        "warlock_pitlord_diff",
        json!({"policy":"policy.json","before":before}),
    );

    let facts = call(&ws, "warlock_lexicon_export", json!({"languages":["rust"]}));
    assert!(
        facts["files"]
            .as_array()
            .is_some_and(|files| !files.is_empty())
    );
    let imported = call(
        &ws,
        "warlock_arcana_import_facts",
        json!({"facts":facts["files"][0]["id"]}),
    );
    let stats = call(
        &ws,
        "warlock_arcana_stats",
        json!({"snapshot":imported["snapshot"]}),
    );
    assert_eq!(stats["snapshot"], imported["snapshot"]);
    let benchmark = call(
        &ws,
        "warlock_arcana_benchmark",
        json!({"queries":3,"samples":1}),
    );
    assert!(std::path::Path::new(benchmark["artifact"]["path"].as_str().unwrap()).is_file());
    let consumers = call(&ws, "warlock_lexicon_consumer_list", json!({}));
    assert_eq!(consumers["consumers"], json!([]));
    call(&ws, "warlock_lexicon_languages", json!({}));
    let watch = call(&ws, "warlock_lexicon_watch_start", json!({}));
    assert_eq!(watch["running"], true);
    call(&ws, "warlock_lexicon_watch_stop", json!({}));
    assert_eq!(
        call(&ws, "warlock_lexicon_watch_status", json!({}))["running"],
        false
    );
    let before_gc = call(&ws, "warlock_lexicon_gc_preview", json!({"retain":5}));
    call(
        &ws,
        "warlock_lexicon_gc_apply",
        json!({"retain":5,"preview":before_gc["preview"]}),
    );
}
