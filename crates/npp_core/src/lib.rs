//! Notepad++ v8.9.9 behavior with no UI and no Zed dependency.

pub mod menu;
#[rustfmt::skip]
mod menu_table;
pub mod char_panel;
pub mod clipboard_history;
pub mod codepage;
pub mod doc;
pub mod doc_list;
pub mod file_browser;
pub mod function_list;
pub mod project;
