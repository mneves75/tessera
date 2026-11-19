//! Notepad++ v8.9.9 behavior with no UI and no Zed dependency.

pub mod about;
pub mod char_class;
pub mod codepage;
pub mod column_editor;
pub mod doc;
pub mod formats;
pub mod hash;
pub mod keys;
pub mod macros;
pub mod menu;
pub mod path_completion;
pub mod print;
pub mod run;
#[rustfmt::skip]
mod menu_table;
#[rustfmt::skip]
mod shortcut_table;
pub mod shortcuts;
pub mod sort;
pub mod summary;
pub mod symbols;
