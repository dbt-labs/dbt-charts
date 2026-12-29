use super::*;

const THUMBNAIL: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="522.2" viewBox="0 0 1600 522.2" preserveAspectRatio="xMinYMin meet" style="display: block;" data-note="a > b"><rect width="9"/></svg>"##;

fn book() -> FontBook {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../dbt-charts/src/dbt_charts/core/render/fonts");
    FontBook::load_dir(&dir).expect("served faces")
}

fn drawn(thumbnail: Option<&str>, title: &str) -> String {
    let svg = titled_thumbnail(&book(), thumbnail, title, 224.0, 140.0, "#1f2937", "#ffffff").unwrap();
    roxmltree::Document::parse(&svg).unwrap_or_else(|e| panic!("{e}\n{svg}"));
    svg
}

/// The title is outlines, an emoji of the shipped face among them, since a picture in a page loads no font.
#[test]
fn a_title_is_outlined_below_the_boards_picture() {
    let svg = drawn(Some(THUMBNAIL), "L3: Costs & credits \u{2705}");
    assert!(svg.contains(r#"viewBox="0 0 224 178""#) && svg.contains("<path ") && !svg.contains("<text"), "{svg}");
    assert!(svg.contains("<title>L3: Costs &amp; credits \u{2705}</title>"), "{svg}");
    let nested = svg.split("<svg ").nth(2).unwrap().split("<rect").next().unwrap();
    assert!(nested.starts_with(r#"x="0" y="0" width="224" height="140" preserveAspectRatio="xMinYMin slice""#), "{nested}");
    assert!(nested.contains(r#"viewBox="0 0 1600 522.2""#) && !nested.contains("1600\" height") && !nested.contains("meet"), "{nested}");
}

/// Every outline stays in the footer, between its paddings, however long the title.
#[test]
fn an_outlined_title_fits_the_footer() {
    for title in ["Costs", "A board whose title is far too long for the footer of one card"] {
        let book = book();
        let shown = cut_title(&book, title, 224.0).unwrap();
        assert_eq!(shown == title, title == "Costs", "{shown}");
        let path = book.outline(&shown, &TITLE_FONT, TITLE_TRACKING * TITLE_SIZE).unwrap().unwrap();
        let numbers: Vec<f64> = path.split(|c: char| c.is_alphabetic() || c == ' ').filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect();
        for point in numbers.chunks(2) {
            assert!((-1.0..=200.0).contains(&point[0]) && (-14.0..=5.0).contains(&point[1]), "{point:?} of {title}");
        }
    }
}

/// A title the shipped faces cannot draw is text, and a board with no picture still names itself.
#[test]
fn a_title_in_another_script_is_text() {
    let svg = drawn(None, "\u{58f2}\u{4e0a} <Q1>");
    assert!(svg.contains("\u{58f2}\u{4e0a} &lt;Q1&gt;</text>") && !svg.contains("<path"), "{svg}");
    assert_eq!(svg.matches("<svg").count(), 1, "{svg}");
}
