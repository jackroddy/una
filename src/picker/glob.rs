/// Whether `name` matches `pattern`, ignoring letter case. A hidden name
/// matches only a pattern that starts with `.`. A backslash makes the
/// next character literal.
pub(crate) fn matches(pattern: &str, name: &str) -> bool {
    if name.starts_with('.') && !pattern.starts_with('.') {
        return false;
    }
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);

    // the last `*` seen and the name position it was tried at, to go
    // back to when what follows it fails
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        if pattern.get(p) == Some(&'*') {
            star = Some((p, n));
            p += 1;
        } else if let Some(next) = step(&pattern, p, name[n]) {
            p = next;
            n += 1;
        } else if let Some((star_p, star_n)) = star {
            p = star_p + 1;
            n = star_n + 1;
            star = Some((star_p, n));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

/// Whether `pattern` has a `*`, `?` or `[` not escaped by a backslash.
pub(crate) fn is_glob(pattern: &str) -> bool {
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '*' | '?' | '[' => return true,
            _ => {}
        }
    }
    false
}

/// Whether `name` starts with `prefix`, ignoring letter case.
pub(crate) fn starts_with_ignore_case(name: &str, prefix: &str) -> bool {
    let mut name = name.chars().flat_map(char::to_lowercase);
    (prefix.chars().flat_map(char::to_lowercase)).all(|c| name.next() == Some(c))
}

/// Where the pattern goes on after its element at `p` matched `c`, or
/// `None` when that element does not match.
fn step(pattern: &[char], p: usize, c: char) -> Option<usize> {
    match *pattern.get(p)? {
        '?' => Some(p + 1),
        '[' => match class(pattern, p + 1, c) {
            Some((hit, next)) => hit.then_some(next),

            // an unclosed `[` is a literal
            None => same('[', c).then_some(p + 1),
        },
        '\\' if p + 1 < pattern.len() => same(pattern[p + 1], c).then_some(p + 2),
        literal => same(literal, c).then_some(p + 1),
    }
}

/// Whether the class starting at `start`, just past its `[`, holds `c`,
/// and where the pattern goes on after its `]`. `None` when no `]`
/// closes it.
fn class(pattern: &[char], start: usize, c: char) -> Option<(bool, usize)> {
    let mut i = start;
    let negate = matches!(pattern.get(i), Some('!' | '^'));
    if negate {
        i += 1;
    }
    let first = i;
    let mut hit = false;
    loop {
        let mut low = *pattern.get(i)?;

        // a `]` first in the class is a member, not its end
        if low == ']' && i > first {
            return Some((hit != negate, i + 1));
        }
        if low == '\\' {
            i += 1;
            low = *pattern.get(i)?;
        }
        match (pattern.get(i + 1), pattern.get(i + 2)) {
            (Some('-'), Some(&high)) if high != ']' => {
                hit |= in_range(low, high, c);
                i += 3;
            }
            _ => {
                hit |= same(low, c);
                i += 1;
            }
        }
    }
}

fn in_range(low: char, high: char, c: char) -> bool {
    let range = low..=high;
    range.contains(&c)
        || c.to_lowercase().any(|c| range.contains(&c))
        || c.to_uppercase().any(|c| range.contains(&c))
}

fn same(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_star_matches_any_run_and_a_question_mark_one_character() {
        assert!(matches("*.pdf", "chapter10.pdf"));
        assert!(matches("*", "a"));
        assert!(matches("a*b*c", "aXbYbZc"));
        assert!(!matches("*.pdf", "notes.txt"));
        assert!(matches("file?.txt", "file1.txt"));
        assert!(!matches("file?.txt", "file10.txt"));
    }

    #[test]
    fn a_class_matches_its_members_and_ranges_and_can_be_negated() {
        assert!(matches("[abc]x", "bx"));
        assert!(matches("v[1-3]", "v2"));
        assert!(!matches("v[1-3]", "v4"));
        assert!(matches("v[!1-3]", "v4"));
        assert!(matches("v[^1-3]", "v4"));
        assert!(matches("[]]", "]"));
        assert!(matches("a[", "a["));
    }

    #[test]
    fn matching_ignores_letter_case() {
        assert!(matches("*.PDF", "report.pdf"));
        assert!(matches("[a-c]*", "Beta"));
        assert!(matches("[A-C]*", "beta"));
    }

    #[test]
    fn a_hidden_name_matches_only_a_pattern_that_starts_with_a_dot() {
        assert!(!matches("*", ".bashrc"));
        assert!(!matches("?bashrc", ".bashrc"));
        assert!(matches(".*", ".bashrc"));
    }

    #[test]
    fn an_escaped_character_is_literal() {
        assert!(matches("a\\*", "a*"));
        assert!(!matches("a\\*", "ab"));
        assert!(!is_glob("a\\*b"));
        assert!(is_glob("a*b"));
        assert!(is_glob("[ab]"));
    }
}
