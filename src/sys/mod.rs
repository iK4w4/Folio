//! Everything that talks to Windows: the window, drawing, text, file
//! watching, the clipboard, spelling and threads.

pub mod assets;
pub mod blur;
pub mod clipboard;
pub mod com;
pub mod dialog;
pub mod draw;
pub mod drop;
pub mod gfx;
pub mod image;
pub mod ime;
pub mod pool;
pub mod pure;
pub mod shell;
pub mod single_instance;
pub mod spell;
pub mod text;
pub mod timing;
pub mod watcher;
pub mod wic;
pub mod window;
pub mod window_state;

/// A size in real pixels of the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PixelSize {
    pub width: u32,
    pub height: u32,
}
