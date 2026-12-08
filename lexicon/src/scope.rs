use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::languages::{for_path, owns_source};

pub fn build_analysis_scope(
    source_root: &Path,
    temporary_root: &Path,
    language: &str,
    context_files: &[String],
) -> Result<PathBuf, std::io::Error> {
    let repository = temporary_root.join(language).join("source");
    if let Some(parent) = repository.parent() {
        match fs::remove_dir_all(parent) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }

    let mut selected: BTreeSet<String> = context_files
        .iter()
        .map(|path| path.replace('\\', "/"))
        .collect();
    expand_semantic_units(source_root, language, &mut selected)?;
    copy_scope_tree(source_root, &repository, language, &selected)?;
    Ok(repository)
}

fn expand_semantic_units(
    root: &Path,
    language: &str,
    selected: &mut BTreeSet<String>,
) -> Result<(), std::io::Error> {
    let seeds: Vec<String> = selected.iter().cloned().collect();
    match language {
        "go" => {
            let mut visited = BTreeSet::new();
            for path in seeds {
                if extension_eq(&path, "go") {
                    let directory = Path::new(&path).parent().unwrap_or(Path::new(""));
                    if visited.insert(directory.to_path_buf()) {
                        include_directory_sources(root, directory, "go", selected)?;
                    }
                }
            }
        }
        "rust" => {
            let mut visited_crates = BTreeSet::new();
            for path in seeds {
                if extension_eq(&path, "rs") {
                    let directory = Path::new(&path).parent().unwrap_or(Path::new(""));
                    let crate_root = nearest_config(root, directory, "Cargo.toml");
                    include_rust_module_spine(root, &crate_root, Path::new(&path), selected);
                    if visited_crates.insert(crate_root.clone()) {
                        include_rust_crate_roots(root, &crate_root, selected);
                    }
                }
            }
            // Ensure every Cargo.toml in the mirror has its target root files
            // present so `cargo metadata --no-deps` succeeds and preserves the
            // exact same multi-package repository identity as full analysis.
            include_all_rust_crate_roots(root, selected)?;
        }
        _ => {}
    }
    Ok(())
}

fn copy_scope_tree(
    source_root: &Path,
    destination_root: &Path,
    language: &str,
    selected: &BTreeSet<String>,
) -> Result<(), std::io::Error> {
    let mut stack = vec![source_root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let mut entries = fs::read_dir(directory)?.collect::<Result<Vec<_>, _>>()?;
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                stack.push(path);
                continue;
            }
            let relative = path
                .strip_prefix(source_root)
                .expect("walked path must remain beneath source root");
            let normalized = relative.to_string_lossy().replace('\\', "/");
            if selected.contains(&normalized) || language_config(language, &normalized) {
                copy_file(&path, &destination_root.join(relative))?;
            }
        }
    }
    Ok(())
}

fn include_directory_sources(
    root: &Path,
    relative_dir: &Path,
    extension: &str,
    selected: &mut BTreeSet<String>,
) -> Result<(), std::io::Error> {
    let mut entries = fs::read_dir(root.join(relative_dir))?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        if !entry.file_type()?.is_dir()
            && entry
                .path()
                .extension()
                .is_some_and(|value| value.to_string_lossy().eq_ignore_ascii_case(extension))
        {
            selected.insert(
                relative_dir
                    .join(entry.file_name())
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    Ok(())
}

fn include_rust_module_spine(
    root: &Path,
    crate_root: &Path,
    file: &Path,
    selected: &mut BTreeSet<String>,
) {
    let mut current = file.parent();
    while let Some(dir) = current {
        for candidate in [dir.join("mod.rs"), dir.with_extension("rs")] {
            if !candidate.as_os_str().is_empty() && root.join(&candidate).is_file() {
                selected.insert(candidate.to_string_lossy().replace('\\', "/"));
            }
        }
        if dir == crate_root || dir.as_os_str().is_empty() {
            break;
        }
        current = dir.parent();
    }
}

fn include_rust_crate_roots(root: &Path, crate_root: &Path, selected: &mut BTreeSet<String>) {
    let base = if crate_root == Path::new(".") {
        PathBuf::new()
    } else {
        crate_root.to_path_buf()
    };
    for rel in ["src/lib.rs", "src/main.rs", "lib.rs", "main.rs", "build.rs"] {
        let candidate = base.join(rel);
        if root.join(&candidate).is_file() {
            selected.insert(candidate.to_string_lossy().replace('\\', "/"));
        }
    }
    let manifest_path = root.join(&base).join("Cargo.toml");
    if let Ok(content) = fs::read_to_string(&manifest_path) {
        for line in content.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("path") {
                let rest = rest.trim_start();
                if let Some(rest) = rest.strip_prefix('=') {
                    let value = rest.trim().trim_matches('"').trim_matches('\'');
                    if value.ends_with(".rs") {
                        let candidate = base.join(value);
                        if root.join(&candidate).is_file() {
                            selected.insert(candidate.to_string_lossy().replace('\\', "/"));
                        }
                    }
                }
            }
        }
    }
}

fn include_all_rust_crate_roots(
    root: &Path,
    selected: &mut BTreeSet<String>,
) -> Result<(), std::io::Error> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                stack.push(path);
            } else if path.file_name().and_then(|name| name.to_str()) == Some("Cargo.toml")
                && let Some(parent) = path.parent()
                && let Ok(rel_parent) = parent.strip_prefix(root)
            {
                include_rust_crate_roots(root, rel_parent, selected);
            }
        }
    }
    Ok(())
}

fn nearest_config(root: &Path, relative_dir: &Path, name: &str) -> PathBuf {
    let mut current = relative_dir.to_path_buf();
    loop {
        if root.join(&current).join(name).is_file() {
            return current;
        }
        if !current.pop() {
            return PathBuf::from(".");
        }
    }
}

fn language_config(language: &str, path: &str) -> bool {
    !owns_source(language, path) && for_path(path).iter().any(|candidate| candidate == language)
}

fn extension_eq(path: &str, expected: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|value| value.to_string_lossy().eq_ignore_ascii_case(expected))
}

fn copy_file(source: &Path, destination: &Path) -> Result<(), std::io::Error> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::hard_link(source, destination).is_err() {
        fs::copy(source, destination)?;
    }
    Ok(())
}
