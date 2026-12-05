//! V8's `Array.prototype.sort` (TimSort, `third_party/v8/builtins/array-sort.tq`), replayed comparison for comparison.
//!
//! Vega sorts a nominal domain with `ascending`, which orders text against numbers inconsistently, so the order such a list ends in is
//! the algorithm's: a consistent sort would give another. The runs, the merge stack, the galloping and the temporary arrays are
//! V8's own, as are the arguments each comparison is called with.

use diagnostic::Diagnostic;

/// The wins in a row after which a merge starts galloping (`kMinGallopWins`).
const MIN_GALLOP_WINS: usize = 7;

type Compare<'a, T> = &'a mut dyn FnMut(&T, &T) -> Result<i8, Diagnostic>;

/// `array` sorted as V8 sorts it, by `compare`: negative when its first argument orders first.
pub fn sort<T: Clone>(array: &mut [T], compare: Compare<'_, T>) -> Result<(), Diagnostic> {
    let length = array.len();
    if length < 2 {
        return Ok(());
    }
    let mut state = State { array, compare, runs: Vec::new(), min_gallop: MIN_GALLOP_WINS };
    let (mut low, mut remaining) = (0, length);
    let min_run = min_run_length(remaining);
    while remaining != 0 {
        let mut run = state.count_and_make_run(low, low + remaining)?;
        if run < min_run {
            let forced = min_run.min(remaining);
            state.binary_insertion_sort(low, low + run, low + forced)?;
            run = forced;
        }
        state.runs.push((low, run));
        state.merge_collapse()?;
        low += run;
        remaining -= run;
    }
    state.merge_force_collapse()
}

/// `ComputeMinRunLength`: the length short runs are extended to, so the runs merge in near-equal halves.
fn min_run_length(mut n: usize) -> usize {
    let mut r = 0;
    while n >= 64 {
        r |= n & 1;
        n >>= 1;
    }
    n + r
}

struct State<'a, T> {
    array: &'a mut [T],
    compare: Compare<'a, T>,
    /// The pending runs as `(base, length)`.
    runs: Vec<(usize, usize)>,
    min_gallop: usize,
}

/// `GallopLeft`: where `key` goes among the `length` elements of `array` from `base`, left of its equals, galloping out from `hint`.
fn gallop_left<T>(compare: Compare<'_, T>, array: &[T], key: &T, (base, length, hint): (usize, usize, usize)) -> Result<usize, Diagnostic> {
    let (mut last, mut offset) = (0_isize, 1_isize);
    let (length, hint) = (length as isize, hint as isize);
    let at = |index: isize| &array[(base as isize + index) as usize];
    if compare(at(hint), key)? < 0 {
        // a[hint] < key: gallop right until a[hint + last] < key <= a[hint + offset].
        let max = length - hint;
        while offset < max {
            if compare(at(hint + offset), key)? >= 0 {
                break;
            }
            last = offset;
            offset = (offset << 1) + 1;
        }
        offset = offset.min(max);
        last += hint;
        offset += hint;
    } else {
        // key <= a[hint]: gallop left until a[hint - offset] < key <= a[hint - last].
        let max = hint + 1;
        while offset < max {
            if compare(at(hint - offset), key)? < 0 {
                break;
            }
            last = offset;
            offset = (offset << 1) + 1;
        }
        offset = offset.min(max);
        (last, offset) = (hint - offset, hint - last);
    }
    // a[last] < key <= a[offset]: binary search the gap.
    last += 1;
    while last < offset {
        let m = last + ((offset - last) >> 1);
        if compare(at(m), key)? < 0 {
            last = m + 1;
        } else {
            offset = m;
        }
    }
    Ok(offset as usize)
}

/// `GallopRight`: where `key` goes among the `length` elements of `array` from `base`, right of its equals, galloping out from `hint`.
fn gallop_right<T>(compare: Compare<'_, T>, array: &[T], key: &T, (base, length, hint): (usize, usize, usize)) -> Result<usize, Diagnostic> {
    let (mut last, mut offset) = (0_isize, 1_isize);
    let (length, hint) = (length as isize, hint as isize);
    let at = |index: isize| &array[(base as isize + index) as usize];
    if compare(key, at(hint))? < 0 {
        // key < a[hint]: gallop left until a[hint - offset] <= key < a[hint - last].
        let max = hint + 1;
        while offset < max {
            if compare(key, at(hint - offset))? >= 0 {
                break;
            }
            last = offset;
            offset = (offset << 1) + 1;
        }
        offset = offset.min(max);
        (last, offset) = (hint - offset, hint - last);
    } else {
        // a[hint] <= key: gallop right until a[hint + last] <= key < a[hint + offset].
        let max = length - hint;
        while offset < max {
            if compare(key, at(hint + offset))? < 0 {
                break;
            }
            last = offset;
            offset = (offset << 1) + 1;
        }
        offset = offset.min(max);
        last += hint;
        offset += hint;
    }
    // a[last] <= key < a[offset]: binary search the gap.
    last += 1;
    while last < offset {
        let m = last + ((offset - last) >> 1);
        if compare(key, at(m))? < 0 {
            offset = m;
        } else {
            last = m + 1;
        }
    }
    Ok(offset as usize)
}

impl<T: Clone> State<'_, T> {
    /// `CountAndMakeRun`: the length of the run at `low`, a descending one reversed into place.
    fn count_and_make_run(&mut self, low_arg: usize, high: usize) -> Result<usize, Diagnostic> {
        let low = low_arg + 1;
        if low == high {
            return Ok(1);
        }
        let mut run = 2;
        let descending = (self.compare)(&self.array[low], &self.array[low - 1])? < 0;
        let mut previous = low;
        for index in low + 1..high {
            let order = (self.compare)(&self.array[index], &self.array[previous])?;
            if if descending { order >= 0 } else { order < 0 } {
                break;
            }
            previous = index;
            run += 1;
        }
        if descending {
            self.array[low_arg..low_arg + run].reverse();
        }
        Ok(run)
    }

    /// `BinaryInsertionSort`: `start..high` inserted into the sorted `low..start`.
    fn binary_insertion_sort(&mut self, low: usize, start_arg: usize, high: usize) -> Result<(), Diagnostic> {
        let mut start = if low == start_arg { start_arg + 1 } else { start_arg };
        while start < high {
            let (mut left, mut right) = (low, start);
            while left < right {
                let mid = left + ((right - left) >> 1);
                if (self.compare)(&self.array[start], &self.array[mid])? < 0 {
                    right = mid;
                } else {
                    left = mid + 1;
                }
            }
            self.array[left..=start].rotate_right(1);
            start += 1;
        }
        Ok(())
    }

    /// `RunInvariantEstablished`.
    fn invariant(&self, n: usize) -> bool {
        n < 2 || self.runs[n - 2].1 > self.runs[n - 1].1 + self.runs[n].1
    }

    /// `MergeCollapse`: merge pending runs until the stack's lengths grow fast enough.
    fn merge_collapse(&mut self) -> Result<(), Diagnostic> {
        while self.runs.len() > 1 {
            let mut n = self.runs.len() - 2;
            if !self.invariant(n + 1) || !self.invariant(n) {
                if n > 0 && self.runs[n - 1].1 < self.runs[n + 1].1 {
                    n -= 1;
                }
                self.merge_at(n)?;
            } else if self.runs[n].1 <= self.runs[n + 1].1 {
                self.merge_at(n)?;
            } else {
                break;
            }
        }
        Ok(())
    }

    /// `MergeForceCollapse`: merge what is left into one run.
    fn merge_force_collapse(&mut self) -> Result<(), Diagnostic> {
        while self.runs.len() > 1 {
            let mut n = self.runs.len() - 2;
            if n > 0 && self.runs[n - 1].1 < self.runs[n + 1].1 {
                n -= 1;
            }
            self.merge_at(n)?;
        }
        Ok(())
    }

    /// `MergeAt`: merge runs `i` and `i + 1`.
    fn merge_at(&mut self, i: usize) -> Result<(), Diagnostic> {
        let ((base_a, length_a), (base_b, length_b)) = (self.runs[i], self.runs[i + 1]);
        self.runs[i].1 = length_a + length_b;
        self.runs.remove(i + 1);
        // Where does b start in a? The elements of a before that stay.
        let key_right = self.array[base_b].clone();
        let k = gallop_right(&mut *self.compare, self.array, &key_right, (base_a, length_a, 0))?;
        let (base_a, length_a) = (base_a + k, length_a - k);
        if length_a == 0 {
            return Ok(());
        }
        // Where does a end in b? The elements of b after that stay.
        let key_left = self.array[base_a + length_a - 1].clone();
        let length_b = gallop_left(&mut *self.compare, self.array, &key_left, (base_b, length_b, length_b - 1))?;
        if length_b == 0 {
            return Ok(());
        }
        if length_a <= length_b {
            self.merge_low(base_a, length_a, base_b, length_b)
        } else {
            self.merge_high(base_a, length_a, base_b, length_b)
        }
    }

    /// `MergeLow`: merge a (the shorter, copied aside) into b from the front.
    fn merge_low(&mut self, base_a: usize, mut length_a: usize, base_b: usize, mut length_b: usize) -> Result<(), Diagnostic> {
        let temp: Vec<T> = self.array[base_a..base_a + length_a].to_vec();
        let (mut dest, mut cursor_temp, mut cursor_b) = (base_a, 0, base_b);
        self.array[dest] = self.array[cursor_b].clone();
        dest += 1;
        cursor_b += 1;
        // `finish` is where the merge ends: the rest of a (`Succeed`), or b's rest and a's last element (`CopyB`).
        enum End {
            Succeed,
            CopyB,
        }
        let end = 'merge: {
            length_b -= 1;
            if length_b == 0 {
                break 'merge End::Succeed;
            }
            if length_a == 1 {
                break 'merge End::CopyB;
            }
            let mut min_gallop = self.min_gallop;
            loop {
                let (mut wins_a, mut wins_b) = (0, 0);
                // The straightforward merge, until one run appears to win consistently.
                loop {
                    if (self.compare)(&self.array[cursor_b], &temp[cursor_temp])? < 0 {
                        self.array[dest] = self.array[cursor_b].clone();
                        dest += 1;
                        cursor_b += 1;
                        wins_b += 1;
                        length_b -= 1;
                        wins_a = 0;
                        if length_b == 0 {
                            break 'merge End::Succeed;
                        }
                        if wins_b >= min_gallop {
                            break;
                        }
                    } else {
                        self.array[dest] = temp[cursor_temp].clone();
                        dest += 1;
                        cursor_temp += 1;
                        wins_a += 1;
                        length_a -= 1;
                        wins_b = 0;
                        if length_a == 1 {
                            break 'merge End::CopyB;
                        }
                        if wins_a >= min_gallop {
                            break;
                        }
                    }
                }
                // One run wins so consistently that galloping may be a huge win.
                min_gallop += 1;
                let mut first = true;
                while wins_a >= MIN_GALLOP_WINS || wins_b >= MIN_GALLOP_WINS || first {
                    first = false;
                    min_gallop = min_gallop.saturating_sub(1).max(1);
                    self.min_gallop = min_gallop;
                    let key = self.array[cursor_b].clone();
                    wins_a = gallop_right(&mut *self.compare, &temp, &key, (cursor_temp, length_a, 0))?;
                    if wins_a > 0 {
                        self.array[dest..dest + wins_a].clone_from_slice(&temp[cursor_temp..cursor_temp + wins_a]);
                        dest += wins_a;
                        cursor_temp += wins_a;
                        length_a -= wins_a;
                        if length_a == 1 {
                            break 'merge End::CopyB;
                        }
                        if length_a == 0 {
                            break 'merge End::Succeed;
                        }
                    }
                    self.array[dest] = self.array[cursor_b].clone();
                    dest += 1;
                    cursor_b += 1;
                    length_b -= 1;
                    if length_b == 0 {
                        break 'merge End::Succeed;
                    }
                    let key = temp[cursor_temp].clone();
                    wins_b = gallop_left(&mut *self.compare, self.array, &key, (cursor_b, length_b, 0))?;
                    if wins_b > 0 {
                        self.array.copy_within_clone(cursor_b..cursor_b + wins_b, dest);
                        dest += wins_b;
                        cursor_b += wins_b;
                        length_b -= wins_b;
                        if length_b == 0 {
                            break 'merge End::Succeed;
                        }
                    }
                    self.array[dest] = temp[cursor_temp].clone();
                    dest += 1;
                    cursor_temp += 1;
                    length_a -= 1;
                    if length_a == 1 {
                        break 'merge End::CopyB;
                    }
                }
                // Penalize leaving galloping mode.
                min_gallop += 1;
                self.min_gallop = min_gallop;
            }
        };
        match end {
            End::Succeed => {
                if length_a > 0 {
                    self.array[dest..dest + length_a].clone_from_slice(&temp[cursor_temp..cursor_temp + length_a]);
                }
            }
            End::CopyB => {
                // The last element of a belongs at the end of the merge.
                self.array.copy_within_clone(cursor_b..cursor_b + length_b, dest);
                self.array[dest + length_b] = temp[cursor_temp].clone();
            }
        }
        Ok(())
    }

    /// `MergeHigh`: merge b (the shorter, copied aside) into a from the back.
    fn merge_high(&mut self, base_a: usize, mut length_a: usize, base_b: usize, mut length_b: usize) -> Result<(), Diagnostic> {
        let temp: Vec<T> = self.array[base_b..base_b + length_b].to_vec();
        // Signed cursors: they run down past the start of a run.
        let (mut dest, mut cursor_temp, mut cursor_a) = ((base_b + length_b) as isize - 1, length_b as isize - 1, (base_a + length_a) as isize - 1);
        self.array[dest as usize] = self.array[cursor_a as usize].clone();
        dest -= 1;
        cursor_a -= 1;
        enum End {
            Succeed,
            CopyA,
        }
        let end = 'merge: {
            length_a -= 1;
            if length_a == 0 {
                break 'merge End::Succeed;
            }
            if length_b == 1 {
                break 'merge End::CopyA;
            }
            let mut min_gallop = self.min_gallop;
            loop {
                let (mut wins_a, mut wins_b) = (0, 0);
                loop {
                    if (self.compare)(&temp[cursor_temp as usize], &self.array[cursor_a as usize])? < 0 {
                        self.array[dest as usize] = self.array[cursor_a as usize].clone();
                        dest -= 1;
                        cursor_a -= 1;
                        wins_a += 1;
                        length_a -= 1;
                        wins_b = 0;
                        if length_a == 0 {
                            break 'merge End::Succeed;
                        }
                        if wins_a >= min_gallop {
                            break;
                        }
                    } else {
                        self.array[dest as usize] = temp[cursor_temp as usize].clone();
                        dest -= 1;
                        cursor_temp -= 1;
                        wins_b += 1;
                        length_b -= 1;
                        wins_a = 0;
                        if length_b == 1 {
                            break 'merge End::CopyA;
                        }
                        if wins_b >= min_gallop {
                            break;
                        }
                    }
                }
                min_gallop += 1;
                let mut first = true;
                while wins_a >= MIN_GALLOP_WINS || wins_b >= MIN_GALLOP_WINS || first {
                    first = false;
                    min_gallop = min_gallop.saturating_sub(1).max(1);
                    self.min_gallop = min_gallop;
                    let key = temp[cursor_temp as usize].clone();
                    let k = gallop_right(&mut *self.compare, self.array, &key, (base_a, length_a, length_a - 1))?;
                    wins_a = length_a - k;
                    if wins_a > 0 {
                        dest -= wins_a as isize;
                        cursor_a -= wins_a as isize;
                        self.array.copy_within_clone((cursor_a + 1) as usize..(cursor_a + 1) as usize + wins_a, (dest + 1) as usize);
                        length_a -= wins_a;
                        if length_a == 0 {
                            break 'merge End::Succeed;
                        }
                    }
                    self.array[dest as usize] = temp[cursor_temp as usize].clone();
                    dest -= 1;
                    cursor_temp -= 1;
                    length_b -= 1;
                    if length_b == 1 {
                        break 'merge End::CopyA;
                    }
                    let key = self.array[cursor_a as usize].clone();
                    let k = gallop_left(&mut *self.compare, &temp, &key, (0, length_b, length_b - 1))?;
                    wins_b = length_b - k;
                    if wins_b > 0 {
                        dest -= wins_b as isize;
                        cursor_temp -= wins_b as isize;
                        self.array[(dest + 1) as usize..(dest + 1) as usize + wins_b].clone_from_slice(&temp[(cursor_temp + 1) as usize..(cursor_temp + 1) as usize + wins_b]);
                        length_b -= wins_b;
                        if length_b == 1 {
                            break 'merge End::CopyA;
                        }
                        if length_b == 0 {
                            break 'merge End::Succeed;
                        }
                    }
                    self.array[dest as usize] = self.array[cursor_a as usize].clone();
                    dest -= 1;
                    cursor_a -= 1;
                    length_a -= 1;
                    if length_a == 0 {
                        break 'merge End::Succeed;
                    }
                }
                min_gallop += 1;
                self.min_gallop = min_gallop;
            }
        };
        match end {
            End::Succeed => {
                if length_b > 0 {
                    let from = (dest - (length_b as isize - 1)) as usize;
                    self.array[from..from + length_b].clone_from_slice(&temp[..length_b]);
                }
            }
            End::CopyA => {
                // The first element of b belongs at the front of the merge.
                dest -= length_a as isize;
                cursor_a -= length_a as isize;
                self.array.copy_within_clone((cursor_a + 1) as usize..(cursor_a + 1) as usize + length_a, (dest + 1) as usize);
                self.array[dest as usize] = temp[cursor_temp as usize].clone();
            }
        }
        Ok(())
    }
}

/// `copy_within` for a slice of values that are only `Clone`; the ranges may overlap, as V8's `Copy` does (it moves low to high or high to low).
trait CopyWithinClone<T> {
    fn copy_within_clone(&mut self, from: std::ops::Range<usize>, to: usize);
}

impl<T: Clone> CopyWithinClone<T> for [T] {
    fn copy_within_clone(&mut self, from: std::ops::Range<usize>, to: usize) {
        let moved: Vec<T> = self[from.clone()].to_vec();
        self[to..to + moved.len()].clone_from_slice(&moved);
    }
}
