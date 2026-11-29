//! Where a grid draws each of its items: the one placement law widths and heights share.

use std::collections::HashSet;

use crate::board::tree::{Cell, Item};

/// Each item's cell (`grid_cells`, compile/sizing.py): an item with both a row and a column sits
/// there. One with only a `col` takes that column at the first row, from the cursor's, where all its
/// tracks are free; one with only a `row` takes that row at the first free column its span fits in,
/// or past the last column when none does. Every other item, in order, takes the first position from
/// the cursor on where all its tracks are free, a row ending where its span would pass the last
/// column, and the cursor moves past it. Pass the drawn items only: a hidden item takes no cell.
pub fn grid_cells(columns: usize, items: &[&Item]) -> Vec<Cell> {
    assert!(columns > 0, "a grid has at least one column");
    let spans = |item: &Item| item.place.map_or((1, 1), |p| (p.row_span, p.col_span));
    let mut taken = HashSet::new();
    let mut cells: Vec<Option<Cell>> = items
        .iter()
        .map(|item| {
            let place = item.place?;
            let (row_span, col_span) = spans(item);
            Some(Cell { row: place.row?, col: place.col?, row_span, col_span })
        })
        .collect();
    let take = |taken: &mut HashSet<(usize, usize)>, cell: &Cell| {
        for row in cell.row..cell.row + cell.row_span {
            taken.extend((cell.col..cell.col + cell.col_span).map(|col| (row, col)));
        }
    };
    for cell in cells.iter().flatten() {
        take(&mut taken, cell);
    }
    let free = |taken: &HashSet<(usize, usize)>, cell: &Cell| (cell.row..cell.row + cell.row_span).all(|r| (cell.col..cell.col + cell.col_span).all(|c| !taken.contains(&(r, c))));
    let (mut row, mut col) = (0, 0);
    for (cell, item) in cells.iter_mut().zip(items) {
        if cell.is_some() {
            continue;
        }
        let (row_span, col_span) = spans(item);
        let at = |row, col| Cell { row, col, row_span, col_span };
        let placed = match item.place.map_or((None, None), |p| (p.row, p.col)) {
            (None, Some(fixed)) => {
                let mut r = row;
                while !free(&taken, &at(r, fixed)) {
                    r += 1;
                }
                at(r, fixed)
            }
            (Some(fixed), None) => {
                let mut c = 0;
                // A start inside the grid whose span would pass the last column is skipped; past it, the span overhangs.
                while (c > 0 && c < columns && c + col_span > columns) || !free(&taken, &at(fixed, c)) {
                    c += 1;
                }
                at(fixed, c)
            }
            _ => {
                loop {
                    // A span wider than the grid starts at column 0 and overhangs, as the width math clamps it.
                    if col > 0 && col + col_span > columns {
                        (row, col) = (row + 1, 0);
                        continue;
                    }
                    if free(&taken, &at(row, col)) {
                        break;
                    }
                    col += 1;
                }
                let flowed = at(row, col);
                col += col_span;
                flowed
            }
        };
        take(&mut taken, &placed);
        *cell = Some(placed);
    }
    cells.into_iter().map(|cell| cell.expect("every item is placed")).collect()
}
