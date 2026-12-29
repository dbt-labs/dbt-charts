//! The markdown board front-end for Python readers: a `.md` file read as a board, as the engine reads it.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::board::{key_to_py, to_py};

/// Whether markdown `text` holds a chart fence, without reading what is in it.
#[pyfunction]
fn has_chart_fence(text: &str) -> bool {
    yaml::markdown::has_chart_fence(text)
}

/// Whether a markdown file is a board: any readable one in a boards directory, a named one with a chart fence, else
/// one whose frontmatter holds a `board:` key.
#[pyfunction]
fn is_markdown_board_content(text: &str, in_boards: bool, named: bool) -> bool {
    yaml::markdown::is_markdown_board_content(text, in_boards, named)
}

/// A markdown board as `(board, metadata, fences)`: the board mapping (the frontmatter's `board:` block, then the
/// `rows:` the body makes), the frontmatter's other keys, and each chart fence as `(first_line, last_line, row)`, its
/// 0-based inclusive lines in the file and its index in `rows:`. A frontmatter or fence the engine cannot read is a
/// `ValueError`.
#[pyfunction]
#[allow(clippy::type_complexity)]
fn read_markdown_board<'py>(
    py: Python<'py>,
    text: &str,
) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyDict>, Vec<(usize, usize, usize)>)> {
    let parsed = yaml::markdown::parse_markdown_board(text).map_err(|diagnostics| {
        let messages: Vec<String> = diagnostics.iter().map(ToString::to_string).collect();
        PyValueError::new_err(messages.join("\n"))
    })?;
    let metadata = PyDict::new(py);
    for (key, entry) in &parsed.metadata {
        metadata.set_item(key_to_py(py, entry.key_kind, key)?, to_py(py, &entry.value)?)?;
    }
    let fences = parsed.fences.iter().map(|f| (f.first_line, f.last_line, f.row)).collect();
    Ok((to_py(py, &parsed.board)?, metadata, fences))
}

/// The image destinations markdown `text` writes, standalone or inline, in document order; text in a code
/// span or fence is not an image.
#[pyfunction]
fn markdown_image_urls(text: &str) -> Vec<String> {
    mdparse::types::image_urls(&mdparse::parse(text)).into_iter().map(str::to_string).collect()
}

/// The project image files markdown `text` writes, by destination, in document order: [`markdown_image_urls`] less remote
/// and `data:` images, boards and folders.
#[pyfunction]
fn markdown_project_images(text: &str) -> Vec<String> {
    mdparse::types::image_urls(&mdparse::parse(text)).into_iter().filter(|url| mdparse::types::is_project_image(url)).map(str::to_string).collect()
}

/// The board paths markdown `text` writes as images, each of which draws that board's card, in document order.
#[pyfunction]
fn markdown_board_cards(text: &str) -> Vec<String> {
    mdparse::types::image_urls(&mdparse::parse(text)).into_iter().filter(|url| mdparse::types::is_board_path(url)).map(str::to_string).collect()
}

/// The intrinsic `(width, height)` in pixels of the image a `data:` URI carries, or `None` for an intact
/// payload with no measurable size (an unknown format, an SVG with no pixel size). A malformed payload or
/// a URL that is not a `data:` URI raises `ValueError`.
#[pyfunction]
fn image_size(url: &str) -> PyResult<Option<(f64, f64)>> {
    if !mdsvg::images::is_data_uri(url) {
        return Err(PyValueError::new_err(format!("image_size reads a data: URI, got {url:?}")));
    }
    let size = mdsvg::images::data_uri_image_size(url).map_err(PyValueError::new_err)?;
    Ok(size.map(|size| (size.width, size.height)))
}

/// Markdown `text` drawn as a standalone `<svg>` `width` wide in the default markdown style, with
/// `padding` around it, in the faces of `fonts`.
#[pyfunction]
fn render_markdown(text: &str, width: f64, padding: f64, fonts: &crate::render::ShapedFonts) -> PyResult<String> {
    let drawn = mdsvg::render(text, width, padding, mdsvg::Style::default(), &fonts.0).map_err(PyValueError::new_err)?;
    Ok(print::print(&[drawn.svg()]))
}

/// A board's `thumbnail` drawn `width` by `height` over a footer with its `title` in `ink` on `paper`: the picture
/// a board card loads when its author wrote no title.
#[pyfunction]
#[pyo3(signature = (thumbnail, title, *, width, height, ink, paper, fonts))]
#[allow(clippy::too_many_arguments)]
fn titled_thumbnail(thumbnail: Option<&str>, title: &str, width: f64, height: f64, ink: &str, paper: &str, fonts: &crate::render::ShapedFonts) -> PyResult<String> {
    mdsvg::card::titled_thumbnail(&fonts.0, thumbnail, title, width, height, ink, paper).map_err(PyValueError::new_err)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(has_chart_fence, m)?)?;
    m.add_function(wrap_pyfunction!(is_markdown_board_content, m)?)?;
    m.add_function(wrap_pyfunction!(read_markdown_board, m)?)?;
    m.add_function(wrap_pyfunction!(markdown_image_urls, m)?)?;
    m.add_function(wrap_pyfunction!(markdown_project_images, m)?)?;
    m.add_function(wrap_pyfunction!(markdown_board_cards, m)?)?;
    m.add_function(wrap_pyfunction!(image_size, m)?)?;
    m.add_function(wrap_pyfunction!(render_markdown, m)?)?;
    m.add_function(wrap_pyfunction!(titled_thumbnail, m)?)?;
    Ok(())
}
