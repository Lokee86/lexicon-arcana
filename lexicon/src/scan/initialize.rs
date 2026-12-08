use crate::{
    AnalysisPlan, RecoveryOutcome, SnapshotManifest, interstack::refresh_interstack,
    repository::mirror_stat::path_stamp,
};

use super::engine::ScanEngine;
use super::legacy::remove_legacy_library;
use super::{ScanExecutionError, ScanReport, execute_analysis_plans};

impl ScanEngine {
    pub(crate) fn initialize_full_locked(&self) -> Result<ScanReport, ScanExecutionError> {
        let head = self.git.head_option()?;
        match self.store.recover_pending(head.as_deref())? {
            RecoveryOutcome::NoPending
            | RecoveryOutcome::Discarded
            | RecoveryOutcome::Published(_) => {}
        }
        let sync_summary = self
            .mirror
            .sync_all_detailed(&self.repository, None, None)?;
        remove_legacy_library(self.git.root())?;

        let languages = sync_summary
            .present_languages
            .into_iter()
            .filter(|language| {
                crate::languages::language_enabled(language, &self.enabled_languages)
            })
            .collect::<Vec<_>>();
        let plans = languages
            .iter()
            .map(|language| AnalysisPlan {
                language: language.clone(),
                full: true,
                known_present: true,
                changed_files: Vec::new(),
                added_files: Vec::new(),
                removed_files: Vec::new(),
                context_files: Vec::new(),
            })
            .collect::<Vec<_>>();
        let manifest = SnapshotManifest {
            version: crate::storage::SNAPSHOT_VERSION,
            state_commit: String::new(),
            languages: Some(Vec::new()),
        };
        let temporary = self.store.root().join("tmp");
        let manifest = execute_analysis_plans(
            &self.store,
            &self.host,
            self.mirror.root(),
            &temporary,
            manifest,
            &plans,
        )?;
        let (manifest, _) = refresh_interstack(&self.store, self.mirror.root(), manifest)?;
        let (snapshot_id, committed_head) = self.commit_manifest_with_head(manifest)?;
        let index_stamp = path_stamp(&self.git.git_index_path());
        self.mirror
            .save_committed_stat(sync_summary.stat_entries, committed_head, index_stamp);
        Ok(ScanReport {
            changed: Vec::new(),
            languages,
            snapshot_id,
        })
    }
}
