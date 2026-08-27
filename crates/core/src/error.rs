//! Loader errors.
//!
//! These are the product, not plumbing. `autoeval validate` exists so that a hand-written
//! dataset or judge file fails with a message naming the file, the line and the fix — the
//! alternative is a serde error about an enum variant thirty frames from the file it came from.
//!
//! Every error therefore carries a [`Location`], and every message says what was expected
//! rather than only what was found.

use std::fmt;
use std::path::{Path, PathBuf};

/// Where an error happened. Rendered `path:line` when the line is known, `path` otherwise —
/// the form editors and terminals already know how to jump to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub path: PathBuf,
    pub line: Option<usize>,
}

impl Location {
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            line: None,
        }
    }

    /// `line` is 1-based, as an editor counts.
    pub fn line(path: impl Into<PathBuf>, line: usize) -> Self {
        Self {
            path: path.into(),
            line: Some(line),
        }
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(n) => write!(f, "{}:{n}", self.path.display()),
            None => write!(f, "{}", self.path.display()),
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{location}: {kind}")]
pub struct Error {
    pub location: Location,
    #[source]
    pub kind: ErrorKind,
}

impl Error {
    pub fn new(location: Location, kind: ErrorKind) -> Self {
        Self { location, kind }
    }

    /// A validation failure — the common case, and the one whose wording matters.
    pub fn invalid(location: Location, message: impl Into<String>) -> Self {
        Self::new(location, ErrorKind::Invalid(message.into()))
    }

    pub fn io(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Self::new(Location::file(path.as_ref()), ErrorKind::Io(source))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ErrorKind {
    #[error("cannot read file: {0}")]
    Io(#[source] std::io::Error),

    #[error("invalid JSON: {0}")]
    Json(#[source] serde_json::Error),

    /// Boxed: `toml::de::Error` carries its own source span and is large enough to bloat
    /// every `Result` in the crate if stored inline.
    #[error("invalid TOML: {0}")]
    Toml(#[source] Box<toml::de::Error>),

    /// Our own rules, as prose. The string is user-facing and is what tests assert on.
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// A problem that does not stop the load but that a reader should see.
///
/// Warnings exist because some configurations are legal, do what they say, and are still almost
/// never what someone meant — `repeats = 2` with `vote = "majority"` being the motivating case
/// (`docs/CONTRACTS.md` §7). Refusing them would be wrong; staying silent would be worse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub location: Location,
    pub message: String,
}

impl Warning {
    pub fn new(location: Location, message: impl Into<String>) -> Self {
        Self {
            location,
            message: message.into(),
        }
    }
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.location, self.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_renders_in_the_form_editors_can_jump_to() {
        assert_eq!(Location::file("data.jsonl").to_string(), "data.jsonl");
        assert_eq!(Location::line("data.jsonl", 7).to_string(), "data.jsonl:7");
    }

    #[test]
    fn error_leads_with_where_then_what() {
        let e = Error::invalid(Location::line("d.jsonl", 3), "id must not be empty");
        assert_eq!(e.to_string(), "d.jsonl:3: id must not be empty");
    }
}
