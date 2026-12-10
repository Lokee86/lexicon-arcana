//! Native entry points shared by the Arcana CLI and linked operator hosts.

pub use crate::cli::{
    CliParseError, Command, ImportFactsCommand, ProtocolCommand, QueryCommand, SemanticQueryCommand,
    SyncCommand, USAGE, UpdateFactsCommand, VectorizeCommand, parse,
};
pub use crate::cli_commands::{CliCommandError, run_import_facts};
pub use crate::cli_protocol::run_protocol;
pub use crate::cli_query::run_query;
pub use crate::cli_sync::{SyncError, run_sync, run_sync_with_executable};
pub use crate::cli_update::run_update_facts;
pub use crate::cli_vectors::{run_semantic_query, run_vectorize};
