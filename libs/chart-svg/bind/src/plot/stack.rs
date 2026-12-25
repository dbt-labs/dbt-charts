//! Stacked totals. Stacking itself (offsets, series order) is `crate::stack`; the stacked scale is
//! `domain::scale_for`.

use std::collections::HashMap;
use std::hash::Hash;

/// The tallest category total, `rows` being one panel's `(category, measures)` with the
/// category present. A stack piles positives up and negatives down separately, so only
/// positives count. A row of one measure with no value adds nothing; a wide row adds
/// its non-null measures, so a category of nulls totals 0.
pub fn max_total<'a, K: Hash + Eq>(rows: impl IntoIterator<Item = (K, &'a [Option<f64>])>) -> Option<f64> {
    let mut totals: HashMap<K, f64> = HashMap::new();
    for (category, measures) in rows {
        if let [None] = measures {
            continue;
        }
        *totals.entry(category).or_insert(0.0) += measures.iter().flatten().map(|v| v.max(0.0)).sum::<f64>();
    }
    totals.into_values().reduce(f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_sum_positives_only() {
        let rows: [(&str, &[Option<f64>]); 4] = [
            ("a", &[Some(3.0)]),
            ("a", &[Some(4.0)]),
            ("a", &[Some(-9.0)]),
            ("b", &[None]),
        ];
        assert_eq!(max_total(rows), Some(7.0));
    }

    #[test]
    fn wide_rows_sum_their_measures_and_a_null_row_totals_zero() {
        let rows: [(&str, &[Option<f64>]); 3] =
            [("a", &[Some(2.0), Some(3.0)]), ("b", &[Some(-1.0), None]), ("c", &[None, None])];
        assert_eq!(max_total(rows), Some(5.0));
        assert_eq!(max_total([("c", &[None, None][..])]), Some(0.0));
        assert_eq!(max_total::<&str>([]), None);
    }
}
