#!/usr/bin/env python3
"""Print the Hermes catalogue entry for the exact Warlock source pin."""

import argparse
import json
from pathlib import Path
import re
import subprocess


ROOT = Path(__file__).resolve().parents[1]
PACKAGE = "integrations/hermes"
REPO = "https://github.com/Lokee86/warlock-toolchain"
DISCLOSURE = (
    "Local repository analysis and architecture policy through Lexicon, Arcana, and Pitlord. "
    "Connects to the stdio MCP server in a separately installed official Warlock v0.4.0 bundle. "
    "Reads the selected trusted checkout, writes generated indexes and profile artifacts, and requests consent "
    "for index changes, watcher and consumer execution, policy or baseline writes, cleanup, Clippy, and embeddings. "
    "Clippy may execute build scripts and resolve dependencies. Optional embeddings send graph or query text "
    "to the operator-selected HTTP endpoint. No telemetry or self-updater."
)


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True, encoding="utf-8",
                          check=True, timeout=30).stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("sha", help="Full commit SHA containing the reviewed Hermes package")
    args = parser.parse_args()
    if not re.fullmatch(r"[0-9a-f]{40}", args.sha):
        parser.error("Use a full 40-character lowercase Git commit SHA.")
    try:
        kind = git("cat-file", "-t", args.sha).strip()
        if kind != "commit":
            parser.error("The SHA must identify a commit.")
        manifest = json.loads(git("show", f"{args.sha}:{PACKAGE}/plugin.json"))
        for file in ("README.md", "mcp.json", "launch.py"):
            git("cat-file", "-e", f"{args.sha}:{PACKAGE}/{file}")
    except (subprocess.CalledProcessError, json.JSONDecodeError):
        parser.error("The selected commit must contain the complete Hermes package.")
    entry = {
        "name": manifest["name"], "title": "Warlock", "repo": REPO, "sha": args.sha, "subdir": PACKAGE,
        "description": DISCLOSURE, "maintainer": "Lokee86", "tier": "community", "category": "tools",
        "version": manifest["version"], "requires_hermes": ">=1.0.0",
        "docs_url": f"{REPO}/tree/{args.sha}/{PACKAGE}", "readme": True,
        "platforms": ["windows", "linux", "macos"],
        "known_issues": [
            "Requires the official Warlock v0.4.0 bundle, uv, and an installed Python interpreter on the Hermes backend.",
            "Warlock bundles support Windows and Linux x86-64, plus macOS Apple Silicon and Intel.",
            "Index changes and other effectful tools need an interactive MCP approval channel.",
        ],
    }
    for key, value in entry.items():
        print(f"{key}: {json.dumps(value, ensure_ascii=False)}")
    print("capabilities:")
    for key in ("provides_tools", "provides_hooks", "provides_middleware", "requires_env"):
        print(f"  {key}: []")


if __name__ == "__main__":
    main()
