//! What the preview draws beyond Markdown: formulas (U4), AST parsing and MiaoYan-parity view (U16).

mod assets;
pub mod math;
pub mod parse;
pub mod view;

pub use view::NotePreviewView;

/// Preview and PNG export share one lazy font index. An SVG may never load another image,
/// whether the reference names a file, a URL, or an embedded bitmap.
pub(crate) fn parse_svg(bytes: &[u8]) -> Result<resvg::usvg::Tree, resvg::usvg::Error> {
    use resvg::usvg::{FontdbResolver, ImageHrefResolver, Options, Resolvers, Tree};
    use std::sync::LazyLock;

    static FONTS: LazyLock<FontdbResolver> = LazyLock::new(FontdbResolver::system);
    let resolvers = Resolvers {
        image_href: ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
        font: &*FONTS,
    };
    Tree::from_data(bytes, &Options::default(), &resolvers)
}
