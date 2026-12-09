mod args;
mod policy_cmds;
mod scan_cmds;

use std::io::{self, Write};
use std::process::ExitCode;

use pitlord_core::PitlordError;

const VERSION: &str = match option_env!("PITLORD_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

fn main() -> ExitCode {
    let cli_args: Vec<String> = std::env::args().skip(1).collect();
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    match run_with_writers(&cli_args, &mut stdout, &mut stderr) {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            let _ = writeln!(stderr, "pitlord: {err}");
            ExitCode::from(2)
        }
    }
}

fn run_with_writers(
    args: &[String],
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> Result<u8, PitlordError> {
    let Some(cmd) = args.first().map(String::as_str) else {
        write_usage(stderr)?;
        return Ok(2);
    };
    let rest = &args[1..];
    match cmd {
        "version" | "--version" | "-version" => {
            writeln!(stdout, "pitlord {VERSION}")?;
            stdout.flush()?;
            Ok(0)
        }
        "help" | "-h" | "--help" => {
            write_usage(stdout)?;
            Ok(0)
        }
        "validate" => policy_cmds::run_validate(rest, stdout),
        "schema" => policy_cmds::run_schema(rest, stdout),
        "check" => policy_cmds::run_check(rest, stdout, VERSION),
        "baseline" => policy_cmds::run_baseline(rest, stdout),
        "diff" => policy_cmds::run_diff(rest, stdout, VERSION),
        "analyze" => policy_cmds::run_analyze(rest, stdout),
        "generate" => policy_cmds::run_generate(rest, stdout),
        "scan" => scan_cmds::run_scan(rest, stdout, VERSION),
        "inspect" => scan_cmds::run_inspect(rest, stdout),
        "docs" => scan_cmds::run_docs(rest, stdout),
        "calibrate" => scan_cmds::run_calibrate(rest, stdout),
        "verify-mutation" => scan_cmds::run_verify_mutation(rest, stdout),
        other => {
            write_usage(stderr)?;
            Err(PitlordError::invalid(format!("unknown command \"{other}\"")))
        }
    }
}

fn write_usage(out: &mut dyn Write) -> io::Result<()> {
    writeln!(
        out,
        "pitlord {VERSION} — Warlock architecture policy and diagnosis CLI"
    )?;
    writeln!(
        out,
        "Commands: check, validate, schema, baseline, diff, scan, analyze, inspect, docs, calibrate, verify-mutation, generate, version, help"
    )?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::Value;

    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    fn run_capture(argv: &[&str]) -> Result<(u8, String, String), (PitlordError, String)> {
        let mut out = Vec::new();
        let mut err = Vec::new();
        match run_with_writers(&args(argv), &mut out, &mut err) {
            Ok(code) => Ok((
                code,
                String::from_utf8(out).unwrap(),
                String::from_utf8(err).unwrap(),
            )),
            Err(e) => Err((e, String::from_utf8(err).unwrap())),
        }
    }

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pitlord-cli-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn workspace_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf()
    }

    #[test]
    fn version_help_and_dispatch_errors() {
        for flag in ["version", "--version", "-version"] {
            let (code, out, err) = run_capture(&[flag]).unwrap();
            assert_eq!(code, 0);
            assert_eq!(out.trim(), format!("pitlord {VERSION}"));
            assert!(err.is_empty());
        }

        for flag in ["help", "-h", "--help"] {
            let (code, out, err) = run_capture(&[flag]).unwrap();
            assert_eq!(code, 0);
            assert!(out.contains("Commands:"));
            assert!(err.is_empty());
        }

        let (code, out, err) = run_capture(&[]).unwrap();
        assert_eq!(code, 2);
        assert!(out.is_empty());
        assert!(err.contains("Commands:"));

        let (e, err) = run_capture(&["bogus-cmd"]).unwrap_err();
        assert!(e.to_string().contains("unknown command \"bogus-cmd\""));
        assert!(err.contains("Commands:"));
    }

    #[test]
    fn schema_emits_valid_json_and_rejects_unknown_kind() {
        let (code, out, _) = run_capture(&["schema", "--kind", "policy"]).unwrap();
        assert_eq!(code, 0);
        assert!(out.ends_with('\n'));
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["title"], "Pitlord Policy v1");

        let (code, out, _) = run_capture(&["schema", "--kind", "baseline"]).unwrap();
        assert_eq!(code, 0);
        assert!(out.ends_with('\n'));
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["title"], "Pitlord Evidence Baseline v1");

        let (e, _) = run_capture(&["schema", "--kind", "nope"]).unwrap_err();
        assert!(e.to_string().contains("unsupported schema kind \"nope\""));
    }

    #[test]
    fn validate_policy_baseline_manifest_and_xor() {
        let dir = temp_dir("validate");
        let policy_path = dir.join("policy.json");
        std::fs::write(
            &policy_path,
            r#"{
              "version": 1,
              "areas": [
                { "id": "api", "paths": ["api"] },
                { "id": "storage", "paths": ["storage"] }
              ],
              "rules": [
                {
                  "id": "api-no-storage",
                  "type": "forbid_dependency",
                  "from_areas": ["api"],
                  "to_areas": ["storage"]
                }
              ]
            }"#,
        )
        .unwrap();

        let p_str = policy_path.to_str().unwrap();
        let (code, out, _) = run_capture(&["validate", "--policy", p_str]).unwrap();
        assert_eq!(code, 0);
        assert!(out.contains("2 area(s), 1 rule(s)"));

        let baseline_path = dir.join("baseline.json");
        std::fs::write(&baseline_path, r#"{ "version": 1, "entries": [] }"#).unwrap();
        let b_str = baseline_path.to_str().unwrap();
        let (code, out, _) = run_capture(&["validate", "--baseline", b_str]).unwrap();
        assert_eq!(code, 0);
        assert!(out.contains("0 entry/entries"));

        let (e, _) = run_capture(&["validate"]).unwrap_err();
        assert!(e.to_string().contains("exactly one of"));
        let (e, _) =
            run_capture(&["validate", "--policy", p_str, "--baseline", b_str]).unwrap_err();
        assert!(e.to_string().contains("exactly one of"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn generate_writes_stdout_and_file() {
        let dir = temp_dir("generate");
        let manifest_path = dir.join("manifest.json");
        std::fs::write(
            &manifest_path,
            r#"{
              "version": 1,
              "architecture": {
                "areas": ["api", "storage"],
                "forbidden": ["api->storage"]
              }
            }"#,
        )
        .unwrap();
        let m_str = manifest_path.to_str().unwrap();

        let (code, out, _) = run_capture(&["generate", "--homunculus-manifest", m_str]).unwrap();
        assert_eq!(code, 0);
        let generated: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(generated["version"], 1);
        assert_eq!(generated["rules"][0]["id"], "api-must-not-access-storage");

        let out_file = dir.join("pitlord.json");
        let out_str = out_file.to_str().unwrap();
        let (code, out, _) =
            run_capture(&["generate", "--homunculus-manifest", m_str, "--output", out_str]).unwrap();
        assert_eq!(code, 0);
        assert!(out_file.exists());
        assert!(!out.trim().is_empty());

        let (code, _, _) = run_capture(&["validate", "--policy", out_str]).unwrap();
        assert_eq!(code, 0);

        let (e, _) = run_capture(&["generate"]).unwrap_err();
        assert!(e.to_string().contains("--homunculus-manifest is required"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_runs_on_workspace_policy_and_validates_flags() {
        let root = workspace_root();
        let policy = root.join("tools").join("pitlord").join("policy.json");
        assert!(policy.exists(), "expected workspace tools/pitlord/policy.json");

        let (code, out, _) = run_capture(&[
            "check",
            "--repo",
            root.to_str().unwrap(),
            "--policy",
            policy.to_str().unwrap(),
            "--format",
            "json",
        ])
        .unwrap();
        let report: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(report["schema"], "pitlord.report.v1");
        let has_diags = !report["diagnostics"].as_array().unwrap().is_empty();
        assert_eq!(code, u8::from(has_diags));

        // SARIF check
        let (code2, sarif_out, _) = run_capture(&[
            "check",
            "--repo",
            root.to_str().unwrap(),
            "--policy",
            policy.to_str().unwrap(),
            "--format",
            "sarif",
        ])
        .unwrap();
        assert_eq!(code2, code);
        let sarif: Value = serde_json::from_str(&sarif_out).unwrap();
        assert_eq!(sarif["version"], "2.1.0");

        // Flag validation failures
        let (e, _) = run_capture(&["check"]).unwrap_err();
        assert!(e.to_string().contains("exactly one of --policy or --homunculus-manifest"));

        let (e, _) = run_capture(&[
            "check",
            "--policy",
            policy.to_str().unwrap(),
            "--format",
            "xml",
        ])
        .unwrap_err();
        assert!(e.to_string().contains("unsupported format \"xml\""));

        let (e, _) = run_capture(&[
            "check",
            "--policy",
            policy.to_str().unwrap(),
            "--timeout",
            "0s",
        ])
        .unwrap_err();
        assert!(e.to_string().contains("--timeout must be positive"));
    }

    #[test]
    fn subcommand_flag_validation_returns_errors() {
        let (e, _) = run_capture(&["diff"]).unwrap_err();
        assert!(e.to_string().contains("--before-snapshot and --policy are required"));

        let (e, _) = run_capture(&["diff", "--full"]).unwrap_err();
        assert!(e.to_string().contains("--before-snapshot and --policy are required"));

        let (e, _) = run_capture(&["diff", "--format", "bogus"]).unwrap_err();
        assert!(e.to_string().contains("unsupported format \"bogus\""));

        let (e, _) = run_capture(&["analyze"]).unwrap_err();
        assert!(e.to_string().contains("--policy is required"));

        let (e, _) = run_capture(&["analyze", "--example-limit", "0"]).unwrap_err();
        assert!(e.to_string().contains("--example-limit must be a positive integer"));

        let (e, _) = run_capture(&["scan", "--analyzers", "nonexistent"]).unwrap_err();
        assert!(e.to_string().contains("unknown built-in analyzer"));

        let (e, _) = run_capture(&["scan", "--guard-analyzers", "dependency-knots", "--analyzers", "clippy"]).unwrap_err();
        assert!(e.to_string().contains("is not selected"));

        let (e, _) = run_capture(&["inspect", "--format", "sarif"]).unwrap_err();
        assert!(e.to_string().contains("unsupported format \"sarif\""));

        let (e, _) = run_capture(&["docs"]).unwrap_err();
        assert!(e.to_string().contains("--changed-from is required"));

        let (e, _) = run_capture(&["calibrate"]).unwrap_err();
        assert!(e.to_string().contains("--reference is required"));

        let (e, _) = run_capture(&["verify-mutation"]).unwrap_err();
        assert!(e.to_string().contains("--manifest and --baseline-snapshot are required"));
    }

    #[test]
    fn baseline_suppresses_check_and_analyze_rejects_zero_areas() {
        let dir = temp_dir("baseline-analyze");
        let missing_target = dir.join("does-not-exist.txt");
        let policy_path = dir.join("policy.json");
        std::fs::write(
            &policy_path,
            r#"{
              "version": 1,
              "rules": [
                {
                  "id": "must-exist",
                  "type": "require_path",
                  "path": "does-not-exist.txt",
                  "message": "missing file"
                }
              ]
            }"#,
        )
        .unwrap();
        assert!(!missing_target.exists());

        let repo_str = dir.to_str().unwrap();
        let pol_str = policy_path.to_str().unwrap();

        // Failing check before baseline
        let (code, _, _) =
            run_capture(&["check", "--repo", repo_str, "--policy", pol_str]).unwrap();
        assert_eq!(code, 1);

        // Generate baseline to stdout & file
        let (code, b_stdout, _) =
            run_capture(&["baseline", "--repo", repo_str, "--policy", pol_str]).unwrap();
        assert_eq!(code, 0);
        let b_val: Value = serde_json::from_str(&b_stdout).unwrap();
        assert_eq!(b_val["version"], 1);
        assert_eq!(b_val["entries"].as_array().unwrap().len(), 1);

        let baseline_path = dir.join("pitlord.baseline.json");
        let b_str = baseline_path.to_str().unwrap();
        let (code, _, _) =
            run_capture(&["baseline", "--repo", repo_str, "--policy", pol_str, "--output", b_str])
                .unwrap();
        assert_eq!(code, 0);

        // Check with baseline now passes (exit 0)
        let (code, check_out, _) = run_capture(&[
            "check",
            "--repo",
            repo_str,
            "--policy",
            pol_str,
            "--baseline",
            b_str,
        ])
        .unwrap();
        assert_eq!(code, 0);
        assert!(check_out.contains("suppressed 1 baseline finding(s)"));

        // analyze rejects policy with 0 areas
        let (e, _) = run_capture(&["analyze", "--repo", repo_str, "--policy", pol_str]).unwrap_err();
        assert!(e.to_string().contains("policy must declare at least one area"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
