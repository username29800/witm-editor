//! witmed core: buffer, undo history and the modal editing state machine.
//!
//! This crate has no terminal or file-system dependencies so it can back a
//! TUI, a GUI or a web (wasm) frontend.

pub mod buffer;
pub mod editor;
pub mod i18n;
pub mod syntax;
pub mod text;

pub use buffer::{Document, Eol, Pos};
pub use i18n::Lang;
pub use editor::{
    BarAction, BarItem, Editor, Key, MemoryStorage, Mode, Phase, PromptKind, Storage, UiState,
};
