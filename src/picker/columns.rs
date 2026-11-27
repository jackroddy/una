use std::ffi::{c_char, c_int, c_long};
use std::time::SystemTime;

/// The fewest cells between two columns, as readline lists completions.
const GAP: usize = 2;

/// Entries laid out as bash lists completions: down each column, then
/// across.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Columns {
    pub rows: usize,

    /// Where each column starts, in cells from the left.
    pub starts: Vec<usize>,

    /// The width of every column: the widest name's.
    pub width: usize,

    /// The cells left over, shared between the gaps so the last column
    /// ends at the right edge.
    pub spare: usize,
    len: usize,
}

impl Columns {
    /// Lays out names `widths` cells wide in `room` cells.
    pub(crate) fn new(widths: &[usize], room: usize) -> Columns {
        let len = widths.len();
        let width = widths.iter().copied().max().unwrap_or(0);
        if len == 0 {
            return Columns {
                rows: 0,
                starts: Vec::new(),
                width,
                spare: room,
                len,
            };
        }
        let fit = ((room + GAP) / (width + GAP)).clamp(1, len);
        let rows = len.div_ceil(fit);

        // as many columns as the rows need, so no column is left empty
        let count = len.div_ceil(rows);
        let used = count * width + (count - 1) * GAP;
        let spare = room.saturating_sub(used);
        let starts = (0..count)
            .map(|column| {
                let share = if count > 1 {
                    spare * column / (count - 1)
                } else {
                    0
                };
                column * (width + GAP) + share
            })
            .collect();
        Columns {
            rows,
            starts,
            width,
            spare,
            len,
        }
    }

    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.starts.len()
    }

    /// The index of the name at `row` and `column`, if one is there.
    pub(crate) fn at(&self, row: usize, column: usize) -> Option<usize> {
        let index = column * self.rows + row;
        (row < self.rows && index < self.len).then_some(index)
    }
}

/// A size as the long view shows it, such as "4.2 MB".
pub(crate) fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "kB", "MB", "GB", "TB", "PB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while (value * 10.0).round() / 10.0 >= 999.5 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if (value * 10.0).round() < 100.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// A local time as the long view shows it, such as "2026-11-26 14:03".
pub(crate) fn date_text(time: SystemTime) -> String {
    let seconds = match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => after.as_secs() as c_long,
        Err(before) => -(before.duration().as_secs() as c_long),
    };
    let mut tm = Tm::default();

    // SAFETY: both pointers are to live locals of the types glibc's
    // localtime_r takes, and it writes only to `tm`
    let converted = unsafe { localtime_r(&seconds, &mut tm) };
    if converted.is_null() {
        return String::new();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        tm.year + 1900,
        tm.month + 1,
        tm.day,
        tm.hour,
        tm.minute
    )
}

/// glibc's `struct tm`.
#[repr(C)]
struct Tm {
    second: c_int,
    minute: c_int,
    hour: c_int,
    day: c_int,
    month: c_int,
    year: c_int,
    weekday: c_int,
    yearday: c_int,
    dst: c_int,
    offset: c_long,
    zone: *const c_char,
}

impl Default for Tm {
    fn default() -> Tm {
        Tm {
            second: 0,
            minute: 0,
            hour: 0,
            day: 0,
            month: 0,
            year: 0,
            weekday: 0,
            yearday: 0,
            dst: 0,
            offset: 0,
            zone: std::ptr::null(),
        }
    }
}

unsafe extern "C" {
    fn localtime_r(time: *const c_long, result: *mut Tm) -> *mut Tm;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_go_down_each_column_then_across() {
        let columns = Columns::new(&[5; 7], 22);
        assert_eq!(columns.count(), 3);
        assert_eq!(columns.rows, 3);
        assert_eq!(columns.at(0, 0), Some(0));
        assert_eq!(columns.at(2, 0), Some(2));
        assert_eq!(columns.at(0, 1), Some(3));
        assert_eq!(columns.at(0, 2), Some(6));
        assert_eq!(columns.at(1, 2), None);
    }

    #[test]
    fn the_spare_cells_are_shared_so_the_last_column_ends_at_the_edge() {
        let columns = Columns::new(&[4, 4, 4, 4], 24);
        assert_eq!(columns.count(), 4);
        assert_eq!(columns.spare, 24 - (4 * 4 + 3 * GAP));
        assert_eq!(columns.starts, [0, 6, 13, 20]);
        assert_eq!(columns.starts[3] + columns.width, 24);
    }

    #[test]
    fn no_column_is_left_empty() {
        // 3 fit across, but 4 names in rows of 2 need only 2 columns
        let columns = Columns::new(&[3; 4], 15);
        assert_eq!(columns.rows, 2);
        assert_eq!(columns.count(), 2);
    }

    #[test]
    fn a_name_wider_than_the_room_gets_one_column() {
        let columns = Columns::new(&[30, 2], 10);
        assert_eq!((columns.count(), columns.rows), (1, 2));
        assert_eq!(Columns::new(&[], 10).count(), 0);
    }

    #[test]
    fn sizes_show_with_one_decimal_below_ten_of_a_unit() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(4_200_000), "4.2 MB");
        assert_eq!(size_text(42_000_000), "42 MB");
        assert_eq!(size_text(999_999), "1.0 MB");
        assert_eq!(size_text(1_500), "1.5 kB");
    }

    #[test]
    fn dates_show_as_year_month_day_hour_and_minute() {
        let text = date_text(SystemTime::now());
        let shape: String = (text.chars())
            .map(|c| if c.is_ascii_digit() { '0' } else { c })
            .collect();
        assert_eq!(shape, "0000-00-00 00:00");
    }
}
