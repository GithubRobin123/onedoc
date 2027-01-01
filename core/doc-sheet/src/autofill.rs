//! Autofill — the fill handle.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.6.
//!
//! Drag the small square at the bottom-right of a selection and Excel
//! continues whatever pattern it can find. Getting this right is most of what
//! makes a grid feel like a spreadsheet rather than a table widget.
//!
//! The rules implemented here follow Excel's actual behaviour, which is more
//! particular than people remember:
//!
//! | Source          | Dragged down gives        | Why |
//! |-----------------|---------------------------|-----|
//! | `1`             | `1, 1, 1`                 | a lone number **copies**; it does not count up |
//! | `1, 2`          | `3, 4, 5`                 | two numbers set the step |
//! | `2, 4`          | `6, 8, 10`                | the step is their difference, not 1 |
//! | `5, 3`          | `1, -1, -3`               | steps may be negative |
//! | `Item1`         | `Item2, Item3`            | a *lone* text+number **does** increment |
//! | `Mon`           | `Tue, Wed`                | built-in day list, and it wraps |
//! | `Jan, Apr`      | `Jul, Oct, Jan`           | month list honours the stride |
//! | `=A1+B1`        | `=A2+B2`                  | relative references shift |
//! | `red, green`    | `red, green, red`         | no pattern, so the block repeats |
//!
//! Anything we cannot read as a series falls back to repeating the source
//! block cyclically, which is also what Excel does.

use doc_model::CellValue;

use crate::formula;

/// One cell of the source block the user dragged from.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceCell {
    pub value: CellValue,
    /// Formula source without the leading `=`, when the cell has one.
    pub formula: Option<String>,
}

impl SourceCell {
    pub fn literal(value: CellValue) -> Self {
        Self {
            value,
            formula: None,
        }
    }

    pub fn number(n: f64) -> Self {
        Self::literal(CellValue::Number(n))
    }

    pub fn text(s: &str) -> Self {
        Self::literal(CellValue::Text(s.to_string()))
    }

    pub fn formula(src: &str) -> Self {
        Self {
            value: CellValue::Empty,
            formula: Some(src.to_string()),
        }
    }

    fn as_text(&self) -> String {
        match &self.value {
            CellValue::Text(s) => s.clone(),
            CellValue::Number(n) | CellValue::DateTime(n) => crate::format_number(*n),
            CellValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
            CellValue::Error(e) => e.as_str().to_string(),
            CellValue::Empty => String::new(),
        }
    }

    fn as_number(&self) -> Option<f64> {
        match &self.value {
            CellValue::Number(n) | CellValue::DateTime(n) => Some(*n),
            _ => None,
        }
    }
}

/// The pattern detected in a source block.
#[derive(Debug, Clone, PartialEq)]
pub enum Series {
    /// Arithmetic progression.
    Linear { start: f64, step: f64 },
    /// Text with a trailing integer, e.g. `Item7` or `Q3`.
    TextNumber {
        prefix: String,
        start: i64,
        step: i64,
        width: usize,
    },
    /// A position in one of the built-in lists (days, months).
    List {
        list: &'static [&'static str],
        start: usize,
        step: isize,
        /// True when the source was written in the list's short form.
        short: bool,
    },
    /// Formulas, translated per target cell.
    Formula(Vec<String>),
    /// No pattern — repeat the source block.
    Repeat(Vec<String>),
}

const DAYS_LONG: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const DAYS_SHORT: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS_LONG: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Case-insensitive position in a list.
fn position_in(list: &[&str], s: &str) -> Option<usize> {
    let t = s.trim().to_ascii_lowercase();
    list.iter().position(|e| e.to_ascii_lowercase() == t)
}

/// Split trailing digits from text: `Item07` -> (`Item`, 7, width 2).
fn split_trailing_number(s: &str) -> Option<(String, i64, usize)> {
    let bytes = s.as_bytes();
    let mut i = bytes.len();
    while i > 0 && bytes[i - 1].is_ascii_digit() {
        i -= 1;
    }
    if i == bytes.len() || i == 0 && bytes.is_empty() {
        return None;
    }
    let digits = &s[i..];
    if digits.is_empty() {
        return None;
    }
    let n: i64 = digits.parse().ok()?;
    Some((s[..i].to_string(), n, digits.len()))
}

/// Work out what pattern a source block represents.
pub fn detect(source: &[SourceCell]) -> Series {
    if source.is_empty() {
        return Series::Repeat(Vec::new());
    }

    // Formulas take priority: a block of formulas is always translated.
    if source.iter().any(|c| c.formula.is_some()) {
        return Series::Formula(
            source
                .iter()
                .map(|c| c.formula.clone().unwrap_or_else(|| c.as_text()))
                .collect(),
        );
    }

    // --- numeric progression ---
    let numbers: Option<Vec<f64>> = source.iter().map(|c| c.as_number()).collect();
    if let Some(ns) = numbers {
        if ns.len() == 1 {
            // Excel copies a lone number rather than counting up.
            return Series::Linear {
                start: ns[0],
                step: 0.0,
            };
        }
        let step = ns[1] - ns[0];
        let constant = ns.windows(2).all(|w| (w[1] - w[0] - step).abs() < 1e-9);
        if constant {
            return Series::Linear {
                start: ns[ns.len() - 1] + step,
                step,
            };
        }
        // Numbers with no constant step just repeat.
        return Series::Repeat(source.iter().map(|c| c.as_text()).collect());
    }

    // --- built-in lists ---
    let texts: Vec<String> = source.iter().map(|c| c.as_text()).collect();
    for (list, short) in [
        (&DAYS_SHORT[..], true),
        (&DAYS_LONG[..], false),
        (&MONTHS_SHORT[..], true),
        (&MONTHS_LONG[..], false),
    ] {
        let positions: Option<Vec<usize>> = texts.iter().map(|t| position_in(list, t)).collect();
        let Some(pos) = positions else { continue };
        if pos.is_empty() {
            continue;
        }
        let len = list.len() as isize;
        let step = if pos.len() == 1 {
            1
        } else {
            // Modular difference, so Dec -> Jan reads as +1 not -11.
            let d = (pos[1] as isize - pos[0] as isize).rem_euclid(len);
            if d == 0 {
                1
            } else {
                d
            }
        };
        // Confirm the stride is consistent across the whole source.
        let consistent = pos
            .windows(2)
            .all(|w| (w[1] as isize - w[0] as isize).rem_euclid(len) == step);
        if !consistent {
            continue;
        }
        return Series::List {
            list,
            start: (pos[pos.len() - 1] as isize + step).rem_euclid(len) as usize,
            step,
            short,
        };
    }

    // --- text with a trailing number ---
    let parts: Option<Vec<(String, i64, usize)>> =
        texts.iter().map(|t| split_trailing_number(t)).collect();
    if let Some(ps) = parts {
        let same_prefix = ps.windows(2).all(|w| w[0].0 == w[1].0);
        if same_prefix {
            let step = if ps.len() == 1 { 1 } else { ps[1].1 - ps[0].1 };
            let consistent = ps.windows(2).all(|w| w[1].1 - w[0].1 == step);
            if consistent {
                let last = &ps[ps.len() - 1];
                return Series::TextNumber {
                    prefix: last.0.clone(),
                    start: last.1 + step,
                    step,
                    // Preserve zero padding: Item07 -> Item08, not Item8.
                    width: last.2,
                };
            }
        }
    }

    Series::Repeat(texts)
}

/// Produce the inputs for `count` cells continuing `source`.
///
/// `dr`/`dc` describe the step between consecutive *target* cells, so a
/// downward drag passes `(1, 0)` and a rightward drag `(0, 1)`. They only
/// matter for formulas, which must have their relative references shifted.
///
/// Returned strings are ready for `set_cell_input`, so a formula comes back
/// with its leading `=`.
pub fn fill(source: &[SourceCell], count: usize, dr: i64, dc: i64) -> Vec<String> {
    if source.is_empty() || count == 0 {
        return Vec::new();
    }
    let series = detect(source);
    let n = source.len() as i64;

    (0..count)
        .map(|i| {
            let k = i as i64;
            match &series {
                Series::Linear { start, step } => crate::format_number(start + step * k as f64),

                Series::TextNumber {
                    prefix,
                    start,
                    step,
                    width,
                } => {
                    let v = start + step * k;
                    if *width > 1 && v >= 0 {
                        format!("{prefix}{:0width$}", v, width = width)
                    } else {
                        format!("{prefix}{v}")
                    }
                }

                Series::List {
                    list,
                    start,
                    step,
                    short,
                } => {
                    let len = list.len() as isize;
                    let idx = (*start as isize + step * k as isize).rem_euclid(len) as usize;
                    let _ = short; // the list itself already encodes the form
                    list[idx].to_string()
                }

                Series::Formula(sources) => {
                    // Each target continues from the source cell in the same
                    // position within the block, offset by how many whole
                    // blocks we are past it.
                    let slot = (k % n) as usize;
                    let blocks = k / n + 1;
                    let src = &sources[slot];
                    let shifted = formula::translate_text(src, dr * n * blocks, dc * n * blocks);
                    match shifted {
                        Some(f) => format!("={f}"),
                        // Not translatable, so copy it verbatim rather than
                        // writing something subtly wrong.
                        None => format!("={src}"),
                    }
                }

                Series::Repeat(values) => {
                    if values.is_empty() {
                        String::new()
                    } else {
                        values[(k as usize) % values.len()].clone()
                    }
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nums(v: &[f64]) -> Vec<SourceCell> {
        v.iter().map(|n| SourceCell::number(*n)).collect()
    }

    fn texts(v: &[&str]) -> Vec<SourceCell> {
        v.iter().map(|s| SourceCell::text(s)).collect()
    }

    // --- the headline case from the request ---

    #[test]
    fn one_then_two_continues_three_four_five() {
        // "if sequence we write 1 and below this 2 and then we select 1 and 2
        //  and stretch, it will automatically calculate what should be there"
        assert_eq!(fill(&nums(&[1.0, 2.0]), 3, 1, 0), vec!["3", "4", "5"]);
    }

    #[test]
    fn a_lone_number_copies_rather_than_counting() {
        // Excel's actual behaviour, and the one people misremember.
        assert_eq!(fill(&nums(&[5.0]), 3, 1, 0), vec!["5", "5", "5"]);
    }

    #[test]
    fn the_step_comes_from_the_source_not_from_one() {
        assert_eq!(fill(&nums(&[2.0, 4.0]), 3, 1, 0), vec!["6", "8", "10"]);
        assert_eq!(fill(&nums(&[10.0, 20.0, 30.0]), 2, 1, 0), vec!["40", "50"]);
    }

    #[test]
    fn descending_and_negative_steps_work() {
        assert_eq!(fill(&nums(&[5.0, 3.0]), 3, 1, 0), vec!["1", "-1", "-3"]);
        assert_eq!(fill(&nums(&[0.0, -5.0]), 2, 1, 0), vec!["-10", "-15"]);
    }

    #[test]
    fn fractional_steps_are_preserved() {
        assert_eq!(fill(&nums(&[1.0, 1.5]), 3, 1, 0), vec!["2", "2.5", "3"]);
    }

    #[test]
    fn numbers_with_no_constant_step_just_repeat() {
        assert_eq!(fill(&nums(&[1.0, 5.0, 2.0]), 3, 1, 0), vec!["1", "5", "2"]);
    }

    // --- text patterns ---

    #[test]
    fn a_lone_text_with_a_number_does_increment() {
        // Unlike a bare number, Excel increments text+number from one cell.
        assert_eq!(
            fill(&texts(&["Item1"]), 3, 1, 0),
            vec!["Item2", "Item3", "Item4"]
        );
    }

    #[test]
    fn text_number_honours_the_source_step() {
        assert_eq!(fill(&texts(&["Q1", "Q3"]), 2, 1, 0), vec!["Q5", "Q7"]);
    }

    #[test]
    fn zero_padding_is_preserved() {
        assert_eq!(
            fill(&texts(&["Item08", "Item09"]), 2, 1, 0),
            vec!["Item10", "Item11"]
        );
        assert_eq!(fill(&texts(&["A007"]), 2, 1, 0), vec!["A008", "A009"]);
    }

    #[test]
    fn plain_text_repeats() {
        assert_eq!(
            fill(&texts(&["red", "green"]), 4, 1, 0),
            vec!["red", "green", "red", "green"]
        );
    }

    // --- built-in lists ---

    #[test]
    fn weekdays_continue_and_wrap() {
        assert_eq!(fill(&texts(&["Mon"]), 3, 1, 0), vec!["Tue", "Wed", "Thu"]);
        assert_eq!(
            fill(&texts(&["Sat"]), 2, 1, 0),
            vec!["Sun", "Mon"],
            "the week must wrap"
        );
    }

    #[test]
    fn long_day_names_stay_long() {
        assert_eq!(
            fill(&texts(&["Monday"]), 2, 1, 0),
            vec!["Tuesday", "Wednesday"]
        );
    }

    #[test]
    fn months_continue_and_honour_a_stride() {
        assert_eq!(fill(&texts(&["Jan"]), 2, 1, 0), vec!["Feb", "Mar"]);
        assert_eq!(
            fill(&texts(&["Jan", "Apr"]), 3, 1, 0),
            vec!["Jul", "Oct", "Jan"],
            "quarterly stride, wrapping through the year"
        );
    }

    #[test]
    fn december_to_january_reads_as_plus_one_not_minus_eleven() {
        assert_eq!(fill(&texts(&["Nov", "Dec"]), 2, 1, 0), vec!["Jan", "Feb"]);
    }

    #[test]
    fn day_names_are_case_insensitive() {
        assert_eq!(fill(&texts(&["mon"]), 1, 1, 0), vec!["Tue"]);
        assert_eq!(fill(&texts(&["MON"]), 1, 1, 0), vec!["Tue"]);
    }

    // --- formulas ---

    #[test]
    fn formulas_shift_their_relative_references_downward() {
        let src = vec![SourceCell::formula("A1+B1")];
        assert_eq!(fill(&src, 3, 1, 0), vec!["=A2+B2", "=A3+B3", "=A4+B4"]);
    }

    #[test]
    fn formulas_shift_rightward_when_dragged_across() {
        let src = vec![SourceCell::formula("A1+A2")];
        assert_eq!(fill(&src, 2, 0, 1), vec!["=B1+B2", "=C1+C2"]);
    }

    #[test]
    fn absolute_references_do_not_move_when_filled() {
        let src = vec![SourceCell::formula("A1*$B$1")];
        assert_eq!(
            fill(&src, 2, 1, 0),
            vec!["=A2*$B$1", "=A3*$B$1"],
            "the absolute half must stay pinned"
        );
    }

    #[test]
    fn a_block_of_formulas_continues_per_slot() {
        let src = vec![SourceCell::formula("A1*2"), SourceCell::formula("A2*3")];
        // Two source rows, so the next pair is one whole block further down.
        assert_eq!(fill(&src, 2, 1, 0), vec!["=A3*2", "=A4*3"]);
    }

    #[test]
    fn a_formula_we_cannot_parse_is_copied_verbatim() {
        let src = vec![SourceCell::formula("Sheet2!A1")];
        assert_eq!(fill(&src, 1, 1, 0), vec!["=Sheet2!A1"]);
    }

    // --- edges ---

    #[test]
    fn empty_source_or_zero_count_yields_nothing() {
        assert!(fill(&[], 5, 1, 0).is_empty());
        assert!(fill(&nums(&[1.0]), 0, 1, 0).is_empty());
    }

    #[test]
    fn booleans_and_errors_repeat_rather_than_confusing_the_detector() {
        let src = vec![SourceCell::literal(CellValue::Bool(true))];
        assert_eq!(fill(&src, 2, 1, 0), vec!["TRUE", "TRUE"]);
    }

    #[test]
    fn detect_reports_the_pattern_it_found() {
        assert!(matches!(
            detect(&nums(&[1.0, 2.0])),
            Series::Linear { step, .. } if (step - 1.0).abs() < 1e-9
        ));
        assert!(matches!(detect(&texts(&["Mon"])), Series::List { .. }));
        assert!(matches!(
            detect(&texts(&["Item1"])),
            Series::TextNumber { .. }
        ));
        assert!(matches!(detect(&texts(&["hello"])), Series::Repeat(_)));
        assert!(matches!(
            detect(&[SourceCell::formula("A1")]),
            Series::Formula(_)
        ));
    }

    #[test]
    fn a_long_fill_stays_correct_at_the_far_end() {
        let out = fill(&nums(&[1.0, 2.0]), 1000, 1, 0);
        assert_eq!(out.len(), 1000);
        assert_eq!(out[0], "3");
        assert_eq!(out[999], "1002");
    }
}
