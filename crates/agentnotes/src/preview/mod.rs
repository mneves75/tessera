//! What the preview draws beyond Markdown: formulas (U4), AST parsing and MiaoYan-parity view (U16).

pub mod math;
pub mod parse;
pub mod view;

pub use view::NotePreviewView;
