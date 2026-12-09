use std::path::{Path, PathBuf};

use crate::{
    AdapterHost, Change, RecoveryOutcome, SnapshotManifest, SourceMirror, StateRepository,
    StorageError, Store,
    interstack::{interstack_drifted, refresh_interstack},
    repository::{SyncSummary, mirror_stat::path_stamp},
};

use super::engine_support::{adapter_fingerprints, languages_in_tree};
use super::legacy::{build_legacy_manifest, legacy_library_exists, remove_legacy_library};
use super::{PlanningInput, ScanExecutionError, execute_analysis_plans, plan_scan};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanReport {
    pub changed: Vec<Change>,
    pub languages: Vec<String>,
    pub snapshot_id: String,
}

pub struct ScanEngine {
    pub(super) repository: PathBuf,
    pub(super) git: Option<StateRepository>,
    pub(super) mirror: Option<SourceMirror>,
    pub(super) store: Store,
    pub(super) host: AdapterHost,
    pub(super) enabled_languages: Vec<String>,
}

impl ScanEngine {
    pub fn direct(
        repository: impl Into<PathBuf>,
        store: Store,
        host: AdapterHost,
        enabled_languages: Vec<String>,
    ) -> Self {
        Self {
            repository: repository.into(),
            git: None,
            mirror: None,
            store,
            host,
            enabled_languages,
        }
    }

    pub fn new(
        repository: impl Into<PathBuf>,
        git: StateRepository,
        store: Store,
        host: AdapterHost,
        enabled_languages: Vec<String>,
    ) -> Self {
        let mirror = SourceMirror::new(git.root().join("source"))
            .with_stat_cache(store.root().join("mirror-stat-v1"));
        Self {
            repository: repository.into(),
            git: Some(git),
            mirror: Some(mirror),
            store,
            host,
            enabled_languages,
        }
    }

    pub fn scan(&self) -> Result<ScanReport, ScanExecutionError> {
        let Some(git) = self.git.as_ref() else {
            return self.direct_scan(None);
        };
        let index_stamp = path_stamp(&git.git_index_path());
        self.scan_with(|mirror, repository, head| {
            mirror
                .sync_all_detailed(repository, head, index_stamp)
                .map(Some)
        })
    }

    pub fn scan_paths(&self, paths: &[PathBuf]) -> Result<ScanReport, ScanExecutionError> {
        if self.git.is_none() {
            return self.direct_scan(Some(paths));
        }
        self.scan_with(|mirror, repository, _| {
            mirror.sync_paths(repository, paths)?;
            Ok(None)
        })
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn state_repository(&self) -> &StateRepository {
        self.git
            .as_ref()
            .expect("ScanEngine::state_repository is only available for legacy mirror engines")
    }

    pub(crate) fn optional_state_repository(&self) -> Option<&StateRepository> {
        self.git.as_ref()
    }

    pub(super) fn mirror_git(&self) -> &StateRepository {
        self.git
            .as_ref()
            .expect("mirror mode requires a private Git state repository")
    }

    pub(super) fn mirror_root(&self) -> &SourceMirror {
        self.mirror
            .as_ref()
            .expect("mirror mode requires a source mirror")
    }

    fn scan_with(
        &self,
        synchronize: impl FnOnce(
            &SourceMirror,
            &Path,
            Option<&str>,
        ) -> Result<Option<SyncSummary>, crate::RepositoryError>,
    ) -> Result<ScanReport, ScanExecutionError> {
        let scan_started = crate::perf::start();
        let lock_started = crate::perf::start();
        let _guard = self.store.lock()?;
        if let Some(lock_started) = lock_started {
            crate::perf::emit("scan.lock_wait", lock_started.elapsed(), &[]);
        }
        let git = self.mirror_git();
        let mirror = self.mirror_root();
        let head = git.head_option()?;
        match self.store.recover_pending(head.as_deref())? {
            RecoveryOutcome::NoPending
            | RecoveryOutcome::Discarded
            | RecoveryOutcome::Published(_) => {}
        }

        let (current_id, manifest) = self.load_manifest_with_head(head.as_deref())?;
        let legacy_removed = remove_legacy_library(git.root())?;
        let sync_summary = synchronize(mirror, &self.repository, head.as_deref())?;
        let fast_clean = !legacy_removed
            && sync_summary
                .as_ref()
                .is_some_and(|summary| summary.clean_against_committed_head);

        let change_detection_started = crate::perf::start();
        let changes = if fast_clean {
            Vec::new()
        } else {
            git.reset_index()?;
            git.stage_source()?;
            git.source_changes()?
        };
        if let Some(change_detection_started) = change_detection_started {
            crate::perf::emit(
                "scan.source_change_detection",
                change_detection_started.elapsed(),
                &[
                    ("changed_files", changes.len() as u64),
                    ("fast_clean", u64::from(fast_clean)),
                ],
            );
        }

        let planning_started = crate::perf::start();
        let present_languages = match &sync_summary {
            Some(summary) => summary.present_languages.clone(),
            None => languages_in_tree(mirror.root())?,
        };
        let fingerprints = adapter_fingerprints(&self.host, &manifest)?;
        let input = PlanningInput {
            changes: changes.clone(),
            present_languages,
            enabled_languages: self.enabled_languages.clone(),
            adapter_fingerprints: Some(fingerprints),
            python_project_config_unchanged: super::python_config::project_config_unchanged(
                git,
                mirror.root(),
                &changes,
            ),
        };
        let plan = plan_scan(&self.store, &manifest, &input)?;
        if let Some(planning_started) = planning_started {
            crate::perf::emit(
                "scan.planning",
                planning_started.elapsed(),
                &[
                    ("present_languages", input.present_languages.len() as u64),
                    ("analysis_plans", plan.analyses.len() as u64),
                    (
                        "full_analysis_plans",
                        plan.analyses
                            .iter()
                            .filter(|analysis| analysis.full)
                            .count() as u64,
                    ),
                ],
            );
        }

        let interstack_drift = interstack_drifted(&plan.manifest);
        if !plan.needs_work()
            && changes.is_empty()
            && !legacy_removed
            && !interstack_drift
            && let Some(id) = current_id
        {
            if !fast_clean && let (Some(summary), Some(committed_head)) = (sync_summary, head) {
                let index_stamp = path_stamp(&git.git_index_path());
                mirror.save_committed_stat(summary.stat_entries, committed_head, index_stamp);
            }
            if let Some(scan_started) = scan_started {
                crate::perf::emit(
                    "scan.total",
                    scan_started.elapsed(),
                    &[("analysis_plans", 0), ("published", 0)],
                );
            }
            return Ok(ScanReport {
                changed: Vec::new(),
                languages: Vec::new(),
                snapshot_id: id,
            });
        }

        let languages = plan.languages();
        let analysis_plan_count = plan.analyses.len() as u64;
        let temporary = self.store.root().join("tmp");
        let analysis_started = crate::perf::start();
        let manifest = execute_analysis_plans(
            &self.store,
            &self.host,
            mirror.root(),
            &temporary,
            plan.manifest,
            &plan.analyses,
        )?;
        if let Some(analysis_started) = analysis_started {
            crate::perf::emit(
                "scan.analysis",
                analysis_started.elapsed(),
                &[("analysis_plans", analysis_plan_count)],
            );
        }
        let (manifest, _) = refresh_interstack(&self.store, mirror.root(), manifest)?;
        let publication_started = crate::perf::start();
        let (snapshot_id, committed_head) = self.commit_manifest_with_head(manifest)?;
        if let Some(summary) = sync_summary {
            let index_stamp = path_stamp(&git.git_index_path());
            mirror.save_committed_stat(summary.stat_entries, committed_head, index_stamp);
        }
        if let Some(publication_started) = publication_started {
            crate::perf::emit("scan.publication", publication_started.elapsed(), &[]);
        }
        if let Some(scan_started) = scan_started {
            crate::perf::emit(
                "scan.total",
                scan_started.elapsed(),
                &[("analysis_plans", analysis_plan_count), ("published", 1)],
            );
        }
        Ok(ScanReport {
            changed: changes,
            languages,
            snapshot_id,
        })
    }

    pub(super) fn load_manifest(
        &self,
    ) -> Result<(Option<String>, SnapshotManifest), ScanExecutionError> {
        let head = self.mirror_git().head_option()?;
        self.load_manifest_with_head(head.as_deref())
    }

    fn load_manifest_with_head(
        &self,
        head: Option<&str>,
    ) -> Result<(Option<String>, SnapshotManifest), ScanExecutionError> {
        let git = self.mirror_git();
        match self.store.current() {
            Ok((id, manifest)) => {
                if let Some(head) = head
                    && manifest.state_commit != head
                {
                    if legacy_library_exists(git.root())
                        && let Ok(migrated) =
                            build_legacy_manifest(&self.store, git.root(), head, &self.host)
                    {
                        let id = self.store.publish(&migrated)?;
                        return Ok((Some(id), migrated));
                    }
                    return Err(ScanExecutionError::new(format!(
                        "Lexicon snapshot state {} does not match private state {} and no recoverable publication exists",
                        manifest.state_commit, head
                    )));
                }
                if head.is_none() && !manifest.state_commit.is_empty() {
                    return Err(ScanExecutionError::new(
                        "Lexicon snapshot references private state but the state repository has no commit",
                    ));
                }
                Ok((Some(id), manifest))
            }
            Err(StorageError::NoCurrentSnapshot) => {
                if let Some(head) = head
                    && legacy_library_exists(git.root())
                    && let Ok(migrated) =
                        build_legacy_manifest(&self.store, git.root(), head, &self.host)
                {
                    let id = self.store.publish(&migrated)?;
                    return Ok((Some(id), migrated));
                }
                Ok((
                    None,
                    SnapshotManifest {
                        version: crate::storage::SNAPSHOT_VERSION,
                        state_commit: String::new(),
                        languages: Some(Vec::new()),
                    },
                ))
            }
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn commit_manifest_with_head(
        &self,
        manifest: SnapshotManifest,
    ) -> Result<(String, String), ScanExecutionError> {
        let git = self.mirror_git();
        let staged = crate::perf::start();
        if staged.is_some() {
            crate::perf::emit(
                "scan.publication_stage_all_start",
                std::time::Duration::ZERO,
                &[],
            );
        }
        git.stage_all()?;
        if let Some(staged) = staged {
            crate::perf::emit("scan.publication_stage_all", staged.elapsed(), &[]);
        }

        let git_state = crate::perf::start();
        let base = git.head_option()?.unwrap_or_default();
        let commit_required = base.is_empty() || git.has_staged_changes();
        if let Some(git_state) = git_state {
            crate::perf::emit("scan.publication_git_state", git_state.elapsed(), &[]);
        }

        let pending = crate::perf::start();
        if pending.is_some() {
            crate::perf::emit(
                "scan.publication_pending_start",
                std::time::Duration::ZERO,
                &[],
            );
        }
        let transaction = self
            .store
            .begin_scan_publication(&manifest, &base, commit_required)?;
        if let Some(pending) = pending {
            crate::perf::emit("scan.publication_pending", pending.elapsed(), &[]);
        }

        let commit = crate::perf::start();
        if commit.is_some() {
            crate::perf::emit(
                "scan.publication_git_commit_start",
                std::time::Duration::ZERO,
                &[],
            );
        }
        git.commit_state()?;
        if let Some(commit) = commit {
            crate::perf::emit("scan.publication_git_commit", commit.elapsed(), &[]);
        }

        let finish = crate::perf::start();
        if finish.is_some() {
            crate::perf::emit(
                "scan.publication_verify_start",
                std::time::Duration::ZERO,
                &[],
            );
        }
        let head = git.head()?;
        let result = self
            .store
            .finish_scan_publication(transaction, &head)
            .map_err(ScanExecutionError::from);
        if let Some(finish) = finish {
            crate::perf::emit(
                "scan.publication_verify",
                finish.elapsed(),
                &[("failed", u64::from(result.is_err()))],
            );
        }
        result.map(|snapshot_id| (snapshot_id, head))
    }
}
