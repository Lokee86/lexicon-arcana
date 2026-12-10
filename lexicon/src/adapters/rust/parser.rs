use crate::adapters::rust::ast::ParsedSource;
use crate::adapters::rust::model::SourceFile;
use crate::adapters::rust::paths::{is_excluded, relative_path};
use crate::repository::IgnorePolicy;
use anyhow::{Context as AnyhowContext, Result, anyhow};
use std::collections::BTreeMap;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use tree_sitter::Parser;

pub(crate) fn parse_sources(
    repo: &Path,
    policy: &IgnorePolicy,
    workers: usize,
    shards: usize,
    merge_fan_in: usize,
) -> Result<BTreeMap<PathBuf, SourceFile>> {
    let mut paths = Vec::new();
    collect_rust_files(repo, repo, policy, &mut paths)?;
    paths.sort();
    if paths.is_empty() {
        return Ok(BTreeMap::new());
    }

    let ranges = partition_ranges(&paths, shards.max(1))?;
    let worker_count = workers.max(1).min(ranges.len());
    let mut buckets = (0..worker_count).map(|_| Vec::new()).collect::<Vec<_>>();
    for (index, range) in ranges.iter().cloned().enumerate() {
        buckets[index % worker_count].push((index, range));
    }

    let paths_ref = paths.as_slice();
    let mut fragments = if worker_count == 1 {
        parse_bucket(repo, paths_ref, buckets.pop().expect("one worker bucket"))?
    } else {
        thread::scope(|scope| {
            let handles = buckets
                .into_iter()
                .map(|bucket| scope.spawn(move || parse_bucket(repo, paths_ref, bucket)))
                .collect::<Vec<_>>();
            let mut fragments = Vec::with_capacity(ranges.len());
            for handle in handles {
                let mut values = handle
                    .join()
                    .map_err(|_| anyhow!("Rust source parsing worker panicked"))??;
                fragments.append(&mut values);
            }
            Ok::<_, anyhow::Error>(fragments)
        })?
    };

    // File-level results are retained until this point so worker completion order cannot
    // change which path's error is reported first.
    fragments.sort_by_key(|(index, _)| *index);
    let mut current = fragments
        .into_iter()
        .map(|(_, files)| files)
        .collect::<Vec<_>>();
    let fan_in = merge_fan_in.max(2);
    while current.len() > 1 {
        let mut next = Vec::with_capacity(current.len().div_ceil(fan_in));
        let mut values = current.into_iter();
        while let Some(mut fragment) = values.next() {
            for _ in 1..fan_in {
                let Some(mut following) = values.next() else {
                    break;
                };
                fragment.append(&mut following);
            }
            next.push(fragment);
        }
        current = next;
    }

    // Paths were sorted before contiguous partitioning, and fan-in only joins adjacent
    // shard fragments, so this vector is already in lexical path order.
    let parsed = current.pop().unwrap_or_default();
    let mut sources = BTreeMap::new();
    let mut first_error = None;
    for (path, result) in parsed {
        match result {
            Ok(source) => {
                sources.insert(path, source);
            }
            Err(error) if first_error.is_none() => first_error = Some(error),
            Err(_) => {}
        }
    }
    if let Some(error) = first_error {
        return Err(error);
    }
    Ok(sources)
}

type ParsedFile = (PathBuf, Result<SourceFile>);

fn parse_bucket(
    repo: &Path,
    paths: &[PathBuf],
    bucket: Vec<(usize, Range<usize>)>,
) -> Result<Vec<(usize, Vec<ParsedFile>)>> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .context("cannot initialize Tree-sitter Rust grammar")?;
    Ok(bucket
        .into_iter()
        .map(|(index, range)| {
            let files = range
                .map(|path_index| {
                    let path = &paths[path_index];
                    (path.clone(), parse_file(repo, path, &mut parser))
                })
                .collect();
            (index, files)
        })
        .collect())
}

fn parse_file(repo: &Path, path: &Path, parser: &mut Parser) -> Result<SourceFile> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("cannot read Rust source as UTF-8: {}", path.display()))?;
    let tree = parser
        .parse(&text, None)
        .ok_or_else(|| anyhow!("Tree-sitter did not return a syntax tree"))
        .with_context(|| format!("cannot parse Rust source {}", path.display()))?;
    let relative = relative_path(repo, path);
    Ok(SourceFile {
        path: path.to_path_buf(),
        relative,
        syntax: Arc::new(ParsedSource::new(text, tree)),
    })
}

fn partition_ranges(paths: &[PathBuf], count: usize) -> Result<Vec<Range<usize>>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let count = count.max(1).min(paths.len());
    if count == 1 {
        return Ok(std::iter::once(0..paths.len()).collect());
    }
    let weights = paths
        .iter()
        .map(|path| {
            fs::metadata(path)
                .with_context(|| format!("cannot inspect Rust source {}", path.display()))
                .map(|metadata| metadata.len().max(1))
        })
        .collect::<Result<Vec<_>>>()?;
    let total = weights.iter().sum::<u64>();
    let target = total.div_ceil(count as u64).max(1);
    let mut ranges = Vec::with_capacity(count);
    let mut start = 0;
    let mut weight = 0_u64;
    for (index, file_weight) in weights.into_iter().enumerate() {
        let remaining_files = paths.len() - index;
        let remaining_ranges = count - ranges.len();
        if index > start
            && ranges.len() < count - 1
            && weight + file_weight > target
            && remaining_files >= remaining_ranges
        {
            ranges.push(start..index);
            start = index;
            weight = 0;
        }
        weight += file_weight;
    }
    ranges.push(start..paths.len());
    Ok(ranges)
}

fn collect_rust_files(
    root: &Path,
    directory: &Path,
    policy: &IgnorePolicy,
    output: &mut Vec<PathBuf>,
) -> Result<()> {
    let entries: Vec<_> = fs::read_dir(directory)?.collect::<std::io::Result<Vec<_>>>()?;
    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if file_type.is_dir() {
            if !is_excluded(root, &path)
                && !policy.ignored_direct_child(&path, name_str.as_ref(), true)
            {
                collect_rust_files(root, &path, policy, output)?;
            }
        } else if file_type.is_file()
            && path.extension().and_then(|ext| ext.to_str()) == Some("rs")
            && !policy.ignored_direct_child(&path, name_str.as_ref(), false)
        {
            output.push(path);
        }
    }
    Ok(())
}
