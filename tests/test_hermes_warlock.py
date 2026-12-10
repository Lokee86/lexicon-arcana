"""Exercise the portable Hermes package against a released Warlock bundle."""

import json
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from threading import Thread
import unittest

from mcp import ClientSession, StdioServerParameters, types
from mcp.client.stdio import stdio_client


ROOT = Path(__file__).resolve().parents[1]
PACKAGE = ROOT / "integrations" / "hermes"
BUNDLE = os.environ.get("WARLOCK_TEST_BUNDLE")
WARLOCK_VERSION = "0.4.0"


class BundlePin(unittest.TestCase):
    def test_rejects_wrong_bundle_before_startup(self):
        with tempfile.TemporaryDirectory(prefix="warlock-hermes-pin-") as temporary:
            root = Path(temporary)
            bundle, repo, data = (root / name for name in ("bundle", "repo", "profile"))
            for directory in (bundle, repo, data):
                directory.mkdir()
            (bundle / "VERSION").write_text("0.3.2\n", encoding="utf-8")
            result = subprocess.run(
                [sys.executable, str(PACKAGE / "launch.py")],
                env={**os.environ, "WARLOCK_HOME": str(bundle), "WARLOCK_REPO": str(repo),
                     "PLUGIN_DATA": str(data)},
                capture_output=True, text=True, timeout=15,
            )
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertEqual(result.stdout, "")
            self.assertIn(f"Warlock v{WARLOCK_VERSION} bundle", result.stderr)


class LocalEmbeddings(BaseHTTPRequestHandler):
    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.inputs.extend(request["input"])
        body = json.dumps({"data": [
            {"index": index, "embedding": [1.0] + [0.0] * 511}
            for index, _ in enumerate(request["input"])
        ]}).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, _fmt, *args):
        pass


@unittest.skipUnless(BUNDLE, "Set WARLOCK_TEST_BUNDLE to the extracted Warlock release.")
class HermesWarlockSmoke(unittest.IsolatedAsyncioTestCase):
    async def test_workflow_in_stock_mcp_client(self):
        with tempfile.TemporaryDirectory(prefix="warlock-hermes-test-") as temporary:
            directory = Path(temporary)
            repo = directory / "repo"
            data = directory / "profile"
            src = repo / "src"
            src.mkdir(parents=True)
            data.mkdir()
            (repo / "Cargo.toml").write_text(
                '[package]\nname = "warlock-fixture"\nversion = "0.1.0"\nedition = "2024"\n', encoding="utf-8",
            )
            entry = src / "lib.rs"
            entry.write_text("mod worker;\npub fn route() -> i32 { worker::respond() }\n", encoding="utf-8")
            (src / "worker.rs").write_text("pub fn respond() -> i32 { 200 }\n", encoding="utf-8")

            executable = Path(BUNDLE) / "bin" / ("lexicon.exe" if os.name == "nt" else "lexicon")
            preset_file = directory / "presets.json"
            preset_file.write_text(json.dumps({
                "version-probe": {"command": str(executable.resolve()), "args": ["version"], "timeout_seconds": 60},
            }), encoding="utf-8")
            endpoint = ThreadingHTTPServer(("127.0.0.1", 0), LocalEmbeddings)
            endpoint.inputs = []
            web = Thread(target=endpoint.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True)
            web.start()
            self.addCleanup(endpoint.server_close)
            self.addCleanup(web.join, 5)
            self.addCleanup(endpoint.shutdown)
            allow = False
            decisions = []

            async def approval(_ctx, params):
                decisions.append(params.message)
                return types.ElicitResult(action="accept" if allow else "decline", content={} if allow else None)

            configuration = json.loads((PACKAGE / "mcp.json").read_text(encoding="utf-8"))["mcpServers"]["warlock"]
            params = StdioServerParameters(
                command=configuration["command"], cwd=data,
                args=[arg.replace("${PLUGIN_ROOT}", str(PACKAGE)) for arg in configuration["args"]],
                env={"PLUGIN_DATA": str(data), "WARLOCK_REPO": str(repo), "WARLOCK_HOME": BUNDLE,
                     "WARLOCK_CONSUMER_PRESETS": str(preset_file),
                     "WARLOCK_EMBEDDING_ENDPOINT": f"http://127.0.0.1:{endpoint.server_port}/v1"},
            )

            async with stdio_client(params) as (read, write), ClientSession(
                read, write, elicitation_callback=approval, read_timeout_seconds=40
            ) as client:
                await client.initialize()
                tools = (await client.list_tools()).tools
                names = {tool.name for tool in tools}
                self.assertEqual(len(names), len(tools))
                self.assertEqual(len(names), 58)
                self.assertTrue(all(len("mcp__warlock__" + name) <= 64 for name in names))
                self.assertNotIn("warlock_pitlord_docs", names)

                async def call(name, args=None, *, error=None):
                    self.assertIn(name, names)
                    result = await client.call_tool(name, args or {})
                    value = result.structured_content
                    if error is not None:
                        self.assertTrue(result.is_error, (name, value))
                        self.assertEqual(value["error"]["code"], error, (name, value))
                    else:
                        self.assertFalse(result.is_error, (name, value, result.content))
                    return value

                status = await call("warlock_status")
                self.assertEqual(status["versions"]["lexicon"], WARLOCK_VERSION)
                help_text = await call("warlock_help", {"topic": "manual"})
                self.assertIn("## Setup", help_text["text"])
                listing = await call("warlock_help", {"topic": "tools"})
                self.assertSetEqual(names, {row["name"] for row in listing["tools"]})
                self.assertEqual(decisions, [])

                await call("warlock_lexicon_init", {"languages": ["rust"]}, error="approval_required")
                self.assertFalse((repo / ".lexicon").exists())
                allow = True
                setup = await call("warlock_lexicon_init", {"languages": ["rust"]})
                self.assertTrue(setup["state"]["graph_matches_lexicon"], setup)
                before = setup["state"]["arcana"]
                await call("warlock_lexicon_consumer_add", {"name": "arcana"})
                self.assertEqual((await call("warlock_lexicon_consumer_list"))["consumers"],
                                 [{"name": "arcana", "approved": True}])

                found = await call("warlock_lexicon_find", {"query": "respond", "snapshot": before})
                self.assertEqual(found["result"][0]["path"], "src/worker.rs")
                await call("warlock_lexicon_show", {"selector": "respond", "snapshot": before})
                await call("warlock_lexicon_refs", {"selector": "respond", "snapshot": before})
                await call("warlock_lexicon_calls", {"selector": "respond", "snapshot": before})

                graph_ops = (await call("warlock_arcana_capabilities"))["result"]["operations"]
                self.assertTrue(all("warlock_arcana_" + op in names for op in graph_ops))
                route = (await call("warlock_arcana_resolve_symbol", {"name": "route"}))["result"]["nodes"][0]["node_id"]
                worker = (await call("warlock_arcana_resolve_symbol", {"name": "respond"}))["result"]["nodes"][0]["node_id"]
                chain = await call("warlock_arcana_shortest_call_chain",
                                   {"snapshot": before, "from_node_id": route, "to_node_id": worker})
                self.assertTrue(chain["result"]["found"])
                for name, arguments in [
                    ("stats", {}), ("search_nodes", {"query": "route"}), ("resolve_file", {"path": "src/lib.rs"}),
                    ("list_nodes", {"limit": 3}), ("export_graph", {"limit": 3}),
                    ("neighbors", {"snapshot": before, "node_id": worker, "direction": "incoming"}),
                    ("paths", {"snapshot": before, "from_node_id": route, "to_node_id": worker}),
                    ("reachability", {"snapshot": before, "entry_node_ids": [route]}),
                    ("impact", {"snapshot": before, "node_id": worker}),
                    ("dead_symbols", {"snapshot": before, "entry_node_ids": [route]}),
                    ("operational_role", {"snapshot": before, "node_id": worker}),
                    ("architecture_summary", {}), ("unresolved", {}),
                ]:
                    value = await call("warlock_arcana_" + name, arguments)
                    self.assertEqual(value["snapshot"], before)

                await call("warlock_pitlord_inspect")
                await call("warlock_pitlord_scan")
                await call("warlock_pitlord_schema", {"kind": "policy"})
                policy = {"version": 1, "areas": [{"id": "entry", "paths": ["src/lib.rs"]}], "rules": [
                    {"id": "missing-doc", "type": "require_path", "path": "README.md"},
                ]}
                (repo / "policy.json").write_text(json.dumps(policy), encoding="utf-8")
                await call("warlock_pitlord_validate", {"kind": "policy", "path": "policy.json"})
                await call("warlock_pitlord_analyze", {"policy": "policy.json"})
                report = await call("warlock_pitlord_check",
                                    {"policy": "policy.json", "format": "sarif", "save_report": True})
                self.assertFalse(report["passed"])
                self.assertEqual(report["result"]["version"], "2.1.0")
                self.assertTrue(Path(report["artifact"]["path"]).is_file())
                baseline = (await call("warlock_pitlord_baseline", {"policy": "policy.json"}))["result"]
                save = {"kind": "baseline", "path": "baseline.json", "document": baseline}
                allow = False
                await call("warlock_pitlord_save", save, error="approval_required")
                self.assertFalse((repo / "baseline.json").exists())
                allow = True
                created = await call("warlock_pitlord_save", save)
                self.assertEqual(created["path"], "baseline.json")
                check = await call("warlock_pitlord_check", {"policy": "policy.json", "baseline": "baseline.json"})
                self.assertTrue(check["passed"])
                await call("warlock_pitlord_save", {**save, "expected_sha256": "1" * 64}, error="changed_destination")
                await call("warlock_pitlord_validate", {"kind": "policy", "path": "../outside.json"}, error="invalid_path")

                entry.write_text("mod worker;\npub fn route() -> i32 { worker::respond() }\npub fn health() -> i32 { route() }\n",
                                 encoding="utf-8")
                refreshed = await call("warlock_lexicon_scan")
                after = refreshed["state"]["arcana"]
                self.assertNotEqual(after, before)
                comparison = await call("warlock_arcana_diff", {"snapshot": after, "other_snapshot": before})
                self.assertGreater(comparison["result"]["counts"]["added"], 0)
                await call("warlock_pitlord_diff", {"before": before, "after": after, "policy": "policy.json"})
                facts = await call("warlock_lexicon_export", {"snapshot": after, "languages": ["rust"]})
                rust_facts = next(file["id"] for file in facts["files"] if file["id"].endswith("/rust.jsonl"))
                standalone = await call("warlock_arcana_import_facts", {"facts": rust_facts})
                await call("warlock_arcana_stats", {"snapshot": standalone["snapshot"]})
                updated = await call("warlock_arcana_update_facts", {
                    "facts": rust_facts, "snapshot": standalone["snapshot"],
                    "changed_paths": ["Cargo.toml", "src/lib.rs", "src/worker.rs"],
                })
                self.assertNotEqual(updated["snapshot"], standalone["snapshot"])
                await call("warlock_arcana_stats", {"snapshot": updated["snapshot"]})
                preview = await call("warlock_lexicon_gc_preview")
                await call("warlock_lexicon_gc_apply", {"preview": preview["preview"], "retain": preview["retain"]})
                await call("warlock_lexicon_languages")
                await call("warlock_lexicon_doctor")
                await call("warlock_lexicon_set_languages", {"languages": ["rust"]})
                await call("warlock_lexicon_rebuild", {"languages": ["rust"]})
                await call("warlock_lexicon_consumer_add", {"name": "version-probe"})
                consumers = (await call("warlock_lexicon_consumer_list"))["consumers"]
                self.assertIn({"name": "version-probe", "approved": True}, consumers)
                version = await call("warlock_lexicon_consumer_run", {"name": "version-probe"})
                self.assertIn("version-probe", version["summary"])
                await call("warlock_lexicon_consumer_remove", {"name": "version-probe"})
                started = await call("warlock_lexicon_watch_start")
                self.assertTrue(started["running"])
                self.assertTrue((await call("warlock_lexicon_watch_status"))["running"])
                self.assertFalse((await call("warlock_lexicon_watch_stop"))["running"])
                allow = False
                await call("warlock_arcana_vectorize", error="approval_required")
                self.assertFalse(endpoint.inputs)
                allow = True
                await call("warlock_arcana_vectorize", {"batch_size": 8, "batch_concurrency": 1})
                await call("warlock_arcana_semantic_query", {"query": "route handler"})
                self.assertTrue(any("route handler" in text for text in endpoint.inputs))
                (repo / "reference.json").write_text(json.dumps({
                    "schema": "pitlord.calibration.v1", "corpus": "fixture", "source_revision": "test",
                    "detector": "symbol-intermediary-bypass",
                    "expectations": [{"id": "clean", "path_prefix": ".", "class": "clean", "finding": "absent"}],
                }), encoding="utf-8")
                await call("warlock_pitlord_calibrate", {"reference": "reference.json", "skip_revision_check": True})
                (repo / "specimen.json").write_text(json.dumps({"version": 1, "architecture": {
                    "areas": ["./src", "examples"], "forbidden": ["src -> examples"],
                }}), encoding="utf-8")
                generated = await call("warlock_pitlord_generate", {"manifest": "specimen.json"})
                self.assertTrue(generated["result"]["rules"])
                (repo / "mutation.json").write_text(json.dumps({
                    "version": 1, "mutation_id": "fixture-change", "kind": "graph-change", "language": "rust",
                    "summary": "introduce health wrapper", "source_repository": "fixture", "source_was_dirty": False,
                    "base_commit": "fixture", "worktree": "fixture",
                    "expected_added_relationships": [{"source": "src/lib.rs::health", "relation": "calls",
                                                       "target": "src/lib.rs::route"}],
                    "expected_removed_relationships": [],
                }), encoding="utf-8")
                verified = await call("warlock_pitlord_verify_mutation", {"manifest": "mutation.json", "before": before, "after": after})
                self.assertTrue(verified["result"]["matched"], verified)
                benchmark = await call("warlock_arcana_benchmark", {"samples": 1, "queries": 2})
                self.assertTrue(Path(benchmark["artifact"]["path"]).is_file())
                self.assertGreater(len(decisions), 10)



# Start real Hermes discovery from a disposable home without model credentials.
PROFILE_PROBE = """
import json
import os
from pathlib import Path
from hermes_cli.plugins import discover_plugins, get_plugin_manager
from tools.mcp.elicitation import bound_form_asker
from tools.mcp.manager import discover_mcp_tools, shutdown_all_managers
from tools.registry import registry

discover_plugins()
skills = get_plugin_manager().list_plugin_skills("warlock")
assert set(skills) == {"warlock", "lexicon", "arcana", "pitlord-diagnostics", "pitlord-policy"}, skills
try:
    names = set(discover_mcp_tools())
    namespace = "mcp__warlock__"
    help_result = json.loads(registry.dispatch(namespace + "warlock_help", {"topic": "tools"}))
    expected = {namespace + row["name"] for row in json.loads(help_result["result"])["tools"]}
    assert expected and {name for name in names if name.startswith(namespace)} == expected, names
    result = json.loads(registry.dispatch(namespace + "warlock_status", {}))
    status = json.loads(result["result"])
    assert status["versions"]["lexicon"] == os.environ["WARLOCK_TEST_VERSION"], status

    repo = Path(os.environ["WARLOCK_REPO"])
    init = namespace + "warlock_lexicon_init"
    args = {"languages": ["rust"]}
    with bound_form_asker(lambda questions: {"outcome": "cancelled"}):
        declined = json.loads(registry.dispatch(init, args))
    assert "approval_required" in json.dumps(declined), declined
    assert not (repo / ".lexicon").exists()

    def approve(questions):
        return {"outcome": "submitted", "answers": {questions[0]["qid"]: questions[0]["choices"][0]}}

    with bound_form_asker(approve):
        accepted = json.loads(registry.dispatch(init, args))
    assert "result" in accepted, accepted
    state = json.loads(accepted["result"])
    assert state["state"]["graph_matches_lexicon"], state
finally:
    shutdown_all_managers()
"""


@unittest.skipUnless(BUNDLE and os.environ.get("WARLOCK_TEST_HERMES"),
                     "Run with the stock Hermes interpreter and set WARLOCK_TEST_HERMES=1.")
class StockHermesDiscovery(unittest.TestCase):
    def test_installed_package_is_discovered(self):
        with tempfile.TemporaryDirectory(prefix="warlock-hermes-profile-") as temporary:
            directory = Path(temporary)
            home = directory / "profile"
            package = home / "plugins" / "warlock"
            shutil.copytree(PACKAGE, package, ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
            (home / "config.yaml").write_text("plugins:\n  enabled: [warlock]\n", encoding="utf-8")
            repo = directory / "repo"
            (repo / "src").mkdir(parents=True)
            (repo / "Cargo.toml").write_text(
                '[package]\nname = "hermes-fixture"\nversion = "0.1.0"\nedition = "2024"\n', encoding="utf-8",
            )
            (repo / "src" / "lib.rs").write_text("pub fn value() -> u32 { 1 }\n", encoding="utf-8")
            env = {**os.environ, "HERMES_HOME": str(home), "WARLOCK_REPO": str(repo),
                   "WARLOCK_HOME": BUNDLE, "WARLOCK_TEST_VERSION": WARLOCK_VERSION,
                   "PYTHONDONTWRITEBYTECODE": "1"}
            probe = subprocess.run([sys.executable, "-c", PROFILE_PROBE], env=env, capture_output=True,
                                   encoding="utf-8", errors="replace", timeout=60)
            self.assertEqual(probe.returncode, 0, probe.stdout + probe.stderr)


if __name__ == "__main__":
    unittest.main()
