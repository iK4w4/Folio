//! The one error type of the program. A failure carries its kind (the names
//! 1.1.0 used), a sentence in plain words, the file it is about when it is
//! about one, and the reason the system gave.

use std::fmt;
use std::path::{Path, PathBuf};

/// What kind of failure, as the data layer of 1.1.0 names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A file or folder name that cannot be used.
    InvalidName,
    /// The file is not there.
    NotFound,
    /// A file of that name is already there.
    NameExists,
    /// Over the size limit.
    TooLarge,
    /// The file changed underneath, or a state that does not allow the step.
    Conflict,
    /// A file whose content is broken.
    Corrupt,
    /// Some of the work was done and some was not.
    Partial,
    /// Reading or writing failed.
    Io,
    /// None of the above: a fault of the program itself.
    Internal,
}

impl Kind {
    /// The name 1.1.0 gives this kind.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidName => "invalid_name",
            Self::NotFound => "not_found",
            Self::NameExists => "name_exists",
            Self::TooLarge => "too_large",
            Self::Conflict => "conflict",
            Self::Corrupt => "corrupt",
            Self::Partial => "partial",
            Self::Io => "io",
            Self::Internal => "internal",
        }
    }
}

/// One failure, anywhere in the program.
#[derive(Debug)]
pub struct Error {
    pub kind: Kind,
    /// What went wrong, in plain words.
    pub message: String,
    /// The file it is about, when it is about one.
    pub path: Option<PathBuf>,
    /// The reason the system gave, when it gave one.
    pub cause: Option<std::io::Error>,
}

impl Error {
    pub fn new(kind: Kind, message: impl Into<String>) -> Error {
        Error {
            kind,
            message: message.into(),
            path: None,
            cause: None,
        }
    }

    /// A failure about one file or folder.
    pub fn at(kind: Kind, message: impl Into<String>, path: impl AsRef<Path>) -> Error {
        Error::new(kind, message).with_path(path)
    }

    /// A failure the system explained.
    pub fn caused(kind: Kind, message: impl Into<String>, cause: std::io::Error) -> Error {
        Error::new(kind, message).with_cause(cause)
    }

    /// A fault of the program itself. Logged with its place; never shown raw.
    pub fn internal(message: impl Into<String>) -> Error {
        Error::new(Kind::Internal, message)
    }

    pub fn with_path(mut self, path: impl AsRef<Path>) -> Error {
        self.path = Some(path.as_ref().to_path_buf());
        self
    }

    pub fn with_cause(mut self, cause: std::io::Error) -> Error {
        self.cause = Some(cause);
        self
    }

    /// The same failure about another file.
    pub fn set_kind(mut self, kind: Kind) -> Error {
        self.kind = kind;
        self
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)?;
        if let Some(path) = &self.path {
            write!(f, " — {}", path.display())?;
        }
        if let Some(cause) = &self.cause {
            let reason = cause.to_string();
            if reason != self.message {
                write!(f, ": {reason}")?;
            }
        }
        Ok(())
    }
}

/// Every fallible function of the program returns this.
pub type Result<T> = std::result::Result<T, Error>;

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(cause: std::io::Error) -> Error {
        Error {
            kind: Kind::Io,
            message: cause.to_string(),
            path: None,
            cause: Some(cause),
        }
    }
}

/// A Windows failure is an I/O failure with the system's own words.
#[cfg(windows)]
impl From<windows::core::Error> for Error {
    fn from(cause: windows::core::Error) -> Error {
        Error::from(std::io::Error::from(cause))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_keeps_the_name_110_used() {
        let names: Vec<&str> = [
            Kind::InvalidName,
            Kind::NotFound,
            Kind::NameExists,
            Kind::TooLarge,
            Kind::Conflict,
            Kind::Corrupt,
            Kind::Partial,
            Kind::Io,
            Kind::Internal,
        ]
        .into_iter()
        .map(Kind::as_str)
        .collect();
        assert_eq!(
            names,
            [
                "invalid_name",
                "not_found",
                "name_exists",
                "too_large",
                "conflict",
                "corrupt",
                "partial",
                "io",
                "internal"
            ]
        );
    }

    #[test]
    fn a_failure_shows_its_message_its_file_and_the_system_reason() {
        let cause = std::io::Error::from_raw_os_error(5); // access denied
        let error = Error::caused(Kind::Io, "cannot save the note", cause).with_path("Notes/a.md");
        assert_eq!(
            error.to_string(),
            format!(
                "cannot save the note — Notes/a.md: {}",
                std::io::Error::from_raw_os_error(5)
            )
        );
        assert_eq!(error.kind.as_str(), "io");
    }

    #[test]
    fn the_system_reason_is_not_repeated() {
        let error: Error = std::io::Error::from_raw_os_error(2).into();
        assert_eq!(
            error.to_string(),
            std::io::Error::from_raw_os_error(2).to_string()
        );
        assert_eq!(error.kind, Kind::Io);
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_failure_is_an_io_failure() {
        let error: Error = windows::core::Error::from(windows::Win32::Foundation::E_FAIL).into();
        assert_eq!(error.kind, Kind::Io);
        assert_eq!(
            error.cause.as_ref().and_then(|cause| cause.raw_os_error()),
            Some(0x8000_4005u32 as i32),
            "E_FAIL, as the system tells it"
        );
        assert!(!error.to_string().is_empty());
    }

    #[test]
    fn an_internal_failure_is_its_own_kind() {
        assert_eq!(
            Error::internal("a step ran out of order").kind,
            Kind::Internal
        );
        assert_eq!(
            Error::at(Kind::NotFound, "no such note", "Trash/a.md")
                .path
                .as_deref(),
            Some(std::path::Path::new("Trash/a.md"))
        );
    }
}
