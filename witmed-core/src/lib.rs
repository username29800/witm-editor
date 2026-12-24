//! witmed core: document, undo stack, modal state machine, completion and
//! syntax highlighting. No terminal or file-system code lives here, so the
//! crate also builds for `wasm32-unknown-unknown` (for a GUI or web frontend).

pub mod complete;
pub mod doc;
pub mod editor;
pub mod i18n;
pub mod storage;
pub mod syntax;
pub mod text;

pub use doc::{Document, Edit, Pos};
pub use editor::{BarItem, Config, Editor, Key, Mode, Phase, PickKind, PromptKind, Window};
pub use i18n::Lang;
pub use storage::{MemoryStorage, Snippets, Storage};
