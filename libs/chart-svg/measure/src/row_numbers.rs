//! The width of a table's row-number column.

use crate::{Measure, Typeface};

impl Measure<'_> {
    /// [`row_number_column_by`] measured with this handle's fonts.
    pub fn row_number_column(
        &self,
        header: &str,
        total_rows: usize,
        body: Typeface,
        header_face: Typeface,
        font_size: f64,
        cell_padding: f64,
    ) -> Result<f64, String> {
        row_number_column_by(
            |text, face, size| self.fonts.measure_in(text, face, size),
            header,
            total_rows,
            (body, header_face),
            font_size,
            cell_padding,
        )
    }
}

/// Sized from the digits of the total row count, never the page's, so the
/// column is the same width on every page: the wider of that many nines
/// and the header label, plus both cell paddings. `advance(text, face,
/// size)` is the caller's measurer.
pub fn row_number_column_by(
    advance: impl Fn(&str, Typeface, f64) -> Result<f64, String>,
    header: &str,
    total_rows: usize,
    (body, header_face): (Typeface, Typeface),
    font_size: f64,
    cell_padding: f64,
) -> Result<f64, String> {
    let digits = total_rows
        .max(1)
        .to_string()
        .len()
        .max(header.chars().count());
    let text_w = advance(&"9".repeat(digits), body, font_size)?
        .max(advance(header, header_face, font_size)?);
    Ok(text_w + cell_padding.trunc() * 2.0)
}
