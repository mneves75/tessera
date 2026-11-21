//! Notepad++ v8.9.9 behavior with no UI and no Zed dependency.

pub mod about;
pub mod api;
pub mod auto_insert;
pub mod backup;
pub mod brace;
pub mod change_history;
#[rustfmt::skip]
mod char_category_table;
pub mod char_class;
pub mod char_panel;
mod charclass;
pub mod clipboard_history;
pub mod codepage;
pub mod column_editor;
pub mod command_line;
pub mod comment;
pub mod dark_mode;
pub mod date_time;
pub mod doc;
pub mod doc_list;
pub mod file_browser;
pub mod file_state;
pub mod formats;
pub mod function_list;
pub mod hash;
pub mod keys;
pub mod lang_menu;
pub mod large_file;
pub mod lexer_setup;
pub mod macros;
pub mod menu;
#[rustfmt::skip]
mod menu_table;
pub mod path_completion;
pub mod preferences;
pub mod print;
pub mod project;
pub mod recent_files;
pub mod run;
pub mod search;
#[rustfmt::skip]
mod shortcut_table;
pub mod shortcut_mapper;
pub mod shortcuts;
pub mod smart_highlight;
pub mod snapshot;
pub mod sort;
pub mod split;
pub mod style_config;
pub mod summary;
pub mod symbols;
pub mod tab_bar;
pub mod theme;
pub mod udl;
pub mod url;
pub mod view_style;
pub mod xml_tags;
