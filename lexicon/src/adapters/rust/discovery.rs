use crate::adapters::rust::contract::{content_id, stable_id};
use crate::adapters::rust::model::Context;
use crate::adapters::rust::paths::{
    comparable_path, is_excluded, normalize_path, relative_path, source_path_for,
};
use crate::repository::IgnorePolicy;
use anyhow::{Context as AnyhowContext, Result, bail};
use cargo_metadata::{Metadata, MetadataCommand, Package, Target};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn load_metadata(repo: &Path, policy: &IgnorePolicy) -> Result<Vec<Metadata>> {
    let mut manifests = Vec::new();
    collect_manifests(repo, repo, policy, &mut manifests)?;
    manifests.sort_by(|left, right| {
        left.components()
            .count()
            .cmp(&right.components().count())
            .then_with(|| left.cmp(right))
    });
    if manifests.is_empty() {
        bail!("no Cargo.toml found under {}", repo.display());
    }
    let accepted_manifests: BTreeSet<String> = manifests
        .iter()
        .map(|manifest| {
            let canonical = fs::canonicalize(manifest).unwrap_or_else(|_| manifest.clone());
            comparable_path(&canonical)
        })
        .collect();

    let mut covered_manifests = BTreeSet::new();
    let mut projects = Vec::new();
    let mut index = 0usize;
    while index < manifests.len() {
        let depth = manifests[index].components().count();
        let mut batch = Vec::new();
        while index < manifests.len() && manifests[index].components().count() == depth {
            let manifest = &manifests[index];
            let canonical = fs::canonicalize(manifest).unwrap_or_else(|_| manifest.clone());
            if !covered_manifests.contains(&comparable_path(&canonical)) {
                batch.push(manifest.clone());
            }
            index += 1;
        }
        if batch.is_empty() {
            continue;
        }
        let batch_results: Vec<Metadata> = if batch.len() == 1 {
            vec![exec_cargo_metadata(&batch[0])?]
        } else {
            let workers = batch
                .len()
                .min(
                    std::thread::available_parallelism()
                        .map(usize::from)
                        .unwrap_or(1),
                )
                .clamp(1, 8);
            let mut ordered: Vec<Option<Metadata>> = (0..batch.len()).map(|_| None).collect();
            let mut buckets: Vec<Vec<(usize, &Path)>> = (0..workers).map(|_| Vec::new()).collect();
            for (slot, manifest) in batch.iter().enumerate() {
                buckets[slot % workers].push((slot, manifest.as_path()));
            }
            let completed = std::thread::scope(|scope| {
                let handles = buckets
                    .into_iter()
                    .map(|bucket| {
                        scope.spawn(move || {
                            bucket
                                .into_iter()
                                .map(|(slot, path)| Ok((slot, exec_cargo_metadata(path)?)))
                                .collect::<Result<Vec<_>>>()
                        })
                    })
                    .collect::<Vec<_>>();
                let mut results = Vec::new();
                for handle in handles {
                    results.extend(
                        handle
                            .join()
                            .map_err(|_| anyhow::anyhow!("cargo metadata worker panicked"))??,
                    );
                }
                Ok::<_, anyhow::Error>(results)
            })?;
            for (slot, metadata) in completed {
                ordered[slot] = Some(metadata);
            }
            ordered.into_iter().flatten().collect()
        };
        for mut metadata in batch_results {
            for package in &metadata.packages {
                let package_manifest = PathBuf::from(package.manifest_path.as_std_path());
                let package_manifest =
                    fs::canonicalize(&package_manifest).unwrap_or(package_manifest);
                covered_manifests.insert(comparable_path(&package_manifest));
            }
            metadata.packages.retain(|package| {
                let package_manifest = PathBuf::from(package.manifest_path.as_std_path());
                let package_manifest =
                    fs::canonicalize(&package_manifest).unwrap_or(package_manifest);
                accepted_manifests.contains(&comparable_path(&package_manifest))
            });
            if !metadata.packages.is_empty() {
                projects.push(metadata);
            }
        }
    }
    Ok(projects)
}

fn exec_cargo_metadata(manifest: &Path) -> Result<Metadata> {
    #[cfg(windows)]
    let cargo_manifest = cargo_manifest_path(manifest);
    #[cfg(not(windows))]
    let cargo_manifest = manifest;
    MetadataCommand::new()
        .manifest_path(cargo_manifest)
        .no_deps()
        .exec()
        .with_context(|| format!("cargo metadata failed for {}", manifest.display()))
}

#[cfg(windows)]
fn cargo_manifest_path(manifest: &Path) -> PathBuf {
    use std::ffi::OsString;
    use std::path::{Component, Prefix};

    let mut components = manifest.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return manifest.to_path_buf();
    };
    // Cargo can omit implicit path-dependent members when its manifest path
    // has a Windows verbatim prefix, even though it can open the file.
    let mut path = match prefix.kind() {
        Prefix::VerbatimDisk(letter) => PathBuf::from(format!("{}:", char::from(letter))),
        Prefix::VerbatimUNC(server, share) => {
            let mut unc = OsString::from(r"\\");
            unc.push(server);
            unc.push(r"\");
            unc.push(share);
            PathBuf::from(unc)
        }
        _ => return manifest.to_path_buf(),
    };
    path.push(components.as_path());
    path
}

fn collect_manifests(
    root: &Path,
    directory: &Path,
    policy: &IgnorePolicy,
    output: &mut Vec<PathBuf>,
) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(directory)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if file_type.is_dir() {
            if !is_excluded(root, &path)
                && !policy.ignored_direct_child(&path, name_str.as_ref(), true)
            {
                collect_manifests(root, &path, policy, output)?;
            }
        } else if file_type.is_file()
            && name_str.as_ref() == "Cargo.toml"
            && !policy.ignored_direct_child(&path, name_str.as_ref(), false)
        {
            output.push(path);
        }
    }
    Ok(())
}

pub(crate) fn metadata_packages(metadata: &[Metadata]) -> Vec<Package> {
    let mut packages = BTreeMap::new();
    for project in metadata {
        for package in &project.packages {
            let manifest = PathBuf::from(package.manifest_path.as_std_path());
            packages
                .entry(comparable_path(&manifest))
                .or_insert_with(|| package.clone());
        }
    }
    packages.into_values().collect()
}

fn is_analyzable_target_kind(kind: &str) -> bool {
    matches!(
        kind,
        "lib"
            | "rlib"
            | "dylib"
            | "cdylib"
            | "staticlib"
            | "proc-macro"
            | "bin"
            | "example"
            | "test"
            | "bench"
            | "custom-build"
    )
}

fn is_importable_library(target: &Target) -> bool {
    let library_kind =
        |kind: &String| matches!(kind.as_str(), "lib" | "rlib" | "dylib" | "proc-macro");
    target.kind.iter().any(library_kind) && target.crate_types.iter().any(library_kind)
}

pub(crate) fn repository_identity(repo: &Path, metadata: &[Metadata]) -> String {
    let packages = metadata_packages(metadata);
    if packages.len() == 1 {
        return packages[0].name.clone();
    }
    repo.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("repository")
        .to_string()
}

pub(crate) fn add_repository_and_files(context: &mut Context) {
    let repo_id = context.facts.add_node(
        "rust",
        "repository",
        &context.repository,
        &context.repository,
        ".",
        &context.repository,
        None,
        None,
        Default::default(),
    );
    let mut directories = BTreeSet::new();
    for source in context.sources.values() {
        let mut current = Path::new(source.relative.as_str()).parent();
        while let Some(path) = current {
            if path.as_os_str().is_empty() || path == Path::new(".") {
                break;
            }
            directories.insert(path.to_path_buf());
            current = path.parent();
        }
    }
    for directory in directories {
        let relative = normalize_path(&directory);
        let name = directory
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or(&relative);
        let id = context.facts.add_node(
            "rust",
            "directory",
            &relative,
            name,
            &relative,
            &relative,
            None,
            None,
            Default::default(),
        );
        let parent = directory
            .parent()
            .filter(|path| !path.as_os_str().is_empty());
        let parent_id = parent
            .map(|path| stable_id("rust", "directory", &normalize_path(path)))
            .unwrap_or_else(|| repo_id.clone());
        context.facts.add_edge(&parent_id, &id, "contains", None);
    }
    for source in context.sources.values() {
        let file_id = context.facts.add_node(
            "rust",
            "file",
            &source.relative,
            Path::new(&source.relative)
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or(&source.relative),
            &source.relative,
            &source.relative,
            Some(content_id(source.syntax.text().as_bytes())),
            None,
            Default::default(),
        );
        let parent = Path::new(&source.relative).parent();
        let parent_id = parent
            .filter(|path| !path.as_os_str().is_empty())
            .map(|path| stable_id("rust", "directory", &normalize_path(path)))
            .unwrap_or(repo_id.clone());
        context
            .facts
            .add_edge(&parent_id, &file_id, "contains", None);
    }
}

pub(crate) fn add_crates(context: &mut Context, metadata: &[Metadata]) {
    let mut packages = metadata_packages(metadata);
    packages.sort_by(|left, right| {
        left.name.cmp(&right.name).then_with(|| {
            left.manifest_path
                .as_str()
                .cmp(right.manifest_path.as_str())
        })
    });
    let packages: Vec<_> = packages
        .into_iter()
        .map(|package| {
            let manifest_path = package.manifest_path.as_std_path();
            let package_root = fs::canonicalize(manifest_path)
                .unwrap_or_else(|_| manifest_path.to_path_buf())
                .parent()
                .unwrap_or(Path::new("."))
                .to_path_buf();
            (package, package_root)
        })
        .collect();
    let mut libraries = BTreeMap::new();
    for (package, package_root) in &packages {
        if let Some(target) = package
            .targets
            .iter()
            .find(|target| is_importable_library(target))
        {
            let root = target.src_path.as_std_path();
            let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
            if source_path_for(context, &root).is_some() {
                libraries.insert(
                    package_root.clone(),
                    (
                        target.name.clone(),
                        format!("{}::{}", package.name, target.name),
                    ),
                );
            }
        }
    }
    for (package, package_root) in packages {
        let mut local_crates = BTreeMap::<String, BTreeSet<String>>::new();
        let mut external_crates = BTreeSet::new();
        for dependency in &package.dependencies {
            let local = dependency.path.as_ref().and_then(|path| {
                let path = fs::canonicalize(path.as_std_path()).ok()?;
                libraries.get(&path)
            });
            if let Some((target_name, target_qn)) = local {
                let name = dependency.rename.as_deref().unwrap_or(target_name);
                local_crates
                    .entry(name.replace('-', "_"))
                    .or_default()
                    .insert(target_qn.clone());
            } else {
                let name = dependency.rename.as_deref().unwrap_or(&dependency.name);
                external_crates.insert(name.replace('-', "_"));
            }
        }
        let mut targets = package.targets;
        targets.sort_by(|left, right| left.name.cmp(&right.name));
        for target in targets {
            if !target
                .kind
                .iter()
                .any(|kind| is_analyzable_target_kind(kind.to_string().as_str()))
            {
                continue;
            }
            let root_path = PathBuf::from(target.src_path.as_std_path());
            let root = fs::canonicalize(&root_path).unwrap_or(root_path);
            let Some(root) = source_path_for(context, &root) else {
                continue;
            };
            let qn = format!("{}::{}", package.name, target.name);
            let path = relative_path(&context.repo, package_root.join("Cargo.toml"));
            let mut attributes = std::collections::BTreeMap::new();
            attributes.insert("package".into(), Value::String(package.name.clone()));
            attributes.insert(
                "target_kind".into(),
                Value::String(
                    target
                        .kind
                        .first()
                        .map(|kind| kind.to_string().to_lowercase())
                        .unwrap_or_else(|| "crate".into()),
                ),
            );
            let node_id = context.facts.add_node(
                "rust",
                "module",
                &format!("crate:{qn}"),
                &target.name,
                &path,
                &qn,
                None,
                None,
                attributes,
            );
            context.modules.insert(qn.clone(), node_id.clone());
            context
                .crates
                .push(crate::adapters::rust::model::CrateContext {
                    qn,
                    node_id,
                    root,
                    package_root: package_root.clone(),
                    local_crates: local_crates.clone(),
                    external_crates: external_crates.clone(),
                });
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{is_analyzable_target_kind, load_metadata, metadata_packages, repository_identity};
    use crate::adapters::rust::RustAdapter;
    use crate::repository::IgnorePolicy;
    use crate::{AdapterMode, AdapterRequest, FactRecord, LanguageAdapter};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_repo(label: &str) -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lexicon-rust-discovery-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn accepts_all_cargo_rust_code_target_kinds() {
        for kind in [
            "lib",
            "rlib",
            "dylib",
            "cdylib",
            "staticlib",
            "proc-macro",
            "bin",
            "example",
            "test",
            "bench",
            "custom-build",
        ] {
            assert!(is_analyzable_target_kind(kind), "rejected {kind}");
        }
        assert!(!is_analyzable_target_kind("unknown"));
    }

    #[test]
    fn lexiconignore_skips_nested_broken_manifests_and_sources() {
        let repo = temp_repo("third-party-ignore");
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::create_dir_all(repo.join("third_party/patch/src")).unwrap();
        fs::write(
            repo.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        fs::write(repo.join("src/lib.rs"), "pub fn ok() -> i32 { 1 }\n").unwrap();
        // Standalone manifest with invalid workspace syntax that would fail `cargo metadata`.
        fs::write(
            repo.join("third_party/patch/Cargo.toml"),
            "[package]\nname = \"broken\"\nversion.workspace = true\n",
        )
        .unwrap();
        fs::write(
            repo.join("third_party/patch/src/lib.rs"),
            "pub fn ignored_fn() -> i32 { 2 }\n",
        )
        .unwrap();
        fs::write(repo.join(".lexiconignore"), "third_party/\n").unwrap();

        let canonical = fs::canonicalize(&repo).unwrap();
        let policy = IgnorePolicy::load(&canonical).unwrap();
        let metadata = load_metadata(&canonical, &policy).unwrap();
        let packages = metadata_packages(&metadata);
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].name, "demo");

        let analysis = RustAdapter
            .analyze(&AdapterRequest {
                repository: repo.clone(),
                language: "rust".into(),
                mode: AdapterMode::Full,
                changed_files: Vec::new(),
                removed_files: Vec::new(),
                workers: 1,
                shards: 1,
                merge_fan_in: 2,
            })
            .unwrap();
        let file_paths: Vec<&str> = analysis
            .records
            .iter()
            .filter_map(|record| match record {
                FactRecord::Node(node) if node.kind == "file" => Some(node.path.as_str()),
                _ => None,
            })
            .collect();
        assert!(file_paths.contains(&"src/lib.rs"));
        assert!(
            !file_paths
                .iter()
                .any(|path| path.starts_with("third_party"))
        );

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn lexiconignore_filters_workspace_metadata_packages_and_file_rules() {
        let repo = temp_repo("workspace-filter");
        fs::create_dir_all(repo.join("crates/app/src")).unwrap();
        fs::create_dir_all(repo.join("crates/ignored_member/src")).unwrap();
        fs::write(
            repo.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/app\", \"crates/ignored_member\"]\nresolver = \"2\"\n",
        )
        .unwrap();
        fs::write(
            repo.join("crates/app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nignored_member = { path = \"../ignored_member\" }\n",
        )
        .unwrap();
        fs::write(
            repo.join("crates/app/src/lib.rs"),
            "pub mod keep;\npub mod skip;\npub fn run() -> i32 { keep::val() }\n",
        )
        .unwrap();
        fs::write(
            repo.join("crates/app/src/keep.rs"),
            "pub fn val() -> i32 { 7 }\n",
        )
        .unwrap();
        fs::write(
            repo.join("crates/app/src/skip.rs"),
            "pub fn skipped() -> i32 { 9 }\n",
        )
        .unwrap();
        fs::write(
            repo.join("crates/ignored_member/Cargo.toml"),
            "[package]\nname = \"ignored_member\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nignored_only_dep = \"1.0\"\n",
        )
        .unwrap();
        fs::write(
            repo.join("crates/ignored_member/src/lib.rs"),
            "pub fn secret() -> i32 { 42 }\n",
        )
        .unwrap();
        // Ignore only the member's Cargo.toml (leaving its src/lib.rs discoverable) plus
        // a file-level pattern with negation in crates/app/src/.
        fs::write(
            repo.join(".lexiconignore"),
            "crates/ignored_member/Cargo.toml\ncrates/app/src/*.rs\n!crates/app/src/lib.rs\n!crates/app/src/keep.rs\n",
        )
        .unwrap();

        let canonical = fs::canonicalize(&repo).unwrap();
        let policy = IgnorePolicy::load(&canonical).unwrap();
        let metadata = load_metadata(&canonical, &policy).unwrap();
        let packages = metadata_packages(&metadata);
        let package_names: Vec<&str> = packages.iter().map(|pkg| pkg.name.as_str()).collect();
        assert_eq!(package_names, vec!["app"]);
        assert_eq!(repository_identity(&canonical, &metadata), "app");

        let analysis = RustAdapter
            .analyze(&AdapterRequest {
                repository: repo.clone(),
                language: "rust".into(),
                mode: AdapterMode::Full,
                changed_files: Vec::new(),
                removed_files: Vec::new(),
                workers: 1,
                shards: 1,
                merge_fan_in: 2,
            })
            .unwrap();
        let local_module_qns: Vec<&str> = analysis
            .records
            .iter()
            .filter_map(|record| match record {
                FactRecord::Node(node)
                    if node.kind == "module" && !node.path.starts_with("@dependencies/") =>
                {
                    Some(node.qualified_name.as_str())
                }
                _ => None,
            })
            .collect();
        assert!(local_module_qns.contains(&"app::app"));
        assert!(
            !local_module_qns
                .iter()
                .any(|qn| qn.contains("ignored_member"))
        );

        let external_dep_paths: Vec<&str> = analysis
            .records
            .iter()
            .filter_map(|record| match record {
                FactRecord::Node(node)
                    if node.kind == "module" && node.path.starts_with("@dependencies/") =>
                {
                    Some(node.path.as_str())
                }
                _ => None,
            })
            .collect();
        assert!(external_dep_paths.contains(&"@dependencies/rust/ignored_member"));
        assert!(!external_dep_paths.contains(&"@dependencies/rust/ignored_only_dep"));

        let file_paths: Vec<&str> = analysis
            .records
            .iter()
            .filter_map(|record| match record {
                FactRecord::Node(node) if node.kind == "file" => Some(node.path.as_str()),
                _ => None,
            })
            .collect();
        assert!(file_paths.contains(&"crates/app/src/lib.rs"));
        assert!(file_paths.contains(&"crates/app/src/keep.rs"));
        assert!(!file_paths.contains(&"crates/app/src/skip.rs"));

        let _ = fs::remove_dir_all(&repo);
    }

    #[cfg(not(windows))]
    #[test]
    fn case_distinct_manifests_and_sources_do_not_collide_on_unix() {
        let repo = temp_repo("unix-case-distinct");
        fs::create_dir_all(repo.join("crates/Foo/src")).unwrap();
        fs::create_dir_all(repo.join("crates/foo/src")).unwrap();
        fs::write(
            repo.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/Foo\", \"crates/foo\"]\nresolver = \"2\"\n",
        )
        .unwrap();
        fs::write(
            repo.join("crates/Foo/Cargo.toml"),
            "[package]\nname = \"upper_pkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\npath = \"src/Lib.rs\"\n",
        )
        .unwrap();
        fs::write(
            repo.join("crates/Foo/src/Lib.rs"),
            "pub fn upper() -> i32 { 1 }\n",
        )
        .unwrap();
        fs::write(
            repo.join("crates/foo/Cargo.toml"),
            "[package]\nname = \"lower_pkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        fs::write(
            repo.join("crates/foo/src/lib.rs"),
            "pub fn lower() -> i32 { 2 }\n",
        )
        .unwrap();
        fs::write(
            repo.join("crates/foo/src/Lib.rs"),
            "pub fn shadowed() -> i32 { 3 }\n",
        )
        .unwrap();
        fs::write(
            repo.join(".lexiconignore"),
            "crates/Foo/Cargo.toml\ncrates/foo/src/Lib.rs\n",
        )
        .unwrap();

        let canonical = fs::canonicalize(&repo).unwrap();
        let policy = IgnorePolicy::load(&canonical).unwrap();
        let metadata = load_metadata(&canonical, &policy).unwrap();
        let packages = metadata_packages(&metadata);
        let package_names: Vec<&str> = packages.iter().map(|pkg| pkg.name.as_str()).collect();
        assert_eq!(package_names, vec!["lower_pkg"]);
        assert_eq!(repository_identity(&canonical, &metadata), "lower_pkg");

        let analysis = RustAdapter
            .analyze(&AdapterRequest {
                repository: repo.clone(),
                language: "rust".into(),
                mode: AdapterMode::Full,
                changed_files: Vec::new(),
                removed_files: Vec::new(),
                workers: 1,
                shards: 1,
                merge_fan_in: 2,
            })
            .unwrap();
        let local_module_qns: Vec<&str> = analysis
            .records
            .iter()
            .filter_map(|record| match record {
                FactRecord::Node(node)
                    if node.kind == "module" && !node.path.starts_with("@dependencies/") =>
                {
                    Some(node.qualified_name.as_str())
                }
                _ => None,
            })
            .collect();
        assert!(local_module_qns.contains(&"lower_pkg::lower_pkg"));
        assert!(!local_module_qns.iter().any(|qn| qn.contains("upper_pkg")));

        let file_paths: Vec<&str> = analysis
            .records
            .iter()
            .filter_map(|record| match record {
                FactRecord::Node(node) if node.kind == "file" => Some(node.path.as_str()),
                _ => None,
            })
            .collect();
        assert!(file_paths.contains(&"crates/foo/src/lib.rs"));
        assert!(!file_paths.contains(&"crates/foo/src/Lib.rs"));

        let _ = fs::remove_dir_all(&repo);
    }
}
