//! PNG and PDF export of a finished board SVG: usvg shapes the text, resvg paints the
//! PNG, krilla writes the PDF. `chart-export png|pdf` and `dbt_charts._engine` both
//! call these, so the CLI and the engine cannot disagree.

use std::path::Path;

use usvg::fontdb::Database;

/// The emoji face a board's painted font stacks carry second (`style.font.emoji`).
const EMOJI_FAMILY: &str = "Noto Emoji";

/// Load `fonts_dir` plus the host's fonts (non-Latin scripts fall back to those).
///
/// Refuses a directory with no faces: an empty database paints every glyph invisible
/// and still exits 0, a wrong result that looks right.
pub fn build_fontdb(fonts_dir: &Path) -> Result<Database, String> {
    let mut db = Database::new();
    db.load_fonts_dir(fonts_dir);
    if db.is_empty() {
        return Err(format!("png/pdf: fonts dir {fonts_dir:?} resolved no font faces"));
    }
    db.load_system_fonts();
    // Generic CSS families resolve onto the faces we ship, never onto whatever the host
    // installs, so an export looks the same on every machine.
    db.set_serif_family("Source Serif 4");
    db.set_sans_serif_family("Inter Variable");
    db.set_monospace_family("Source Code Pro");
    Ok(db)
}

/// Parse `svg` with usvg, shaping text from `fonts_dir`.
///
/// Only `data:` images draw: usvg's default resolver reads any other `href` as a path
/// on this host, so a board could export the worker's files or hang it on `/dev/zero`.
/// Nested SVG images already resolve no path (`Tree::from_data_nested`).
pub fn parse_svg(svg: &str, fonts_dir: &Path) -> Result<usvg::Tree, String> {
    let mut options = usvg::Options {
        font_resolver: usvg::FontResolver {
            select_font: Box::new(select_font),
            select_fallback: usvg::FontResolver::default_fallback_selector(),
        },
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    *options.fontdb_mut() = build_fontdb(fonts_dir)?;
    usvg::Tree::from_str(svg, &options).map_err(|e| e.to_string())
}

/// usvg's own selector, except that `Inter` is the bundled Inter Variable (the face
/// `measure` lays it out with, never a host copy) and a stack with no served family
/// ends on the bundled sans rather than serif, as the measurer assumes.
///
/// The emoji face and the families after it are skipped unless the emoji face is asked for alone, as usvg asks for each family
/// of the stack to draw a glyph the line's own face lacks. A stack that carries it lists it second, so an unserved first
/// family would otherwise make it the line's face, and it shapes a table number's U+2007 U+200B padding as one missing cluster
/// that no text face's two glyphs can replace. The families after it are dropped too because a host font's U+2007 may not be a
/// digit wide.
fn select_font(
    font: &usvg::Font,
    fontdb: &mut std::sync::Arc<Database>,
) -> Option<usvg::fontdb::ID> {
    use usvg::fontdb::{Family, Query, Stretch, Style, Weight};
    use usvg::{FontFamily, FontStretch, FontStyle};

    let mut families: Vec<Family> = font
        .families()
        .iter()
        .take_while(|family| font.families().len() == 1 || !matches!(family, FontFamily::Named(name) if name == EMOJI_FAMILY))
        .map(|family| match family {
            FontFamily::Named(name) if name == "Inter" => Family::Name("Inter Variable"),
            FontFamily::Named(name) => Family::Name(name),
            FontFamily::Serif => Family::Serif,
            FontFamily::SansSerif => Family::SansSerif,
            FontFamily::Cursive => Family::Cursive,
            FontFamily::Fantasy => Family::Fantasy,
            FontFamily::Monospace => Family::Monospace,
        })
        .collect();
    families.push(Family::SansSerif);
    let stretch = match font.stretch() {
        FontStretch::UltraCondensed => Stretch::UltraCondensed,
        FontStretch::ExtraCondensed => Stretch::ExtraCondensed,
        FontStretch::Condensed => Stretch::Condensed,
        FontStretch::SemiCondensed => Stretch::SemiCondensed,
        FontStretch::Normal => Stretch::Normal,
        FontStretch::SemiExpanded => Stretch::SemiExpanded,
        FontStretch::Expanded => Stretch::Expanded,
        FontStretch::ExtraExpanded => Stretch::ExtraExpanded,
        FontStretch::UltraExpanded => Stretch::UltraExpanded,
    };
    let style = match font.style() {
        FontStyle::Normal => Style::Normal,
        FontStyle::Italic => Style::Italic,
        FontStyle::Oblique => Style::Oblique,
    };
    fontdb.query(&Query {
        families: &families,
        weight: Weight(font.weight()),
        stretch,
        style,
    })
}

/// Tiles are multiples of 4 px, so at a scale that is a multiple of 0.25 every tile edge
/// lands on a whole device pixel; at any other scale the repeat blurs across a pixel
/// boundary. An SVG that carries a `<pattern>` is rasterized at the nearest such scale.
pub fn pattern_safe_scale(svg: &str, scale: f32) -> f32 {
    if svg.contains("<pattern") {
        ((scale * 4.0).round() / 4.0).max(0.25)
    } else {
        scale
    }
}

/// `width * scale` and `height * scale` floored: a `0 0 1200 571.15` viewBox at scale 1
/// is `1200x571`, the size the engine has always exported.
pub fn png_pixel_dimensions(width: f32, height: f32, scale: f32) -> (u32, u32) {
    let px_w = (width * scale).floor().max(1.0) as u32;
    let px_h = (height * scale).floor().max(1.0) as u32;
    (px_w, px_h)
}

pub fn svg_to_png(svg: &str, scale: f32, fonts_dir: &Path) -> Result<Vec<u8>, String> {
    let scale = pattern_safe_scale(svg, scale);
    let tree = parse_svg(svg, fonts_dir)?;
    let (px_w, px_h) = png_pixel_dimensions(tree.size().width(), tree.size().height(), scale);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(px_w, px_h)
        .ok_or_else(|| format!("png dimensions {px_w}x{px_h} not representable"))?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().map_err(|e| e.to_string())
}

pub fn svg_to_pdf(svg: &str, fonts_dir: &Path) -> Result<Vec<u8>, String> {
    use krilla_svg::{SurfaceExt, SvgSettings};

    let tree = parse_svg(svg, fonts_dir)?;
    let size = krilla::geom::Size::from_wh(tree.size().width(), tree.size().height())
        .ok_or("pdf: svg has no drawable size")?;
    let mut document = krilla::Document::new();
    let mut page = document.start_page_with(krilla::page::PageSettings::new(size));
    let mut surface = page.surface();
    surface
        .draw_svg(&tree, size, SvgSettings::default())
        .ok_or("pdf: svg could not be drawn")?;
    surface.finish();
    page.finish();
    document.finish().map_err(|e| format!("{e:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patterned_svg_snaps_the_export_scale_to_a_quarter() {
        let patterned = r#"<svg><defs><pattern id="p" width="8" height="8"/></defs></svg>"#;
        assert_eq!(pattern_safe_scale(patterned, 1.3), 1.25);
        assert_eq!(pattern_safe_scale(patterned, 2.0), 2.0);
        assert_eq!(pattern_safe_scale(patterned, 0.1), 0.25, "a scale never snaps to nothing");
    }

    #[test]
    fn an_svg_without_a_pattern_keeps_the_scale_it_was_given() {
        assert_eq!(pattern_safe_scale("<svg><rect/></svg>", 1.3), 1.3);
    }

    #[test]
    fn png_dimensions_floor_a_fractional_viewbox() {
        assert_eq!(png_pixel_dimensions(1200.0, 571.15, 1.0), (1200, 571));
        assert_eq!(png_pixel_dimensions(1200.0, 571.6, 1.0), (1200, 571));
        assert_eq!(png_pixel_dimensions(300.6, 100.0, 2.0), (601, 200));
    }
}
