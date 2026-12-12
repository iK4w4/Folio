//! Folio: fast, portable notes for Windows. Every note is a plain `.md` file
//! in `Notes/` beside the program. This crate is the whole program; `main.rs`
//! only starts it.
//!
//! The model and the editor's text logic carry no Windows types, so their
//! tests run on any machine; the window, drawing and screens are Windows.

// Drawing and message handling nest `if let` guards on purpose: each
// level names one thing that must exist before the next is touched.
#![allow(clippy::collapsible_if)]
// Screen-drawing functions take the frame's pieces as arguments.
#![allow(clippy::too_many_arguments)]

#[cfg(windows)]
pub mod app;
pub mod error;
pub mod model;
pub mod panic;
pub mod store;
#[cfg(windows)]
pub mod sys;
pub mod textedit;
pub mod ui;
pub mod unicode;

pub use error::{Error, Kind};

/// Start Folio and run until its window closes.
#[cfg(windows)]
pub fn run() -> error::Result<()> {
    app::run()
}

/// Folio is a Windows program; this only keeps the crate building elsewhere
/// so the model tests can run there.
#[cfg(not(windows))]
pub fn run() -> error::Result<()> {
    Err(Error::internal("Folio runs on Windows"))
}
