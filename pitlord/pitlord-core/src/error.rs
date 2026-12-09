use std::fmt;

/// Typed error for Pitlord operations. CLI maps any `PitlordError` to exit code 2.
#[derive(Debug)]
pub enum PitlordError {
    InvalidInput(String),
    Snapshot(String),
    Arcana(String),
    Policy(String),
    Io(String),
    Timeout(String),
    Process(String),
}

impl PitlordError {
    pub fn invalid(msg: impl Into<String>) -> Self {
        Self::InvalidInput(msg.into())
    }

    pub fn snapshot(msg: impl Into<String>) -> Self {
        Self::Snapshot(msg.into())
    }

    pub fn arcana(msg: impl Into<String>) -> Self {
        Self::Arcana(msg.into())
    }

    pub fn policy(msg: impl Into<String>) -> Self {
        Self::Policy(msg.into())
    }

    pub fn io(msg: impl Into<String>) -> Self {
        Self::Io(msg.into())
    }

    pub fn timeout(msg: impl Into<String>) -> Self {
        Self::Timeout(msg.into())
    }

    pub fn process(msg: impl Into<String>) -> Self {
        Self::Process(msg.into())
    }
}

impl fmt::Display for PitlordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(m)
            | Self::Snapshot(m)
            | Self::Arcana(m)
            | Self::Policy(m)
            | Self::Io(m)
            | Self::Timeout(m)
            | Self::Process(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for PitlordError {}

impl From<std::io::Error> for PitlordError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

impl From<serde_json::Error> for PitlordError {
    fn from(err: serde_json::Error) -> Self {
        Self::InvalidInput(err.to_string())
    }
}
