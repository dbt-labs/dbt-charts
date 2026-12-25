use crate::{column_demand_of, row_number_column_by, FontBook, Typeface};

fn fonts() -> FontBook {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../src/dbt_charts/core/render/fonts"
    );
    FontBook::load_dir(dir).expect("shipped fonts load")
}

#[test]
fn the_row_number_column_fits_the_digits_or_the_header_plus_padding() {
    let fonts = fonts();
    let advance = |text: &str, face: Typeface, size: f64| fonts.measure_in(text, face, size);
    let digits = fonts.measure("99999", "Inter", 11.0).unwrap();
    let header = fonts.measure("Rank of the row", "Inter", 11.0).unwrap();
    let header_digits = fonts.measure(&"9".repeat(15), "Inter", 11.0).unwrap();
    assert_eq!(
        row_number_column_by(advance, "#", 12345, (Typeface::plain("Inter"), Typeface::plain("Inter")), 11.0, 8.0).unwrap(),
        digits + 16.0
    );
    assert_eq!(
        row_number_column_by(advance, "Rank of the row", 9, (Typeface::plain("Inter"), Typeface::plain("Inter")), 11.0, 8.5).unwrap(),
        header.max(header_digits) + 16.0
    );
}

#[test]
fn a_column_demands_its_p95_cell_plus_padding() {
    let fonts = fonts();
    let texts: Vec<String> = (1..=20).map(|n| "9".repeat(n)).collect();
    let widest_of_95 = fonts.measure(&texts[19], "Inter", 11.0).unwrap();
    let demand = column_demand_of(texts.iter().map(|t| fonts.measure_in(t, Typeface::plain("Inter"), 11.0)), 8.0).unwrap();
    assert_eq!(demand, widest_of_95 + 16.0);
    assert_eq!(column_demand_of([], 8.0).unwrap(), 16.0);
}

#[test]
fn serif_measures_under_the_authored_family_not_the_web_alias() {
    use crate::stand_in_family;
    assert_eq!(
        stand_in_family("'Source Serif 4 Web', 'Source Serif 4', Georgia, serif"),
        "'Source Serif 4', Georgia, serif"
    );
    assert_eq!(stand_in_family("Inter Variable, sans-serif"), "Inter");
}
