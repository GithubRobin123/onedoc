//! CSV and TSV.
//!
//! Plan reference: §12.5 — "delimiter sniffing, quote and escape handling,
//! ragged-row tolerance, per-column type inference".
//!
//! Written by hand rather than pulled from a crate: the `csv` crate is not in
//! the local registry cache and crates.io is blocked on this network, and the
//! grammar (RFC 4180 plus the usual real-world sloppiness) is small enough
//! that owning it is cheaper than the dependency.
//!
//! **Tolerance is the point.** Real CSV files are malformed constantly:
//! ragged rows, unescaped quotes mid-field, stray CRs, a trailing newline or
//! not. A viewer that refuses them is useless, so every case here degrades to
//! *something displayable* rather than erroring (§16.1 rule 7).

/// A parsed table. Rows may be ragged; the viewer pads them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CsvTable {
    pub rows: Vec<Vec<String>>,
    pub delimiter: char,
    /// Widest row seen — the column count the grid should allocate.
    pub columns: usize,
    /// True when rows had differing field counts.
    pub ragged: bool,
}

impl CsvTable {
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// Field at (row, col), or empty when the row is short.
    pub fn cell(&self, row: usize, col: usize) -> &str {
        self.rows
            .get(row)
            .and_then(|r| r.get(col))
            .map(String::as_str)
            .unwrap_or("")
    }
}

/// Candidate delimiters, in preference order when scores tie.
const CANDIDATES: [char; 4] = [',', '\t', ';', '|'];

/// Guess the delimiter by looking for the candidate that yields the most
/// *consistent* field count across the first several lines.
///
/// Consistency beats raw frequency: prose full of commas inside a
/// semicolon-delimited file would otherwise win on count alone.
pub fn sniff_delimiter(text: &str) -> char {
    let sample: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(20)
        .collect();

    if sample.is_empty() {
        return ',';
    }

    let mut best = (',', -1i64);
    for &delim in &CANDIDATES {
        let counts: Vec<usize> = sample
            .iter()
            .map(|line| count_outside_quotes(line, delim))
            .collect();

        let total: usize = counts.iter().sum();
        if total == 0 {
            continue; // delimiter never appears
        }

        // Reward consistency, then volume.
        let first = counts[0];
        let consistent = counts.iter().filter(|&&c| c == first).count();
        let score = (consistent as i64) * 1000 + total.min(1000) as i64;

        if score > best.1 {
            best = (delim, score);
        }
    }
    best.0
}

fn count_outside_quotes(line: &str, delim: char) -> usize {
    let mut in_quotes = false;
    let mut n = 0;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            // A doubled quote inside a quoted field is an escaped quote.
            if in_quotes && chars.peek() == Some(&'"') {
                chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if c == delim && !in_quotes {
            n += 1;
        }
    }
    n
}

/// Parse CSV text. Never fails — malformed input degrades gracefully.
pub fn parse_csv(text: &str, delimiter: Option<char>) -> CsvTable {
    let delim = delimiter.unwrap_or_else(|| sniff_delimiter(text));

    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    // Tracks whether anything at all was seen on this line, so a trailing
    // newline does not produce a phantom empty row.
    let mut row_started = false;

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"'); // escaped quote
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }

        match c {
            '"' if field.is_empty() => {
                in_quotes = true;
                row_started = true;
            }
            // A quote in the middle of an unquoted field is malformed. Real
            // files do it; keep it literally rather than discarding data.
            '"' => field.push('"'),
            '\r' => {
                // Swallow CR; the following LF ends the row. A lone CR
                // (classic Mac) also ends it.
                if chars.peek() == Some(&'\n') {
                    continue;
                }
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
                row_started = false;
            }
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
                row_started = false;
            }
            c if c == delim => {
                row.push(std::mem::take(&mut field));
                row_started = true;
            }
            _ => {
                field.push(c);
                row_started = true;
            }
        }
    }

    // Flush a final row that had no trailing newline.
    if row_started || !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }

    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let ragged = rows.iter().any(|r| r.len() != columns);

    CsvTable {
        rows,
        delimiter: delim,
        columns,
        ragged,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_simple_csv() {
        let t = parse_csv("a,b,c\n1,2,3\n", None);
        assert_eq!(t.delimiter, ',');
        assert_eq!(t.row_count(), 2);
        assert_eq!(t.columns, 3);
        assert_eq!(t.rows[1], vec!["1", "2", "3"]);
        assert!(!t.ragged);
    }

    #[test]
    fn trailing_newline_does_not_add_a_phantom_row() {
        assert_eq!(parse_csv("a,b\n1,2\n", None).row_count(), 2);
        assert_eq!(parse_csv("a,b\n1,2", None).row_count(), 2);
    }

    #[test]
    fn handles_quoted_fields_with_delimiters_inside() {
        let t = parse_csv("name,note\n\"Smith, John\",\"said \"\"hi\"\"\"\n", None);
        assert_eq!(t.rows[1][0], "Smith, John");
        assert_eq!(t.rows[1][1], r#"said "hi""#);
    }

    #[test]
    fn handles_newlines_inside_quoted_fields() {
        let t = parse_csv("a,b\n\"line1\nline2\",x\n", None);
        assert_eq!(
            t.row_count(),
            2,
            "the embedded newline must not split the row"
        );
        assert_eq!(t.rows[1][0], "line1\nline2");
    }

    #[test]
    fn crlf_is_handled_as_one_row_break() {
        let t = parse_csv("a,b\r\n1,2\r\n", None);
        assert_eq!(t.row_count(), 2);
        assert_eq!(t.rows[0], vec!["a", "b"], "CR must not leak into the field");
    }

    #[test]
    fn lone_cr_also_ends_a_row() {
        let t = parse_csv("a,b\r1,2", None);
        assert_eq!(t.row_count(), 2);
    }

    #[test]
    fn ragged_rows_are_tolerated_and_flagged() {
        let t = parse_csv("a,b,c\n1,2\n3,4,5,6\n", None);
        assert!(t.ragged);
        assert_eq!(t.columns, 4);
        assert_eq!(t.cell(1, 2), "", "short row reads as empty, not a panic");
        assert_eq!(t.cell(99, 99), "", "out of range is empty, not a panic");
    }

    #[test]
    fn unescaped_quote_mid_field_keeps_the_data() {
        // Malformed, but common. Losing the character would be worse.
        let t = parse_csv("a,b\n12\"34,x\n", None);
        assert!(t.rows[1][0].contains('"'), "got {:?}", t.rows[1][0]);
    }

    #[test]
    fn sniffs_tab_delimiter() {
        let t = parse_csv("a\tb\tc\n1\t2\t3\n", None);
        assert_eq!(t.delimiter, '\t');
        assert_eq!(t.columns, 3);
    }

    #[test]
    fn sniffs_semicolon_used_by_european_excel() {
        let t = parse_csv("a;b;c\n1;2;3\n", None);
        assert_eq!(t.delimiter, ';');
    }

    #[test]
    fn consistency_beats_frequency_when_sniffing() {
        // Commas appear more often, but only the semicolon splits every row
        // into the same number of fields.
        let text = "name;note\nA;\"one, two, three\"\nB;\"four, five, six\"\n";
        assert_eq!(sniff_delimiter(text), ';');
    }

    #[test]
    fn single_column_file_still_parses() {
        let t = parse_csv("alpha\nbeta\ngamma\n", None);
        assert_eq!(t.row_count(), 3);
        assert_eq!(t.columns, 1);
        assert_eq!(t.cell(2, 0), "gamma");
    }

    #[test]
    fn empty_input_yields_an_empty_table() {
        let t = parse_csv("", None);
        assert_eq!(t.row_count(), 0);
        assert_eq!(t.columns, 0);
    }

    #[test]
    fn empty_fields_are_preserved() {
        let t = parse_csv("a,,c\n", None);
        assert_eq!(t.rows[0], vec!["a", "", "c"]);
    }

    #[test]
    fn explicit_delimiter_overrides_sniffing() {
        let t = parse_csv("a;b,c\n", Some(','));
        assert_eq!(t.delimiter, ',');
        assert_eq!(t.rows[0], vec!["a;b", "c"]);
    }
}
