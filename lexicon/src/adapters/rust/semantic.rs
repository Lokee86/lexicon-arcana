use super::call_model::CallEvent;
use super::call_support::with_return_target_tracking;
use super::flow::Analyzer;
use super::model::{Context, FunctionInfo, ValueSet};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, btree_map::Entry};
use std::thread;

#[derive(Default)]
struct Propagation {
    returns: Vec<(usize, ValueSet)>,
    parameters: BTreeMap<(String, usize), ValueSet>,
    captures: BTreeMap<(String, String), ValueSet>,
    reads: Vec<(usize, HashSet<String>)>,
}

pub(crate) fn analyze(context: &mut Context, emit_files: Option<&BTreeSet<String>>) {
    let function_ids: Vec<String> = context.functions.keys().cloned().collect();
    if function_ids.is_empty() {
        return;
    }
    let id_to_index: HashMap<String, usize> = function_ids
        .iter()
        .enumerate()
        .map(|(index, id)| (id.clone(), index))
        .collect();

    let mut callers_of: HashMap<String, HashSet<usize>> = HashMap::new();
    let mut dirty: Vec<usize> = (0..function_ids.len()).collect();
    let mut iterations = 0u64;
    let mut total_evaluated = 0u64;

    for _ in 0..16 {
        if dirty.is_empty() {
            break;
        }
        iterations += 1;
        let iter_started = crate::perf::start();
        let iter_dirty = dirty.len() as u64;
        total_evaluated += iter_dirty;
        let fragments = scan_indices(context, &function_ids, &dirty, |context, batch| {
            let mut fragment = Propagation::default();
            for &(index, function) in batch {
                let (result, read_targets) =
                    with_return_target_tracking(|| Analyzer::new(context, function, false).run());
                fragment.returns.push((index, result.return_value));
                merge_values(&mut fragment.parameters, result.parameter_updates);
                merge_values(&mut fragment.captures, result.capture_updates);
                if !read_targets.is_empty() {
                    fragment.reads.push((index, read_targets));
                }
            }
            fragment
        });

        let mut next_dirty = BTreeSet::new();
        let mut changed_return_ids = Vec::new();
        for fragment in fragments {
            for (index, read_targets) in fragment.reads {
                for target in read_targets {
                    callers_of.entry(target).or_default().insert(index);
                }
            }
            for (index, value) in fragment.returns {
                let id = &function_ids[index];
                let changed = match context.return_values.get(id) {
                    Some(previous) => previous != &value,
                    None => true,
                };
                if changed {
                    context.return_values.insert(id.clone(), value);
                    changed_return_ids.push(id.clone());
                }
            }
            for ((target_id, param_idx), value) in fragment.parameters {
                let changed = match context
                    .propagated_parameters
                    .entry((target_id.clone(), param_idx))
                {
                    Entry::Occupied(mut entry) => entry.get_mut().merge(&value),
                    Entry::Vacant(entry) => {
                        entry.insert(value);
                        true
                    }
                };
                if changed && let Some(&index) = id_to_index.get(&target_id) {
                    next_dirty.insert(index);
                }
            }
            for ((target_id, name), value) in fragment.captures {
                let changed = match context.propagated_captures.entry((target_id.clone(), name)) {
                    Entry::Occupied(mut entry) => entry.get_mut().merge(&value),
                    Entry::Vacant(entry) => {
                        entry.insert(value);
                        true
                    }
                };
                if changed && let Some(&index) = id_to_index.get(&target_id) {
                    next_dirty.insert(index);
                }
            }
        }
        for id in changed_return_ids {
            if let Some(callers) = callers_of.get(&id) {
                next_dirty.extend(callers.iter().copied());
            }
        }
        if let Some(iter_started) = iter_started {
            crate::perf::emit(
                "rust.semantic_iter",
                iter_started.elapsed(),
                &[
                    ("iter", iterations),
                    ("dirty", iter_dirty),
                    ("next_dirty", next_dirty.len() as u64),
                ],
            );
        }
        dirty = next_dirty.into_iter().collect();
    }
    if crate::perf::enabled() {
        crate::perf::emit(
            "rust.semantic_fixpoint",
            std::time::Duration::ZERO,
            &[
                ("iterations", iterations),
                ("evaluated_functions", total_evaluated),
            ],
        );
    }

    let emit_indices: Vec<usize> = match emit_files {
        Some(allowed) => function_ids
            .iter()
            .enumerate()
            .filter(|(_, id)| {
                context
                    .functions
                    .get(*id)
                    .is_some_and(|function| allowed.contains(&function.source_path))
            })
            .map(|(index, _)| index)
            .collect(),
        None => (0..function_ids.len()).collect(),
    };
    let fragments = scan_indices(context, &function_ids, &emit_indices, |context, batch| {
        batch
            .iter()
            .map(|&(_, function)| {
                let events = Analyzer::new(context, function, true).run().calls;
                (function.id.clone(), events)
            })
            .collect::<Vec<_>>()
    });
    for (owner, events) in fragments.into_iter().flatten() {
        for event in events {
            emit_call(context, &owner, event);
        }
    }
}

fn scan_indices<T: Send>(
    context: &Context,
    function_ids: &[String],
    indices: &[usize],
    scan: impl Fn(&Context, &[(usize, &FunctionInfo)]) -> T + Sync,
) -> Vec<T> {
    if indices.is_empty() {
        return Vec::new();
    }
    let items: Vec<(usize, &FunctionInfo)> = indices
        .iter()
        .filter_map(|&index| {
            context
                .functions
                .get(&function_ids[index])
                .map(|function| (index, function))
        })
        .collect();
    if items.is_empty() {
        return Vec::new();
    }
    let workers = context.workers.min(items.len()).max(1);
    if workers <= 1 {
        return vec![scan(context, &items)];
    }
    thread::scope(|scope| {
        let handles = items
            .chunks(items.len().div_ceil(workers))
            .map(|chunk| {
                let scan = &scan;
                scope.spawn(move || scan(context, chunk))
            })
            .collect::<Vec<_>>();

        handles
            .into_iter()
            .map(|handle| handle.join().expect("Rust inference worker panicked"))
            .collect()
    })
}

fn merge_values<K: Ord>(output: &mut BTreeMap<K, ValueSet>, values: BTreeMap<K, ValueSet>) -> bool {
    let mut changed = false;
    for (key, value) in values {
        match output.entry(key) {
            Entry::Occupied(mut entry) => changed |= entry.get_mut().merge(&value),
            Entry::Vacant(entry) => {
                entry.insert(value);
                changed = true;
            }
        }
    }
    changed
}

fn emit_call(context: &mut Context, owner: &str, event: CallEvent) {
    if event.resolution.targets.is_empty() {
        context.facts.add_unresolved(
            owner,
            "calls",
            &event.expression,
            event.resolution.reason.unwrap_or("dynamic-target"),
            event.span,
        );
        return;
    }
    let relation = if event.resolution.possible || event.resolution.targets.len() > 1 {
        "possible-calls"
    } else {
        "calls"
    };
    for target in event.resolution.targets {
        context
            .facts
            .add_edge(owner, &target, relation, event.span.clone());
    }
}
