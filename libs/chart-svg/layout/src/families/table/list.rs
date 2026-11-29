//! A `list: true` column's law, the one copy the engine's table and `chart-renderer`'s both draw by. Each cell holds a list
//! and paints one value per line, so a row opens to the most lines any of its lists holds: the table keeps a gutter left of
//! its first column for each opening row's chevron. A host that ships the page runtime draws every list shut and publishes
//! the height it opens to, for the runtime to open from the chevron; any other render draws them open.

use scene::{Attrs, Chars, Escape, Node, Role, Run, Shape};

/// The gutter left of the first column that holds a list row's chevron.
pub const GUTTER: f64 = 14.0;

const CHEVRON: f64 = 6.0;

/// The width of the gutter a table keeps for its list rows' chevrons: none without a list column.
pub fn gutter(has_list_column: bool) -> f64 {
    if has_list_column { GUTTER } else { 0.0 }
}

/// How far each row grows when its lists open, and whether the render draws them shut.
#[derive(Debug, Clone, PartialEq)]
pub struct Lists {
    extra: Vec<f64>,
    shut: bool,
}

impl Lists {
    /// `lines[row]` is the most values a list of the row holds (0 for a row with none): the row opens by a line for each
    /// past the first, whole pixels as production rounds them. `shut` draws the lists shut, as a live table does.
    pub fn new(lines: &[usize], line_height: f64, shut: bool) -> Self {
        let extra = lines.iter().map(|&lines| if lines > 1 { ((lines - 1) as f64 * line_height).round_ties_even() } else { 0.0 }).collect();
        Self { extra, shut }
    }

    /// Some row has a list to open.
    pub fn any(&self) -> bool {
        self.extra.iter().any(|&extra| extra > 0.0)
    }

    /// The rows' heights are not all one, because lists draw open in some of them.
    pub fn grows_rows(&self) -> bool {
        !self.shut && self.any()
    }

    /// Opens every row's lists in `heights`, which hold each row's shut height; a shut render leaves them.
    pub fn grow(&self, heights: &mut [f64]) {
        if !self.shut {
            heights.iter_mut().zip(&self.extra).for_each(|(height, extra)| *height += extra);
        }
    }

    /// A row's height with its lists shut, where its one-line cells sit whether it is open or not.
    pub fn shut_height(&self, row: usize, drawn: f64) -> f64 {
        if self.shut { drawn } else { drawn - self.extra[row] }
    }

    /// The height a shut row opens to, which a pooled row publishes; none for a row with no list to open.
    pub fn open_height(&self, row: usize, drawn: f64) -> Option<f64> {
        (self.shut && self.extra[row] > 0.0).then_some(drawn + self.extra[row])
    }

    /// A row's lists are shut for the runtime to show: a one-value list always shows.
    pub fn hides(&self, row: usize) -> bool {
        self.shut && self.extra[row] > 0.0
    }

    /// A pooled table with a list to open publishes the room under its rows inside the canvas, which a row that opens
    /// uses before the host has to grow the board; a table that scrolls grows its scroll range instead.
    pub fn publishes_slack(&self, scrolls_rows: bool) -> bool {
        self.shut && !scrolls_rows && self.any()
    }

    /// One chevron per row with a list to open, in the gutter left of the first column on the row's first line (`text_y`).
    /// A live table draws both, the shut one shown, for the runtime to swap; any other render draws the open one alone.
    pub fn chevrons(&self, row: usize, (outer, text_y): (f64, f64), font_size: f64, ink: &str) -> Vec<Node> {
        if self.extra[row] <= 0.0 {
            return Vec::new();
        }
        let x = outer + (GUTTER - CHEVRON) / 2.0;
        let y = text_y - font_size * 0.35;
        let open = vec![(x, y - 2.5), (x + CHEVRON, y - 2.5), (x + 3.0, y + 2.5)];
        if !self.shut {
            return vec![Node::poly(Role::Chrome, open, true, Attrs::new().quick("fill", ink))];
        }
        let shut = vec![(x + 0.5, y - 3.5), (x + 5.5, y), (x + 0.5, y + 3.5)];
        [("closed", shut, false), ("open", open, true)]
            .into_iter()
            .map(|(state, points, hidden)| {
                let attrs = Attrs::new().quick("class", "dbt-table-list-toggle").quick("fill", ink).quick("data-dbt-list-toggle", state).set_if(hidden, "display", "none");
                Node::poly(Role::Chrome, points, true, attrs)
            })
            .collect()
    }
}

/// A list cell's text: one `tspan` per value, each `line_height` under the last from `first_y`, the first on the row's
/// one-line baseline so shutting the list moves nothing else in the row. `attrs` is the cell's own; a row whose list is
/// `hidden` marks it for the runtime and hides it, and `sort` is the key the runtime orders the column by.
pub fn text(attrs: Attrs, (x, first_y): (f64, f64), line_height: f64, lines: &[String], hidden: bool, sort: Option<&str>) -> Node {
    let attrs = attrs.set_if(hidden, "data-dbt-list", "").set_if(hidden, "display", "none").quick_some("data-dbt-sort", sort);
    let runs = lines
        .iter()
        .enumerate()
        .map(|(i, line)| Run::Tspan { x: Some(x), y: Some(first_y + i as f64 * line_height), dx: None, dy: None, attrs: Attrs::new(), runs: vec![Run::Chars(Chars::new(line, Escape::Quick))] })
        .collect();
    Node::new(Role::Label, attrs, Shape::Text { at: (x, first_y), bounds: None, runs })
}

/// The room a live table leaves under the open page's rows inside its canvas (`height`), past the pager's band.
pub fn rows_slack(height: f64, rows_end: f64, bottom_padding: f64, bar_band: f64, pager_band: f64) -> f64 {
    (height - (rows_end + bottom_padding + bar_band + pager_band)).max(0.0)
}
