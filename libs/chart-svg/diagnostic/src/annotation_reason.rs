//! The words of an annotation anchor that names no category of a text axis (`_annotations.py`: `_AnchorResolver.category`'s `_Invalid` reasons,
//! the ones `ERR-ANNOTATION-INVALID` carries).

/// A value that is no category of the `axis` column: `shown` is the value as Python prints it.
pub fn not_a_category(axis: &str, shown: &str, categories: &[String]) -> String {
    format!("{shown} is not a category of the {axis} column; categories: {}", categories.join(", "))
}

/// A computed anchor (`avg()`, `now()`) on a text `axis`.
pub fn computed_on_a_category(computed: &str, axis: &str) -> String {
    format!("{computed} on a category {axis}")
}

/// Production's payload error for annotations over a date x drawn on a point scale (an ordinal date x), which only a time scale maps.
pub fn date_x_needs_a_time_scale(chart_id: &str, index: usize) -> crate::Diagnostic {
    crate::diag::err_annotation_payload(chart_id, index, "annotations on a date x need its time scale, not a point scale")
}

/// A trend on a text `axis`, whose fit needs a number or date.
pub fn trend_on_a_category(axis: &str) -> String {
    let needs = if axis == "x" { "a number or date x" } else { "a number y" };
    format!("a trend on a category {axis}; fits need {needs}")
}
