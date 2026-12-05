//! Filled regions from a boundary source.

use super::{Channel, GeoChartFields, GeoSource};
use crate::style::geoshape::GeoshapeChartStyle;
use model_derive::Model;

/// Map or geoshape chart (`type: map` / `type: geoshape`, synonyms of one model).
#[derive(Debug, Clone, PartialEq, Model)]
pub struct GeoshapeChart {
    #[flatten]
    pub map: GeoChartFields,
    /// Named GeoJSON boundary source, or inline GeoJSON spec.
    #[model(absent = "no boundary source")]
    pub geo: Option<GeoSource>,
    /// Data column to join against geographic data (map join key).
    #[model(absent = "no join column")]
    pub lookup: Option<Channel>,
    /// Data column mapped to the fill color, taking precedence over `color:` when both are set.
    #[model(absent = "no value encoding: the fill uses the static color")]
    pub value: Option<Channel>,
    /// Appearance overrides for this chart alone.
    #[model(filled, nullable, role = patch)]
    pub style: GeoshapeChartStyle,
}
