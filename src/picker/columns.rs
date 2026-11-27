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

/// The cells the long view gives a size, right-aligned, as in "1023 KiB".
pub(crate) const SIZE: usize = 8;

/// The cells the long view gives an age, as in "(11 months)".
pub(crate) const AGE: usize = 11;

/// A size in binary units as the long view shows it, such as "4.2 KiB",
/// with one decimal below ten of a unit.
pub(crate) fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;

    // a value that rounds to 1024 of a unit shows as the next unit
    while unit < UNITS.len() - 1 && value.round() >= 1024.0 {
        value /= 1024.0;
        unit += 1;
    }
    if (value * 10.0).round() < 100.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// How long before `now` a time was, as the long view shows it, such as
/// "(3 min)" or "(2 days)". A time under a minute ago or after `now` is
/// "(now)".
pub(crate) fn age_text(time: SystemTime, now: SystemTime) -> String {
    let seconds = now.duration_since(time).map_or(0, |age| age.as_secs());
    let (minutes, hours, days) = (seconds / 60, seconds / 3600, seconds / 86_400);
    let (count, unit) = match () {
        _ if minutes == 0 => return "(now)".to_string(),
        _ if hours == 0 => return format!("({minutes} min)"),
        _ if days == 0 => (hours, "hour"),
        _ if days < 7 => (days, "day"),
        _ if days < 30 => (days / 7, "week"),
        _ if days < 365 => (days / 30, "month"),
        _ => (days / 365, "year"),
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("({count} {unit}{plural})")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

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
    fn sizes_show_in_binary_units_with_one_decimal_below_ten() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(1023), "1023 B");
        assert_eq!(size_text(4300), "4.2 KiB");
        assert_eq!(size_text(4_404_019), "4.2 MiB");
        assert_eq!(size_text(1_181_116_006), "1.1 GiB");
        assert_eq!(size_text(2 << 40), "2.0 TiB");
        assert_eq!(size_text(43_008), "42 KiB");
        assert_eq!(size_text(1024 * 1024 - 1), "1.0 MiB");
        assert!(columns_of(&size_text(1023 * 1024)) <= SIZE);
    }

    fn columns_of(text: &str) -> usize {
        crate::text::columns(text)
    }

    #[test]
    fn ages_count_the_largest_whole_unit_since_the_time() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        let age = |seconds: u64| age_text(now - Duration::from_secs(seconds), now);
        assert_eq!(age(30), "(now)");
        assert_eq!(age(180), "(3 min)");
        assert_eq!(age(2 * 3600), "(2 hours)");
        assert_eq!(age(3600), "(1 hour)");
        assert_eq!(age(2 * 86_400), "(2 days)");
        assert_eq!(age(21 * 86_400), "(3 weeks)");
        assert_eq!(age(150 * 86_400), "(5 months)");
        assert_eq!(age(800 * 86_400), "(2 years)");
        assert_eq!(age_text(now + Duration::from_secs(5), now), "(now)");
        assert!(columns_of(&age(330 * 86_400)) <= AGE);
    }
}
