use pitlord_core::path::{posix_base, posix_ext};

use crate::prepared::normalized_unit_path;

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum SourceRole {
    Production,
    NonProduction,
}

/// Classifies a repository-relative path as production or non-production code.
pub fn classify_source_role(file_path: &str) -> SourceRole {
    let normalized = normalized_unit_path(file_path).to_ascii_lowercase();
    let segments: Vec<&str> = normalized.split('/').collect();
    for pair in segments.windows(2) {
        if pair[0] == "addons" && pair[1] == "gut" {
            return SourceRole::NonProduction;
        }
    }
    for segment in &segments {
        if non_production_segment(segment) {
            return SourceRole::NonProduction;
        }
    }
    if normalized.contains("/snippets/docs/") || normalized.starts_with("snippets/docs/") {
        return SourceRole::NonProduction;
    }
    SourceRole::Production
}

fn non_production_segment(segment: &str) -> bool {
    if matches!(
        segment,
        "test"
            | "tests"
            | "testing"
            | "testdata"
            | "fixtures"
            | "bench"
            | "benchmark"
            | "benchmarks"
            | "generated"
            | "vendor"
            | "examples"
            | "samples"
            | "tooling"
            | "devtools"
    ) {
        return true;
    }
    segment.ends_with(".tests")
        || segment.ends_with("-tests")
        || segment.starts_with("test-")
        || segment.starts_with("test_")
        || segment.contains(".test.")
        || segment.contains(".spec.")
        || segment.contains("_test.")
        || segment.ends_with("-testing")
        || segment.ends_with("-samples")
        || segment.ends_with("-examples")
        || segment.ends_with("-benchmarks")
}

/// Returns `true` for conventional composition seams (entrypoints, factories,
/// controllers, invokers, composers). Preserves case-sensitive `Composition` /
/// `Composer` suffixes for Go parity.
pub fn is_conventional_composition_seam(file_path: &str) -> bool {
    let base = posix_base(file_path);
    let ext = posix_ext(base);
    let name = base.strip_suffix(ext).unwrap_or(base);
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "main"
            | "app"
            | "application"
            | "app_entry"
            | "entrypoint"
            | "startup"
            | "bootstrap"
            | "composition"
            | "composer"
    ) {
        return true;
    }
    lower.ends_with("_composition")
        || lower.ends_with("-composition")
        || name.ends_with("Composition")
        || lower.ends_with("_composer")
        || lower.ends_with("-composer")
        || name.ends_with("Composer")
        || lower.ends_with("factory")
        || lower.ends_with("controller")
        || lower.ends_with("invoker")
}

/// Returns `true` when any path segment is `compat`, `compatibility`,
/// `legacy`, or `deprecated`.
pub fn is_compatibility_path(file_path: &str) -> bool {
    let normalized = normalized_unit_path(file_path).to_ascii_lowercase();
    normalized.split('/').any(|seg| {
        matches!(
            seg,
            "compat" | "compatibility" | "legacy" | "deprecated"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_source_role_separates_common_non_production_trees() {
        let cases = [
            ("src/main/java/example/App.java", SourceRole::Production),
            (
                "src/test/java/example/AppTest.java",
                SourceRole::NonProduction,
            ),
            ("tests/Dapper.Tests/AsyncTests.cs", SourceRole::NonProduction),
            (
                "bench/Polly.Core.Benchmarks/BridgeBenchmark.cs",
                SourceRole::NonProduction,
            ),
            ("benchmarks/perf.go", SourceRole::NonProduction),
            (
                "src/Spectre.Console.Tests/Fixture.cs",
                SourceRole::NonProduction,
            ),
            (
                "impl/maven-testing/src/main/java/Fixture.java",
                SourceRole::NonProduction,
            ),
            (
                "test-shrinker/src/main/java/Fixture.java",
                SourceRole::NonProduction,
            ),
            ("src/Snippets/Docs/Chaos.Fault.cs", SourceRole::NonProduction),
            (
                "jmh-samples/src/main/java/Sample.java",
                SourceRole::NonProduction,
            ),
            (
                "services/game-server/internal/game/collision_spatial_index_test.go",
                SourceRole::NonProduction,
            ),
            (
                "services/game-server/internal/tooling/controller.go",
                SourceRole::NonProduction,
            ),
            (
                "client/addons/gut/gui/editor_globals.gd",
                SourceRole::NonProduction,
            ),
            ("src/widget.spec.ts", SourceRole::NonProduction),
            ("test_parser.py", SourceRole::NonProduction),
        ];
        for (path, want) in cases {
            assert_eq!(classify_source_role(path), want, "path={path}");
        }
    }

    #[test]
    fn composition_seams_and_compatibility_paths() {
        for path in [
            "cmd/service/main.go",
            "src/app/App.svelte",
            "client/scripts/shell/app_entry.gd",
            "client/scripts/gameplay/gameplay_composition.gd",
            "client/scripts/gameplay/runtime/gameplay_flow_composer.gd",
            "src/build/DefaultModelBuilderFactory.java",
            "app/controllers/DiscordController.rb",
            "cli/LookupInvoker.java",
            "src/FlowComposition.cs",
            "src/FlowComposer.cs",
        ] {
            assert!(is_conventional_composition_seam(path), "path={path}");
        }
        for path in [
            "src/app/layouts/Settings.svelte",
            "src/service/session.go",
            "src/parser/Parser.java",
            "src/flowcomposition.cs",
        ] {
            assert!(!is_conventional_composition_seam(path), "path={path}");
        }
        for path in [
            "compat/LegacyBridge.java",
            "src/legacy/adapter.go",
            "deprecated/OldApi.kt",
        ] {
            assert!(is_compatibility_path(path), "path={path}");
        }
        assert!(!is_compatibility_path("src/main/service.go"));
    }
}
