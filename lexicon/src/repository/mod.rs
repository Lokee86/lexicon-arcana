mod error;
mod git;
mod ignore;
mod mirror;
mod mirror_copy;
#[cfg(test)]
mod mirror_index;
pub(crate) mod mirror_stat;
mod state_fs;
mod walk;

pub use error::RepositoryError;
pub use git::StateRepository;
pub use ignore::{IGNORE_FILE_NAME, IgnorePolicy, ignored_directory};
pub use mirror::SourceMirror;
pub(crate) use mirror::SyncSummary;
pub use state_fs::prepare_state_directory;
