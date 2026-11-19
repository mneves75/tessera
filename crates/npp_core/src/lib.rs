//! Notepad++ v8.9.9 behavior with no UI and no Zed dependency.

pub mod about;
pub mod api;
pub mod change_history;
#[rustfmt::skip]
mod char_category_table;
pub mod char_class;
mod charclass;
pub mod codepage;
pub mod column_editor;
pub mod command_line;
pub mod comment;
pub mod doc;
pub mod formats;
pub mod hash;
pub mod keys;
pub mod lang_menu;
pub mod lexer_setup;
pub mod macros;
pub mod menu;
#[rustfmt::skip]
mod menu_table;
pub mod path_completion;
pub mod preferences;
pub mod print;
pub mod run;
pub mod search;
#[rustfmt::skip]
mod shortcut_table;
pub mod shortcuts;
pub mod snapshot;
pub mod sort;
pub mod split;
pub mod style_config;
pub mod summary;
pub mod symbols;
pub mod theme;
pub mod udl;
pub mod view_style;
