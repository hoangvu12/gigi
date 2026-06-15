//! Turning raw OCR text into numbers — pure, unit-tested.
//!
//! `Windows.Media.Ocr` returns a best-effort transcription that often carries
//! stray spaces, newlines, or a misread letter (`O`→`0`, `l`/`I`→`1`, `S`→`5`).
//! These helpers pull the intended integer out and reject implausible reads, so
//! a garbled frame yields `None` rather than a bogus event.

/// Map OCR letters commonly confused with digits back to digits.
fn normalize_digit(c: char) -> Option<char> {
    match c {
        '0'..='9' => Some(c),
        'O' | 'o' | 'D' | 'Q' => Some('0'),
        'l' | 'I' | 'i' | '|' | '!' => Some('1'),
        'Z' | 'z' => Some('2'),
        'S' | 's' => Some('5'),
        'B' => Some('8'),
        _ => None,
    }
}

/// Extract the first digit-like run that contains at least one real digit.
///
/// A "run" is a maximal sequence of digit-or-confusable characters; confusable
/// letters (see [`normalize_digit`]) are coerced to digits. We require the run to
/// hold ≥1 *actual* ASCII digit, so letter words ("score") and fully-garbled
/// reads ("OOO") yield `None` rather than a bogus number — they only ever assist
/// a misread digit *within* an otherwise-numeric token (e.g. `1O0` → `100`).
/// Returns `None` on no qualifying run or on overflow past `u32`.
pub fn first_number(text: &str) -> Option<u32> {
    let mut acc: u64 = 0;
    let mut in_run = false;
    let mut has_digit = false;
    let mut overflow = false;
    for c in text.chars() {
        match normalize_digit(c) {
            Some(d) => {
                in_run = true;
                if c.is_ascii_digit() {
                    has_digit = true;
                }
                acc = acc
                    .saturating_mul(10)
                    .saturating_add((d as u8 - b'0') as u64);
                if acc > u32::MAX as u64 {
                    overflow = true;
                }
            }
            None => {
                if in_run {
                    if has_digit && !overflow {
                        return Some(acc as u32);
                    }
                    // Discard this run and look for the next one.
                    acc = 0;
                    in_run = false;
                    has_digit = false;
                    overflow = false;
                }
            }
        }
    }
    if in_run && has_digit && !overflow {
        Some(acc as u32)
    } else {
        None
    }
}

/// Parse a round-score digit (`0..=MAX_ROUNDS`). Rejects implausible reads.
///
/// A best-of-24 match (+ overtime) never reaches a per-team win count beyond the
/// low 20s; we cap generously to absorb overtime while still rejecting noise.
pub const MAX_ROUNDS: u32 = 40;
pub fn parse_score(text: &str) -> Option<u32> {
    first_number(text).filter(|&n| n <= MAX_ROUNDS)
}

/// Parse a health value (`0..=100`). Rejects anything above 100 as noise.
pub fn parse_health(text: &str) -> Option<u32> {
    first_number(text).filter(|&n| n <= 100)
}

/// Extract every digit-like run (same rules as [`first_number`]) in order.
pub fn numbers(text: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let mut acc: u64 = 0;
    let mut in_run = false;
    let mut has_digit = false;
    let mut overflow = false;
    let flush = |acc: &mut u64, in_run: &mut bool, has_digit: &mut bool, overflow: &mut bool, out: &mut Vec<u32>| {
        if *in_run && *has_digit && !*overflow {
            out.push(*acc as u32);
        }
        *acc = 0;
        *in_run = false;
        *has_digit = false;
        *overflow = false;
    };
    for c in text.chars() {
        match normalize_digit(c) {
            Some(d) => {
                in_run = true;
                if c.is_ascii_digit() {
                    has_digit = true;
                }
                acc = acc.saturating_mul(10).saturating_add((d as u8 - b'0') as u64);
                if acc > u32::MAX as u64 {
                    overflow = true;
                }
            }
            None => flush(&mut acc, &mut in_run, &mut has_digit, &mut overflow, &mut out),
        }
    }
    flush(&mut acc, &mut in_run, &mut has_digit, &mut overflow, &mut out);
    out
}

/// Parse the composited score text (e.g. `"6:0"`, `"13:9"`) into `(allies,
/// enemies)`. Requires exactly the two numbers, each a plausible round count.
pub fn parse_two_scores(text: &str) -> Option<(u32, u32)> {
    let n = numbers(text);
    if n.len() == 2 && n[0] <= MAX_ROUNDS && n[1] <= MAX_ROUNDS {
        Some((n[0], n[1]))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_number_plain() {
        assert_eq!(first_number("13"), Some(13));
        assert_eq!(first_number("0"), Some(0));
        assert_eq!(first_number("100"), Some(100));
    }

    #[test]
    fn first_number_with_noise() {
        assert_eq!(first_number("  7 \n"), Some(7));
        // First run that contains a real digit ("score" has none → skipped).
        assert_eq!(first_number("score: 12 / 9"), Some(12));
        assert_eq!(first_number("12/9"), Some(12)); // run ends at '/'
        assert_eq!(first_number("abc"), None);
        assert_eq!(first_number(""), None);
    }

    #[test]
    fn first_number_coercion_only_with_a_real_digit() {
        // Confusable letters fix a misread digit *within* a numeric token …
        assert_eq!(first_number("1O0"), Some(100)); // O -> 0, has the real '1'
        assert_eq!(first_number("I3"), Some(13)); // I -> 1, has the real '3'
        assert_eq!(first_number("87 HP"), Some(87));
        // … but pure letter runs (no real digit) are rejected as noise.
        assert_eq!(first_number("O"), None);
        assert_eq!(first_number("IOO"), None);
        assert_eq!(first_number("S"), None);
    }

    #[test]
    fn score_bounds() {
        assert_eq!(parse_score("13"), Some(13));
        assert_eq!(parse_score("0"), Some(0));
        assert_eq!(parse_score("24"), Some(24));
        assert_eq!(parse_score("999"), None); // implausible -> rejected
        assert_eq!(parse_score("garbage"), None);
    }

    #[test]
    fn health_bounds() {
        assert_eq!(parse_health("100"), Some(100));
        assert_eq!(parse_health("1"), Some(1));
        assert_eq!(parse_health("0"), Some(0));
        assert_eq!(parse_health("150"), None); // > 100 -> rejected
        assert_eq!(parse_health("87 HP"), Some(87));
    }

    #[test]
    fn numbers_and_two_scores() {
        assert_eq!(numbers("6:0"), vec![6, 0]);
        assert_eq!(numbers("13:9"), vec![13, 9]);
        assert_eq!(numbers(" 1 : 13 "), vec![1, 13]);
        assert_eq!(numbers("abc"), Vec::<u32>::new());
        assert_eq!(parse_two_scores("6:0"), Some((6, 0)));
        assert_eq!(parse_two_scores("13:9"), Some((13, 9)));
        // Confusable colon misreads still split into two numbers.
        assert_eq!(parse_two_scores("6.0"), Some((6, 0)));
        // Only one number (colon dropped → merged) → ambiguous → None.
        assert_eq!(parse_two_scores("60"), None);
        // Implausible round count → None.
        assert_eq!(parse_two_scores("6:99"), None);
    }

    #[test]
    fn no_overflow_panic() {
        // A long digit run must not panic; it saturates to None past u32.
        assert_eq!(first_number("999999999999999999999"), None);
    }
}
