mod error;
mod git;
mod ignore;
mod mirror;
mod mirror_copy;
#[cfg(test)]
mod mirror_index;
pub(crate) mod mirror_stat;
pub(crate) mod source_state;
mod state_fs;
mod walk;

pub use error::RepositoryError;
pub use git::StateRepository;
pub use ignore::{IGNORE_FILE_NAME, IgnorePolicy, ignored_directory};
pub use mirror::SourceMirror;
pub(crate) use mirror::SyncSummary;
pub(crate) use source_state::{SOURCE_STATE_FILE, SourceState};
pub use state_fs::prepare_state_directory;
