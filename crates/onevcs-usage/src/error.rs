//! What reading a store can fail with.

use std::path::PathBuf;

/// The result of reading a record.
pub type Result<T> = std::result::Result<T, Error>;

/// Why a record, or a file of them, could not be read.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// A file or directory of the store could not be read.
    Io {
        /// What was being read.
        path: PathBuf,
        /// What the system answered.
        source: std::io::Error,
    },
    /// A line is not a record this build reads. The lines after it are still read.
    Malformed {
        /// The file holding the line.
        path: PathBuf,
        /// The line's number, from 1.
        line: u64,
        /// What is wrong with it.
        reason: String,
    },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "cannot read {}: {source}", path.display()),
            Self::Malformed { path, line, reason } => {
                write!(
                    f,
                    "{}:{line} is not a usage record: {reason}",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Malformed { .. } => None,
        }
    }
}
