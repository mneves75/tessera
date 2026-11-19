//! Notepad++ v8.9.9 behavior with no UI and no Zed dependency.

pub mod api;
pub mod menu;
#[rustfmt::skip]
mod menu_table;
#[rustfmt::skip]
mod char_category_table;
mod charclass;
pub mod codepage;
pub mod comment;
pub mod doc;
pub mod formats;
pub mod lang_menu;
pub mod lexer_setup;
pub mod search;
pub mod snapshot;
pub mod style_config;
pub mod theme;
pub mod udl;
pub mod view_style;
