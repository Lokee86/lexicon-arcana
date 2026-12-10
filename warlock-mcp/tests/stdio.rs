use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};
use warlock_operations::{TOOLSET_VERSION, catalog};

struct Wire {
    child: Child,
    input: ChildStdin,
    messages: Receiver<Value>,
    id: u32,
}

impl Wire {
    fn start(checkout: &Path, data: &Path, bundle: &Path, forms: bool) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_warlock-mcp"))
            .arg("--repo")
            .arg(checkout)
            .arg("--data-dir")
            .arg(data)
            .arg("--bundle")
            .arg(bundle)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let (sender, messages) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let frame = line.expect("MCP stream read");
                let value = serde_json::from_str(&frame).expect("stdout contains only MCP JSON");
                if sender.send(value).is_err() {
                    break;
                }
            }
        });
        let mut wire = Self {
            child,
            input,
            messages,
            id: 0,
        };
        let capabilities = if forms {
            json!({"elicitation":{"form":{}}})
        } else {
            json!({})
        };
        let hello = wire.request(
            "initialize",
            json!({
                "protocolVersion":"2025-11-25", "capabilities":capabilities,
                "clientInfo":{"name":"warlock-wire-test","version":"1"},
            }),
        );
        assert_eq!(hello["protocolVersion"], "2025-11-25");
        assert_eq!(hello["serverInfo"]["version"], TOOLSET_VERSION);
        assert!(hello["capabilities"]["tools"].is_object());
        wire.notify("notifications/initialized", json!({}));
        wire
    }

    fn send(&mut self, frame: Value) {
        writeln!(self.input, "{frame}").unwrap();
        self.input.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc":"2.0", "method":method, "params":params}));
    }

    fn begin(&mut self, method: &str, params: Value) -> u32 {
        self.id += 1;
        self.send(json!({"jsonrpc":"2.0", "id":self.id, "method":method, "params":params}));
        self.id
    }

    fn receive(&self) -> Value {
        self.messages
            .recv_timeout(Duration::from_secs(20))
            .expect("MCP response")
    }

    fn result(&self, id: u32) -> Value {
        for _ in 0..8 {
            let frame = self.receive();
            assert_eq!(frame["jsonrpc"], "2.0");
            if frame["id"] == id && frame.get("method").is_none() {
                assert!(frame["error"].is_null(), "{frame}");
                return frame["result"].clone();
            }
        }
        panic!("Missing MCP response to {id}")
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.begin(method, params);
        self.result(id)
    }

    fn begin_tool(&mut self, name: &str, arguments: Value) -> u32 {
        self.begin("tools/call", json!({"name":name, "arguments":arguments}))
    }

    fn confirmation(&self) -> Value {
        let prompt = self.receive();
        assert_eq!(prompt["method"], "elicitation/create", "{prompt}");
        assert_eq!(prompt["params"]["mode"], "form");
        assert_eq!(prompt["params"]["requestedSchema"]["properties"], json!({}));
        prompt
    }

    fn answer(&mut self, prompt: &Value, accept: bool) {
        let result = if accept {
            json!({"action":"accept", "content":{}})
        } else {
            json!({"action":"decline"})
        };
        self.send(json!({"jsonrpc":"2.0", "id":prompt["id"], "result":result}));
    }
}

impl Drop for Wire {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn operation(result: Value, error: Option<&str>) -> Value {
    assert_eq!(result["isError"], error.is_some(), "{result}");
    let machine = &result["structuredContent"];
    let text = result["content"][0]["text"]
        .as_str()
        .expect("text fallback");
    assert_eq!(serde_json::from_str::<Value>(text).unwrap(), *machine);
    if let Some(error) = error {
        assert_eq!(machine["error"]["code"], error, "{machine}");
    }
    machine.clone()
}

#[test]
fn catalog_and_approvals_use_the_native_operation_contract() {
    let temp = tempfile::tempdir().unwrap();
    let checkout = temp.path().join("checkout");
    let data = temp.path().join("data");
    let bundle = temp.path().join("bundle");
    fs::create_dir(&checkout).unwrap();
    fs::create_dir_all(bundle.join("adapters")).unwrap();
    fs::write(
        checkout.join("worker.py"),
        "def respond():\n    return 200\n",
    )
    .unwrap();

    let initialize = json!({"languages":["python"]});
    {
        let mut wire = Wire::start(&checkout, &data, &bundle, false);
        let page = wire.request("tools/list", json!({}));
        let tools = page["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 58);
        for definition in catalog() {
            let exposed = tools
                .iter()
                .find(|tool| tool["name"] == definition.name)
                .unwrap();
            assert_eq!(exposed["description"], definition.description);
            assert_eq!(exposed["inputSchema"], definition.input_schema);
            let denied = wire.begin_tool(&definition.name, json!({"unknown_property":0}));
            operation(wire.result(denied), Some("invalid_arguments"));
        }
        let id = wire.begin_tool("warlock_lexicon_init", initialize.clone());
        operation(wire.result(id), Some("approval_required"));
        assert!(!checkout.join(".lexicon").exists());
        assert!(!data.exists());
    }

    let mut wire = Wire::start(&checkout, &data, &bundle, true);
    let id = wire.begin_tool("warlock_lexicon_init", initialize.clone());
    let prompt = wire.confirmation();
    assert!(
        prompt["params"]["message"]
            .as_str()
            .unwrap()
            .contains("warlock_lexicon_init")
    );
    wire.answer(&prompt, false);
    operation(wire.result(id), Some("approval_required"));
    assert!(!checkout.join(".lexicon").exists());

    let id = wire.begin_tool("warlock_lexicon_init", initialize.clone());
    let prompt = wire.confirmation();
    wire.notify(
        "notifications/cancelled",
        json!({"requestId":id, "reason":"test cancellation"}),
    );
    wire.answer(&prompt, true);
    wire.request("ping", json!({}));
    assert!(!checkout.join(".lexicon").exists());

    let id = wire.begin_tool("warlock_lexicon_init", initialize);
    let prompt = wire.confirmation();
    wire.answer(&prompt, true);
    let setup = operation(wire.result(id), None);
    assert_eq!(setup["state"]["graph_matches_lexicon"], true, "{setup}");
    let id = wire.begin_tool("warlock_lexicon_find", json!({"query":"respond"}));
    let found = operation(wire.result(id), None);
    assert_eq!(found["result"][0]["path"], "worker.py");
    let export = wire.begin_tool("warlock_lexicon_export", json!({"languages":["python"]}));
    let prompt = wire.confirmation();
    wire.answer(&prompt, true);
    let export = operation(wire.result(export), None);
    assert!(
        Path::new(export["artifact"]["path"].as_str().unwrap())
            .starts_with(data.canonicalize().unwrap())
    );
}

#[test]
fn truncated_results_fit_and_keep_the_error_code() {
    let result = warlock_operations::bounded_result(
        json!({
            "error":{"code":"command_failed","message":"\\\u{001f}".repeat(400_000)},
            "snapshot":"sha256:fixture",
        }),
        48_000,
    );
    assert!(result.to_string().len() <= 48_000);
    assert_eq!(result["error"]["code"], "command_failed");
    assert_eq!(result["snapshot"], "sha256:fixture");
}
