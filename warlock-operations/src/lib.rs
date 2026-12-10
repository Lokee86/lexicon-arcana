//! Host-neutral Warlock tool definitions and native repository operations.

mod arcana;
mod catalog;
mod lexicon;
mod manual;
mod pitlord;
mod workspace;

pub use catalog::{Operation, TOOLSET_VERSION, catalog};
pub use manual::{Skill, help, skills};
pub use workspace::{Configuration, PreparedCall, Workspace};

use serde_json::{Value, json};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: String,
    pub message: String,
}

impl Error {
    pub(crate) fn new(code: impl Into<String>, message: impl ToString) -> Self {
        Self {
            code: code.into(),
            message: message.to_string(),
        }
    }

    pub fn value(&self) -> Value {
        json!({"error": {"code": self.code, "message": self.message}})
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.message.fmt(output)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::new("local_error", error)
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::new("invalid_json", error)
    }
}

/// Preserve decision evidence and artifact handles in bounded agent outputs.
pub fn bounded_result(value: Value, limit: usize) -> Value {
    let text = value.to_string();
    if text.len() <= limit {
        return value;
    }
    let mut summary = serde_json::Map::new();
    for key in [
        "snapshot",
        "before",
        "after",
        "state",
        "passed",
        "exit_code",
        "artifact",
        "sync_error",
        "error",
        "offset",
        "next_offset",
        "total",
    ] {
        if let Some(field) = value.get(key) {
            summary.insert(key.to_owned(), field.clone());
        }
    }
    for key in ["offset", "next_offset", "total"] {
        if !summary.contains_key(key)
            && let Some(field) = value.get("result").and_then(|result| result.get(key))
        {
            summary.insert(key.to_owned(), field.clone());
        }
    }
    summary.insert("output_truncated".to_owned(), json!(true));
    summary.insert(
        "hint".to_owned(),
        json!("Narrow the query, use pagination, or set save_report for a Pitlord report."),
    );
    let end = text.floor_char_boundary((limit / 4).min(text.len()));
    summary.insert("preview".to_owned(), json!(&text[..end]));
    Value::Object(summary)
}
