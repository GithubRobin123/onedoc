//! The second half of the function library: maths, statistics, text, dates,
//! logic and lookup.
//!
//! Plan reference: MASTER-PLAN.md §12.6.
//!
//! This is a child module of [`super`] purely to keep `formula.rs` readable;
//! it reaches back into the parent for the evaluator and its coercion rules
//! so that every function here agrees with the ones over there about what a
//! blank cell, a boolean or an error means.
//!
//! [`call_ext`] returns `None` for a name it does not know, so the caller can
//! report `#NAME?` from one place.
//!
//! Deliberately absent: `RAND`, `RANDBETWEEN` and the other volatile
//! functions. They would have to recalculate on every edit rather than when
//! their inputs change, which the dependency-ordered recalculation in
//! `lib.rs` has no notion of. `TODAY`/`NOW` are included because they are
//! read once per recalculation and people genuinely need them; they will
//! refresh on the next edit rather than on a timer, which is also what Excel
//! does between recalculations.

use super::{eval, flatten, matches_criterion, num, to_number, to_text};
use doc_model::{CellError, CellValue};

use super::{CellSource, Expr};

/// Days from 1970-01-01 for a civil date, after Howard Hinnant's algorithm.
///
/// Valid for any year in the proleptic Gregorian calendar, which is far more
/// than a spreadsheet needs, and involves no table lookups to get wrong.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let mp = (m + 9) % 12; // March = 0
    let doy = (153 * mp + 2) / 5 + d - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146097 + doe - 719468
}

/// The inverse of [`days_from_civil`].
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11], March = 0
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 1900-03-01 in days-from-1970 (1900-01-01 is -25567), the point past which Excel's phantom leap
/// day shifts every serial number by one.
const EXCEL_1900_03_01: i64 = -25508;

/// A civil date as an Excel serial number.
///
/// Excel believes 1900 was a leap year — a bug inherited from Lotus 1-2-3 and
/// now frozen into the file format. Reproducing it is not optional: a serial
/// read out of a real workbook has to mean the same date here as it does
/// there, so dates from 1900-03-01 onwards carry the extra day.
fn serial_from_civil(y: i64, m: i64, d: i64) -> f64 {
    let u = days_from_civil(y, m, d);
    (if u >= EXCEL_1900_03_01 {
        u + 25569
    } else {
        u + 25568
    }) as f64
}

/// An Excel serial number as a civil date, or `None` for serial 60 — the
/// phantom 29 February 1900, which is not a real date at all.
fn civil_from_serial(serial: f64) -> Option<(i64, i64, i64)> {
    let s = serial.floor() as i64;
    if s < 0 {
        return None;
    }
    match s {
        60 => None,
        _ if s >= 61 => Some(civil_from_days(s - 25569)),
        _ => Some(civil_from_days(s - 25568)),
    }
}

/// Today as an Excel serial, from the system clock.
fn today_serial() -> f64 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    (secs.div_euclid(86_400) + 25569) as f64
}

/// Now as an Excel serial, whole days plus the fraction of the day elapsed.
fn now_serial() -> f64 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    (days + 25569) as f64 + rem as f64 / 86_400.0
}

/// Collect every value an argument list denotes, ranges expanded.
fn values(args: &[Expr], src: &dyn CellSource) -> Vec<CellValue> {
    let mut out = Vec::new();
    for a in args {
        flatten(a, src, &mut out);
    }
    out
}

/// The numbers among a list of arguments, ignoring blanks and text the way
/// the statistical functions do.
fn nums_of(args: &[Expr], src: &dyn CellSource) -> Result<Vec<f64>, CellError> {
    let mut out = Vec::new();
    for v in values(args, src) {
        match v {
            CellValue::Number(n) | CellValue::DateTime(n) => out.push(n),
            CellValue::Error(e) => return Err(e),
            _ => {}
        }
    }
    Ok(out)
}

/// The dimensions of a range argument, for the lookup family.
fn range_bounds(arg: &Expr) -> Option<(u32, u32, u32, u32)> {
    match arg {
        Expr::Range(a, b) => Some((
            a.row.min(b.row),
            a.col.min(b.col),
            a.row.max(b.row),
            a.col.max(b.col),
        )),
        Expr::Ref(a) => Some((a.row, a.col, a.row, a.col)),
        _ => None,
    }
}

/// Greatest common divisor on non-negative integers.
fn gcd2(a: u64, b: u64) -> u64 {
    let (mut a, mut b) = (a, b);
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a
}

/// Population or sample variance, whichever `sample` asks for.
fn variance(v: &[f64], sample: bool) -> Option<f64> {
    let n = v.len();
    if n == 0 || (sample && n < 2) {
        return None;
    }
    let mean = v.iter().sum::<f64>() / n as f64;
    let ss: f64 = v.iter().map(|x| (x - mean) * (x - mean)).sum();
    Some(ss / if sample { (n - 1) as f64 } else { n as f64 })
}

/// Linear-interpolated percentile, which is Excel's `PERCENTILE.INC`.
fn percentile(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() || !(0.0..=1.0).contains(&p) {
        return None;
    }
    if sorted.len() == 1 {
        return Some(sorted[0]);
    }
    let pos = p * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    Some(sorted[lo] + (sorted[hi] - sorted[lo]) * frac)
}

/// The `*IFS` family: pairs of (range, criterion) after an optional first
/// aggregate range.
///
/// Returns the indices of the rows that satisfy every pair, so each caller
/// can aggregate them however it likes.
fn ifs_matches(pairs: &[Expr], src: &dyn CellSource) -> Option<Vec<usize>> {
    if pairs.is_empty() || pairs.len() % 2 != 0 {
        return None;
    }
    let mut keep: Option<Vec<usize>> = None;
    for pair in pairs.chunks(2) {
        let mut candidates = Vec::new();
        flatten(&pair[0], src, &mut candidates);
        let criterion = eval(&pair[1], src);
        let here: Vec<usize> = candidates
            .iter()
            .enumerate()
            .filter(|(_, v)| matches_criterion(v, &criterion))
            .map(|(i, _)| i)
            .collect();
        keep = Some(match keep {
            None => here,
            // Every criterion must hold, so intersect. The lists are short
            // and already sorted, so a retain is fine.
            Some(prev) => {
                let set: std::collections::BTreeSet<usize> = here.into_iter().collect();
                prev.into_iter().filter(|i| set.contains(i)).collect()
            }
        });
    }
    keep
}

/// Dispatch the functions this module owns. `None` means "not mine".
pub(super) fn call_ext(name: &str, args: &[Expr], src: &dyn CellSource) -> Option<CellValue> {
    // These mirror the macros in the parent's `call`, including the reason
    // they are macros: they contain `return`, which must leave the whole
    // function rather than a closure.
    macro_rules! err {
        ($e:expr) => {
            return Some(CellValue::Error($e))
        };
    }
    macro_rules! arg_num {
        ($i:expr) => {
            match args.get($i).map(|a| to_number(&eval(a, src))) {
                Some(Ok(n)) => n,
                Some(Err(e)) => err!(e),
                None => err!(CellError::Value),
            }
        };
    }
    macro_rules! opt_num {
        ($i:expr, $default:expr) => {
            match args.get($i) {
                None => $default,
                Some(a) => match to_number(&eval(a, src)) {
                    Ok(n) => n,
                    Err(e) => err!(e),
                },
            }
        };
    }
    macro_rules! arg_text {
        ($i:expr) => {
            match args.get($i).map(|a| to_text(&eval(a, src))) {
                Some(Ok(s)) => s,
                Some(Err(e)) => err!(e),
                None => err!(CellError::Value),
            }
        };
    }
    macro_rules! all_nums {
        () => {
            match nums_of(args, src) {
                Ok(v) => v,
                Err(e) => err!(e),
            }
        };
    }

    let out = match name {
        // --- maths ---------------------------------------------------------
        "PI" => CellValue::Number(std::f64::consts::PI),
        "EXP" => num(arg_num!(0).exp()),
        "LN" => {
            let x = arg_num!(0);
            if x <= 0.0 {
                err!(CellError::Num)
            }
            num(x.ln())
        }
        "LOG10" => {
            let x = arg_num!(0);
            if x <= 0.0 {
                err!(CellError::Num)
            }
            num(x.log10())
        }
        "LOG" => {
            let x = arg_num!(0);
            let base = opt_num!(1, 10.0);
            if x <= 0.0 || base <= 0.0 || base == 1.0 {
                err!(CellError::Num)
            }
            num(x.log(base))
        }
        "SIN" => num(arg_num!(0).sin()),
        "COS" => num(arg_num!(0).cos()),
        "TAN" => num(arg_num!(0).tan()),
        "ASIN" => {
            let x = arg_num!(0);
            if !(-1.0..=1.0).contains(&x) {
                err!(CellError::Num)
            }
            num(x.asin())
        }
        "ACOS" => {
            let x = arg_num!(0);
            if !(-1.0..=1.0).contains(&x) {
                err!(CellError::Num)
            }
            num(x.acos())
        }
        "ATAN" => num(arg_num!(0).atan()),
        // Excel's argument order is (x, y), the reverse of the usual atan2.
        "ATAN2" => {
            let x = arg_num!(0);
            let y = arg_num!(1);
            if x == 0.0 && y == 0.0 {
                err!(CellError::Div0)
            }
            num(y.atan2(x))
        }
        "SINH" => num(arg_num!(0).sinh()),
        "COSH" => num(arg_num!(0).cosh()),
        "TANH" => num(arg_num!(0).tanh()),
        "DEGREES" => num(arg_num!(0).to_degrees()),
        "RADIANS" => num(arg_num!(0).to_radians()),
        "FACT" => {
            let n = arg_num!(0).trunc();
            if !(0.0..=170.0).contains(&n) {
                err!(CellError::Num)
            }
            let mut acc = 1.0f64;
            for i in 2..=(n as u64) {
                acc *= i as f64;
            }
            num(acc)
        }
        "COMBIN" => {
            let n = arg_num!(0).trunc();
            let k = arg_num!(1).trunc();
            if n < 0.0 || k < 0.0 || k > n {
                err!(CellError::Num)
            }
            // Multiplicative form: no factorial overflow for sane inputs.
            let mut acc = 1.0f64;
            for i in 0..(k as u64) {
                acc = acc * (n - i as f64) / (i as f64 + 1.0);
            }
            num(acc.round())
        }
        "GCD" => {
            let v = all_nums!();
            let mut g = 0u64;
            for x in v {
                if x < 0.0 {
                    err!(CellError::Num)
                }
                g = gcd2(g, x.trunc() as u64);
            }
            CellValue::Number(g as f64)
        }
        "LCM" => {
            let v = all_nums!();
            let mut l = 1u64;
            for x in v {
                if x < 0.0 {
                    err!(CellError::Num)
                }
                let n = x.trunc() as u64;
                if n == 0 {
                    return Some(CellValue::Number(0.0));
                }
                l = l / gcd2(l, n) * n;
            }
            CellValue::Number(l as f64)
        }
        "EVEN" => {
            let x = arg_num!(0);
            // Rounds away from zero to the next even integer.
            let m = (x / 2.0).abs().ceil() * 2.0;
            num(if x < 0.0 { -m } else { m })
        }
        "ODD" => {
            let x = arg_num!(0);
            let a = x.abs();
            let m = ((a + 1.0) / 2.0).ceil() * 2.0 - 1.0;
            num(if x < 0.0 { -m } else { m })
        }
        "MROUND" => {
            let x = arg_num!(0);
            let m = arg_num!(1);
            if m == 0.0 {
                return Some(CellValue::Number(0.0));
            }
            // Excel refuses a multiple with the opposite sign to the number.
            if (x < 0.0) != (m < 0.0) && x != 0.0 {
                err!(CellError::Num)
            }
            num((x / m).round() * m)
        }
        "QUOTIENT" => {
            let a = arg_num!(0);
            let b = arg_num!(1);
            if b == 0.0 {
                err!(CellError::Div0)
            }
            num((a / b).trunc())
        }
        "SUMSQ" => num(all_nums!().iter().map(|x| x * x).sum()),
        "SUMPRODUCT" => {
            if args.is_empty() {
                err!(CellError::Value)
            }
            let columns: Vec<Vec<CellValue>> = args
                .iter()
                .map(|a| {
                    let mut v = Vec::new();
                    flatten(a, src, &mut v);
                    v
                })
                .collect();
            let len = columns[0].len();
            if columns.iter().any(|c| c.len() != len) {
                // Excel requires matching shapes and says #VALUE! otherwise.
                err!(CellError::Value)
            }
            let mut total = 0.0;
            for i in 0..len {
                let mut term = 1.0;
                for col in &columns {
                    // Non-numeric entries count as zero, as Excel does here.
                    term *= match &col[i] {
                        CellValue::Number(n) | CellValue::DateTime(n) => *n,
                        CellValue::Error(e) => err!(*e),
                        _ => 0.0,
                    };
                }
                total += term;
            }
            num(total)
        }

        // --- statistics ----------------------------------------------------
        "STDEV" | "STDEV.S" => match variance(&all_nums!(), true) {
            Some(v) => num(v.sqrt()),
            None => err!(CellError::Div0),
        },
        "STDEVP" | "STDEV.P" => match variance(&all_nums!(), false) {
            Some(v) => num(v.sqrt()),
            None => err!(CellError::Div0),
        },
        "VAR" | "VAR.S" => match variance(&all_nums!(), true) {
            Some(v) => num(v),
            None => err!(CellError::Div0),
        },
        "VARP" | "VAR.P" => match variance(&all_nums!(), false) {
            Some(v) => num(v),
            None => err!(CellError::Div0),
        },
        "MODE" | "MODE.SNGL" => {
            let v = all_nums!();
            // First value reaching the highest count wins, as Excel does.
            let mut best: Option<(f64, usize)> = None;
            for (i, x) in v.iter().enumerate() {
                let count = v[i..].iter().filter(|y| *y == x).count()
                    + v[..i].iter().filter(|y| *y == x).count();
                if count < 2 {
                    continue;
                }
                match best {
                    Some((_, c)) if c >= count => {}
                    _ => best = Some((*x, count)),
                }
            }
            match best {
                Some((x, _)) => num(x),
                None => err!(CellError::NA),
            }
        }
        "LARGE" | "SMALL" => {
            let Some((range, kth)) = args.split_first() else {
                err!(CellError::Value)
            };
            let mut v = match nums_of(std::slice::from_ref(range), src) {
                Ok(v) => v,
                Err(e) => err!(e),
            };
            v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let k = match kth.first().map(|a| to_number(&eval(a, src))) {
                Some(Ok(n)) => n,
                Some(Err(e)) => err!(e),
                None => err!(CellError::Value),
            };
            let k = k.trunc();
            if k < 1.0 || k > v.len() as f64 {
                err!(CellError::Num)
            }
            let i = k as usize - 1;
            num(if name == "LARGE" {
                v[v.len() - 1 - i]
            } else {
                v[i]
            })
        }
        "RANK" | "RANK.EQ" => {
            let x = arg_num!(0);
            let list = match args.get(1) {
                Some(a) => match nums_of(std::slice::from_ref(a), src) {
                    Ok(v) => v,
                    Err(e) => err!(e),
                },
                None => err!(CellError::Value),
            };
            if !list.contains(&x) {
                err!(CellError::NA)
            }
            // Order 0 (or omitted) ranks largest first, anything else smallest.
            let descending = opt_num!(2, 0.0) == 0.0;
            let better = list
                .iter()
                .filter(|y| if descending { **y > x } else { **y < x })
                .count();
            CellValue::Number(better as f64 + 1.0)
        }
        "PERCENTILE" | "PERCENTILE.INC" => {
            let Some((range, rest)) = args.split_first() else {
                err!(CellError::Value)
            };
            let mut v = match nums_of(std::slice::from_ref(range), src) {
                Ok(v) => v,
                Err(e) => err!(e),
            };
            v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let p = match rest.first().map(|a| to_number(&eval(a, src))) {
                Some(Ok(n)) => n,
                Some(Err(e)) => err!(e),
                None => err!(CellError::Value),
            };
            match percentile(&v, p) {
                Some(x) => num(x),
                None => err!(CellError::Num),
            }
        }
        "QUARTILE" | "QUARTILE.INC" => {
            let Some((range, rest)) = args.split_first() else {
                err!(CellError::Value)
            };
            let mut v = match nums_of(std::slice::from_ref(range), src) {
                Ok(v) => v,
                Err(e) => err!(e),
            };
            v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let q = match rest.first().map(|a| to_number(&eval(a, src))) {
                Some(Ok(n)) => n.trunc(),
                Some(Err(e)) => err!(e),
                None => err!(CellError::Value),
            };
            if !(0.0..=4.0).contains(&q) {
                err!(CellError::Num)
            }
            match percentile(&v, q / 4.0) {
                Some(x) => num(x),
                None => err!(CellError::Num),
            }
        }
        "GEOMEAN" => {
            let v = all_nums!();
            if v.is_empty() || v.iter().any(|x| *x <= 0.0) {
                err!(CellError::Num)
            }
            // Through logs, so a long column cannot overflow the product.
            let mean_log = v.iter().map(|x| x.ln()).sum::<f64>() / v.len() as f64;
            num(mean_log.exp())
        }
        "AVEDEV" => {
            let v = all_nums!();
            if v.is_empty() {
                err!(CellError::Num)
            }
            let mean = v.iter().sum::<f64>() / v.len() as f64;
            num(v.iter().map(|x| (x - mean).abs()).sum::<f64>() / v.len() as f64)
        }
        "COUNTIFS" => match ifs_matches(args, src) {
            Some(m) => CellValue::Number(m.len() as f64),
            None => err!(CellError::Value),
        },
        "SUMIFS" | "AVERAGEIFS" | "MAXIFS" | "MINIFS" => {
            let Some((agg, pairs)) = args.split_first() else {
                err!(CellError::Value)
            };
            let Some(rows) = ifs_matches(pairs, src) else {
                err!(CellError::Value)
            };
            let mut agg_values = Vec::new();
            flatten(agg, src, &mut agg_values);
            let picked: Vec<f64> = rows
                .iter()
                .filter_map(|i| match agg_values.get(*i) {
                    Some(CellValue::Number(n)) | Some(CellValue::DateTime(n)) => Some(*n),
                    _ => None,
                })
                .collect();
            match name {
                "SUMIFS" => num(picked.iter().sum()),
                "AVERAGEIFS" => {
                    if picked.is_empty() {
                        err!(CellError::Div0)
                    }
                    num(picked.iter().sum::<f64>() / picked.len() as f64)
                }
                // MAXIFS and MINIFS answer 0 when nothing matched, unlike
                // AVERAGEIFS which is a division and so errors.
                "MAXIFS" => num(picked.iter().cloned().fold(f64::NEG_INFINITY, f64::max))
                    .or_zero(picked.is_empty()),
                _ => num(picked.iter().cloned().fold(f64::INFINITY, f64::min))
                    .or_zero(picked.is_empty()),
            }
        }

        // --- text ----------------------------------------------------------
        "FIND" | "SEARCH" => {
            let needle = arg_text!(0);
            let hay = arg_text!(1);
            let start = opt_num!(2, 1.0).trunc();
            if start < 1.0 {
                err!(CellError::Value)
            }
            // FIND is case-sensitive, SEARCH is not — the only difference.
            let (n, h) = if name == "FIND" {
                (needle.clone(), hay.clone())
            } else {
                (needle.to_lowercase(), hay.to_lowercase())
            };
            let skip = start as usize - 1;
            // Character positions, not bytes: the result is a position a user
            // will feed straight back into MID.
            let chars: Vec<char> = h.chars().collect();
            if skip > chars.len() {
                err!(CellError::Value)
            }
            let tail: String = chars[skip..].iter().collect();
            match tail.find(&n) {
                Some(byte_at) => {
                    let char_at = tail[..byte_at].chars().count();
                    CellValue::Number((skip + char_at + 1) as f64)
                }
                None => err!(CellError::Value),
            }
        }
        "SUBSTITUTE" => {
            let text = arg_text!(0);
            let old = arg_text!(1);
            let new = arg_text!(2);
            if old.is_empty() {
                return Some(CellValue::Text(text));
            }
            match args.get(3) {
                None => CellValue::Text(text.replace(&old, &new)),
                Some(_) => {
                    // Replace only the nth occurrence.
                    let nth = arg_num!(3).trunc();
                    if nth < 1.0 {
                        err!(CellError::Value)
                    }
                    let mut seen = 0i64;
                    let mut out = String::with_capacity(text.len());
                    let mut rest = text.as_str();
                    while let Some(at) = rest.find(&old) {
                        seen += 1;
                        out.push_str(&rest[..at]);
                        if seen == nth as i64 {
                            out.push_str(&new);
                        } else {
                            out.push_str(&old);
                        }
                        rest = &rest[at + old.len()..];
                    }
                    out.push_str(rest);
                    CellValue::Text(out)
                }
            }
        }
        "REPLACE" => {
            let text = arg_text!(0);
            let start = arg_num!(1).trunc();
            let count = arg_num!(2).trunc();
            let new = arg_text!(3);
            if start < 1.0 || count < 0.0 {
                err!(CellError::Value)
            }
            let chars: Vec<char> = text.chars().collect();
            let from = (start as usize - 1).min(chars.len());
            let to = (from + count as usize).min(chars.len());
            let mut out: String = chars[..from].iter().collect();
            out.push_str(&new);
            out.extend(&chars[to..]);
            CellValue::Text(out)
        }
        "REPT" => {
            let text = arg_text!(0);
            let n = arg_num!(1).trunc();
            if n < 0.0 {
                err!(CellError::Value)
            }
            // A cell holds 32767 characters; refuse rather than allocate a
            // gigabyte because someone typed REPT("x",1e9).
            if text.len() as f64 * n > 32_767.0 {
                err!(CellError::Value)
            }
            CellValue::Text(text.repeat(n as usize))
        }
        "PROPER" => {
            let mut out = String::new();
            let mut start_of_word = true;
            for ch in arg_text!(0).chars() {
                if start_of_word {
                    out.extend(ch.to_uppercase());
                } else {
                    out.extend(ch.to_lowercase());
                }
                start_of_word = !ch.is_alphanumeric();
            }
            CellValue::Text(out)
        }
        "EXACT" => CellValue::Bool(arg_text!(0) == arg_text!(1)),
        "TEXTJOIN" => {
            let sep = arg_text!(0);
            let skip_empty = match args.get(1).map(|a| eval(a, src)) {
                Some(CellValue::Bool(b)) => b,
                Some(CellValue::Number(n)) => n != 0.0,
                Some(CellValue::Error(e)) => err!(e),
                _ => true,
            };
            let mut parts = Vec::new();
            for v in values(args.get(2..).unwrap_or(&[]), src) {
                if let CellValue::Error(e) = v {
                    err!(e);
                }
                if skip_empty && matches!(v, CellValue::Empty) {
                    continue;
                }
                match to_text(&v) {
                    Ok(s) => parts.push(s),
                    Err(e) => err!(e),
                }
            }
            CellValue::Text(parts.join(&sep))
        }
        "CHAR" => {
            let n = arg_num!(0).trunc();
            if !(1.0..=255.0).contains(&n) {
                err!(CellError::Value)
            }
            CellValue::Text((n as u8 as char).to_string())
        }
        "UNICHAR" => {
            let n = arg_num!(0).trunc();
            match u32::try_from(n as i64).ok().and_then(char::from_u32) {
                Some(ch) => CellValue::Text(ch.to_string()),
                None => err!(CellError::Value),
            }
        }
        "CODE" | "UNICODE" => match arg_text!(0).chars().next() {
            Some(ch) => CellValue::Number(ch as u32 as f64),
            None => err!(CellError::Value),
        },
        "T" => match args.first().map(|a| eval(a, src)) {
            // T keeps text and blanks everything else, which is exactly what
            // makes it useful for guarding a formula against a number.
            Some(CellValue::Text(s)) => CellValue::Text(s),
            Some(CellValue::Error(e)) => err!(e),
            _ => CellValue::Text(String::new()),
        },
        "CLEAN" => CellValue::Text(
            arg_text!(0)
                .chars()
                .filter(|c| !c.is_control())
                .collect::<String>(),
        ),

        // --- logic ---------------------------------------------------------
        "XOR" => {
            let mut odd = false;
            for v in values(args, src) {
                match v {
                    CellValue::Error(e) => err!(e),
                    CellValue::Empty => {}
                    other => {
                        let n = match to_number(&other) {
                            Ok(n) => n,
                            Err(e) => err!(e),
                        };
                        if n != 0.0 {
                            odd = !odd;
                        }
                    }
                }
            }
            CellValue::Bool(odd)
        }
        "IFS" => {
            if args.len() < 2 || args.len() % 2 != 0 {
                err!(CellError::Value)
            }
            for pair in args.chunks(2) {
                match to_number(&eval(&pair[0], src)) {
                    Ok(n) if n != 0.0 => return Some(eval(&pair[1], src)),
                    Ok(_) => {}
                    Err(e) => err!(e),
                }
            }
            // No condition held. Excel says #N/A rather than blank.
            err!(CellError::NA)
        }
        "SWITCH" => {
            if args.len() < 3 {
                err!(CellError::Value)
            }
            let subject = eval(&args[0], src);
            let rest = &args[1..];
            let mut i = 0;
            while i + 1 < rest.len() {
                if eval(&rest[i], src) == subject {
                    return Some(eval(&rest[i + 1], src));
                }
                i += 2;
            }
            // A trailing odd argument is the default.
            if rest.len() % 2 == 1 {
                return Some(eval(&rest[rest.len() - 1], src));
            }
            err!(CellError::NA)
        }
        "IFNA" => {
            let v = eval(args.first()?, src);
            if matches!(v, CellValue::Error(CellError::NA)) {
                match args.get(1) {
                    Some(a) => eval(a, src),
                    None => err!(CellError::Value),
                }
            } else {
                v
            }
        }
        "NA" => CellValue::Error(CellError::NA),
        "ISNA" => CellValue::Bool(matches!(
            args.first().map(|a| eval(a, src)),
            Some(CellValue::Error(CellError::NA))
        )),
        "ISLOGICAL" => CellValue::Bool(matches!(
            args.first().map(|a| eval(a, src)),
            Some(CellValue::Bool(_))
        )),
        "ISEVEN" => CellValue::Bool(arg_num!(0).trunc() as i64 % 2 == 0),
        "ISODD" => CellValue::Bool(arg_num!(0).trunc() as i64 % 2 != 0),

        // --- lookup --------------------------------------------------------
        "CHOOSE" => {
            let i = arg_num!(0).trunc();
            if i < 1.0 || i as usize >= args.len() {
                err!(CellError::Value)
            }
            eval(&args[i as usize], src)
        }
        "ROWS" => match args.first().and_then(range_bounds) {
            Some((t, _, b, _)) => CellValue::Number((b - t + 1) as f64),
            None => err!(CellError::Value),
        },
        "COLUMNS" => match args.first().and_then(range_bounds) {
            Some((_, l, _, r)) => CellValue::Number((r - l + 1) as f64),
            None => err!(CellError::Value),
        },
        // ROW()/COLUMN() with no argument would need the address of the cell
        // being evaluated, which the evaluator does not carry; with a
        // reference they are just the reference's own coordinates.
        "ROW" => match args.first().and_then(range_bounds) {
            Some((t, _, _, _)) => CellValue::Number(t as f64 + 1.0),
            None => err!(CellError::Value),
        },
        "COLUMN" => match args.first().and_then(range_bounds) {
            Some((_, l, _, _)) => CellValue::Number(l as f64 + 1.0),
            None => err!(CellError::Value),
        },
        "HLOOKUP" => {
            let needle = eval(args.first()?, src);
            let Some((top, left, bottom, right)) = args.get(1).and_then(range_bounds) else {
                err!(CellError::Value)
            };
            let index = arg_num!(2).trunc();
            if index < 1.0 || top + index as u32 - 1 > bottom {
                err!(CellError::Value)
            }
            // Default is Excel's approximate match on a sorted first row.
            let approx = opt_num!(3, 1.0) != 0.0;
            let mut best: Option<u32> = None;
            for c in left..=right {
                let v = src.value_at(top, c);
                if v == needle {
                    best = Some(c);
                    break;
                }
                if approx && le(&v, &needle) {
                    best = Some(c);
                }
            }
            match best {
                Some(c) => src.value_at(top + index as u32 - 1, c),
                None => err!(CellError::NA),
            }
        }
        "XLOOKUP" => {
            let needle = eval(args.first()?, src);
            let Some((lt, ll, lb, lr)) = args.get(1).and_then(range_bounds) else {
                err!(CellError::Value)
            };
            let Some((rt, rl, rb, rr)) = args.get(2).and_then(range_bounds) else {
                err!(CellError::Value)
            };
            // XLOOKUP works along whichever axis the lookup array runs.
            let vertical = lb > lt || rb > rt;
            let count = if vertical { lb - lt + 1 } else { lr - ll + 1 };
            let ret_count = if vertical { rb - rt + 1 } else { rr - rl + 1 };
            if count != ret_count {
                err!(CellError::Value)
            }
            let mut found = None;
            for i in 0..count {
                let v = if vertical {
                    src.value_at(lt + i, ll)
                } else {
                    src.value_at(lt, ll + i)
                };
                if v == needle {
                    found = Some(i);
                    break;
                }
            }
            match found {
                Some(i) => {
                    if vertical {
                        src.value_at(rt + i, rl)
                    } else {
                        src.value_at(rt, rl + i)
                    }
                }
                // The fourth argument is what to show instead of #N/A, which
                // is the whole reason people moved to XLOOKUP.
                None => match args.get(3) {
                    Some(a) => eval(a, src),
                    None => err!(CellError::NA),
                },
            }
        }

        // --- dates ---------------------------------------------------------
        "TODAY" => CellValue::DateTime(today_serial()),
        "NOW" => CellValue::DateTime(now_serial()),
        "DATE" => {
            let y = arg_num!(0).trunc() as i64;
            let m = arg_num!(1).trunc() as i64;
            let d = arg_num!(2).trunc() as i64;
            // Excel rolls months and days past their range into the next
            // year or month, which is what makes DATE(y, m+1, 0) idiomatic
            // for "last day of month".
            let (y, m) = (y + (m - 1).div_euclid(12), (m - 1).rem_euclid(12) + 1);
            let serial = serial_from_civil(y, m, 1) + (d - 1) as f64;
            if serial < 0.0 {
                err!(CellError::Num)
            }
            CellValue::DateTime(serial)
        }
        "YEAR" | "MONTH" | "DAY" | "WEEKDAY" | "WEEKNUM" => {
            let serial = arg_num!(0);
            let Some((y, m, d)) = civil_from_serial(serial) else {
                err!(CellError::Num)
            };
            match name {
                "YEAR" => CellValue::Number(y as f64),
                "MONTH" => CellValue::Number(m as f64),
                "DAY" => CellValue::Number(d as f64),
                "WEEKDAY" => {
                    // Serial 1 (1900-01-01) is a Sunday in Excel's calendar,
                    // and type 1 numbers Sunday as 1.
                    let s = serial.floor() as i64;
                    let dow = s.rem_euclid(7); // 0 = Saturday
                    let sunday_based = (dow + 6) % 7; // 0 = Sunday
                    match opt_num!(1, 1.0).trunc() as i64 {
                        1 => CellValue::Number(sunday_based as f64 + 1.0),
                        2 => CellValue::Number(((sunday_based + 6) % 7) as f64 + 1.0),
                        3 => CellValue::Number(((sunday_based + 6) % 7) as f64),
                        _ => err!(CellError::Num),
                    }
                }
                _ => {
                    let jan1 = serial_from_civil(y, 1, 1);
                    let dow_jan1 = (jan1 as i64).rem_euclid(7); // 0 = Saturday
                    let sunday_based = (dow_jan1 + 6) % 7;
                    let days = serial.floor() - jan1;
                    CellValue::Number(((days + sunday_based as f64) / 7.0).floor() + 1.0)
                }
            }
        }
        "DAYS" => num(arg_num!(0).floor() - arg_num!(1).floor()),
        "EDATE" | "EOMONTH" => {
            let serial = arg_num!(0);
            let offset = arg_num!(1).trunc() as i64;
            let Some((y, m, d)) = civil_from_serial(serial) else {
                err!(CellError::Num)
            };
            let total = (y * 12 + m - 1) + offset;
            let (ny, nm) = (total.div_euclid(12), total.rem_euclid(12) + 1);
            // Days in the target month, from the day before the next month.
            let first_next = if nm == 12 {
                serial_from_civil(ny + 1, 1, 1)
            } else {
                serial_from_civil(ny, nm + 1, 1)
            };
            let last_day = first_next - serial_from_civil(ny, nm, 1);
            if name == "EOMONTH" {
                CellValue::DateTime(first_next - 1.0)
            } else {
                // EDATE clamps: 31 January plus one month is 28 February.
                let day = (d as f64).min(last_day);
                CellValue::DateTime(serial_from_civil(ny, nm, 1) + day - 1.0)
            }
        }
        "TIME" => {
            let h = arg_num!(0).trunc();
            let mi = arg_num!(1).trunc();
            let s = arg_num!(2).trunc();
            let total = h * 3600.0 + mi * 60.0 + s;
            if total < 0.0 {
                err!(CellError::Num)
            }
            // A time is the fraction of a day, and rolls over past 24 hours.
            CellValue::DateTime((total % 86_400.0) / 86_400.0)
        }
        "HOUR" | "MINUTE" | "SECOND" => {
            let serial = arg_num!(0);
            if serial < 0.0 {
                err!(CellError::Num)
            }
            // Round to the nearest second first: 0.5 of a day stored as a
            // float is 11:59:59.9999 otherwise.
            let secs = ((serial - serial.floor()) * 86_400.0).round() as i64 % 86_400;
            CellValue::Number(match name {
                "HOUR" => (secs / 3600) as f64,
                "MINUTE" => ((secs % 3600) / 60) as f64,
                _ => (secs % 60) as f64,
            })
        }

        _ => return None,
    };
    Some(out)
}

/// Ordering helper for approximate lookup: is `v` at or below `needle`?
fn le(v: &CellValue, needle: &CellValue) -> bool {
    match (v, needle) {
        (CellValue::Text(a), CellValue::Text(b)) => a.to_lowercase() <= b.to_lowercase(),
        _ => match (to_number(v), to_number(needle)) {
            (Ok(a), Ok(b)) => a <= b,
            _ => false,
        },
    }
}

/// MAX/MIN over nothing is 0 in Excel, not an error and not infinity.
trait OrZero {
    fn or_zero(self, empty: bool) -> CellValue;
}
impl OrZero for CellValue {
    fn or_zero(self, empty: bool) -> CellValue {
        if empty {
            CellValue::Number(0.0)
        } else {
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formula::{parse, RefAddr};

    /// A tiny grid so the tests can exercise ranges.
    struct Grid(Vec<Vec<CellValue>>);

    impl CellSource for Grid {
        fn value_at(&self, row: u32, col: u32) -> CellValue {
            self.0
                .get(row as usize)
                .and_then(|r| r.get(col as usize))
                .cloned()
                .unwrap_or(CellValue::Empty)
        }
    }

    fn n(v: f64) -> CellValue {
        CellValue::Number(v)
    }

    fn t(s: &str) -> CellValue {
        CellValue::Text(s.to_string())
    }

    fn empty() -> Grid {
        Grid(vec![])
    }

    /// `parse` takes the formula without its leading `=`, as the sheet does.
    fn run(src: &dyn CellSource, formula: &str) -> CellValue {
        let src_text = formula.strip_prefix('=').unwrap_or(formula);
        let expr = parse(src_text).unwrap_or_else(|| panic!("failed to parse {formula:?}"));
        eval(&expr, src)
    }

    fn approx(v: CellValue, want: f64) {
        match v {
            CellValue::Number(x) | CellValue::DateTime(x) => {
                assert!((x - want).abs() < 1e-9, "got {x}, want {want}");
            }
            other => panic!("expected a number, got {other:?}"),
        }
    }

    #[test]
    fn an_unknown_name_is_left_for_the_caller_to_reject() {
        assert!(call_ext("NOSUCHFUNCTION", &[], &empty()).is_none());
    }

    // --- maths -------------------------------------------------------------

    #[test]
    fn trig_and_logs_agree_with_the_textbook() {
        approx(run(&empty(), "=PI()"), std::f64::consts::PI);
        approx(run(&empty(), "=SIN(0)"), 0.0);
        approx(run(&empty(), "=COS(0)"), 1.0);
        approx(run(&empty(), "=DEGREES(PI())"), 180.0);
        approx(run(&empty(), "=RADIANS(180)"), std::f64::consts::PI);
        approx(run(&empty(), "=LOG(8,2)"), 3.0);
        approx(run(&empty(), "=LOG10(1000)"), 3.0);
        approx(run(&empty(), "=LN(EXP(1))"), 1.0);
        // Excel's ATAN2 takes x first, which is the reverse of everyone else.
        approx(run(&empty(), "=ATAN2(1,1)"), std::f64::consts::FRAC_PI_4);
    }

    #[test]
    fn logs_of_zero_and_below_are_num_errors_not_infinities() {
        assert_eq!(run(&empty(), "=LN(0)"), CellValue::Error(CellError::Num));
        assert_eq!(
            run(&empty(), "=LOG10(-1)"),
            CellValue::Error(CellError::Num)
        );
        assert_eq!(run(&empty(), "=ASIN(2)"), CellValue::Error(CellError::Num));
    }

    #[test]
    fn rounding_helpers_round_away_from_zero_like_excel() {
        approx(run(&empty(), "=EVEN(3)"), 4.0);
        approx(run(&empty(), "=EVEN(-3)"), -4.0);
        approx(run(&empty(), "=EVEN(2)"), 2.0);
        approx(run(&empty(), "=ODD(2)"), 3.0);
        approx(run(&empty(), "=ODD(-2)"), -3.0);
        approx(run(&empty(), "=ODD(3)"), 3.0);
        approx(run(&empty(), "=MROUND(10,3)"), 9.0);
        approx(run(&empty(), "=MROUND(11,3)"), 12.0);
        approx(run(&empty(), "=QUOTIENT(7,2)"), 3.0);
        approx(run(&empty(), "=QUOTIENT(-7,2)"), -3.0);
    }

    #[test]
    fn mround_refuses_a_multiple_of_the_opposite_sign() {
        // Excel is strict here, and silently returning a value would hide a
        // mistake in the sheet.
        assert_eq!(
            run(&empty(), "=MROUND(10,-3)"),
            CellValue::Error(CellError::Num)
        );
    }

    #[test]
    fn factorials_and_combinations() {
        approx(run(&empty(), "=FACT(0)"), 1.0);
        approx(run(&empty(), "=FACT(5)"), 120.0);
        approx(run(&empty(), "=COMBIN(5,2)"), 10.0);
        approx(run(&empty(), "=COMBIN(49,6)"), 13_983_816.0);
        assert_eq!(run(&empty(), "=FACT(-1)"), CellValue::Error(CellError::Num));
    }

    #[test]
    fn gcd_and_lcm() {
        approx(run(&empty(), "=GCD(12,18)"), 6.0);
        approx(run(&empty(), "=LCM(4,6)"), 12.0);
        approx(run(&empty(), "=LCM(4,0)"), 0.0);
    }

    #[test]
    fn sumproduct_multiplies_columns_pairwise() {
        let g = Grid(vec![
            vec![n(1.0), n(4.0)],
            vec![n(2.0), n(5.0)],
            vec![n(3.0), n(6.0)],
        ]);
        approx(run(&g, "=SUMPRODUCT(A1:A3,B1:B3)"), 32.0);
        approx(run(&g, "=SUMSQ(A1:A3)"), 14.0);
    }

    #[test]
    fn sumproduct_rejects_mismatched_shapes() {
        let g = Grid(vec![vec![n(1.0), n(4.0)], vec![n(2.0), n(5.0)]]);
        assert_eq!(
            run(&g, "=SUMPRODUCT(A1:A2,B1:B1)"),
            CellValue::Error(CellError::Value)
        );
    }

    // --- statistics --------------------------------------------------------

    #[test]
    fn sample_and_population_spread_differ_by_their_denominator() {
        let g = Grid(vec![
            vec![n(2.0)],
            vec![n(4.0)],
            vec![n(4.0)],
            vec![n(4.0)],
            vec![n(5.0)],
            vec![n(5.0)],
            vec![n(7.0)],
            vec![n(9.0)],
        ]);
        approx(run(&g, "=VARP(A1:A8)"), 4.0);
        approx(run(&g, "=STDEVP(A1:A8)"), 2.0);
        approx(run(&g, "=VAR(A1:A8)"), 32.0 / 7.0);
        approx(run(&g, "=AVEDEV(A1:A8)"), 1.5);
    }

    #[test]
    fn a_single_value_has_no_sample_variance() {
        let g = Grid(vec![vec![n(3.0)]]);
        assert_eq!(run(&g, "=VAR(A1:A1)"), CellValue::Error(CellError::Div0));
        approx(run(&g, "=VARP(A1:A1)"), 0.0);
    }

    #[test]
    fn large_small_rank_and_percentile() {
        let g = Grid(vec![
            vec![n(10.0)],
            vec![n(30.0)],
            vec![n(20.0)],
            vec![n(40.0)],
        ]);
        approx(run(&g, "=LARGE(A1:A4,1)"), 40.0);
        approx(run(&g, "=SMALL(A1:A4,1)"), 10.0);
        approx(run(&g, "=LARGE(A1:A4,2)"), 30.0);
        // Rank defaults to largest-first.
        approx(run(&g, "=RANK(30,A1:A4)"), 2.0);
        approx(run(&g, "=RANK(30,A1:A4,1)"), 3.0);
        approx(run(&g, "=PERCENTILE(A1:A4,0.5)"), 25.0);
        approx(run(&g, "=QUARTILE(A1:A4,2)"), 25.0);
        approx(run(&g, "=QUARTILE(A1:A4,0)"), 10.0);
        approx(run(&g, "=QUARTILE(A1:A4,4)"), 40.0);
    }

    #[test]
    fn a_kth_beyond_the_data_is_a_num_error() {
        let g = Grid(vec![vec![n(1.0)], vec![n(2.0)]]);
        assert_eq!(run(&g, "=LARGE(A1:A2,5)"), CellValue::Error(CellError::Num));
        assert_eq!(run(&g, "=SMALL(A1:A2,0)"), CellValue::Error(CellError::Num));
    }

    #[test]
    fn mode_reports_the_first_most_common_value_and_na_when_all_unique() {
        let g = Grid(vec![vec![n(1.0)], vec![n(2.0)], vec![n(2.0)], vec![n(3.0)]]);
        approx(run(&g, "=MODE(A1:A4)"), 2.0);
        let unique = Grid(vec![vec![n(1.0)], vec![n(2.0)]]);
        assert_eq!(
            run(&unique, "=MODE(A1:A2)"),
            CellValue::Error(CellError::NA)
        );
    }

    #[test]
    fn the_ifs_family_requires_every_criterion_to_hold() {
        // region | rep | amount
        let g = Grid(vec![
            vec![t("North"), t("Ann"), n(100.0)],
            vec![t("South"), t("Ann"), n(200.0)],
            vec![t("North"), t("Bob"), n(300.0)],
            vec![t("North"), t("Ann"), n(400.0)],
        ]);
        approx(run(&g, r#"=COUNTIFS(A1:A4,"North")"#), 3.0);
        approx(run(&g, r#"=COUNTIFS(A1:A4,"North",B1:B4,"Ann")"#), 2.0);
        approx(
            run(&g, r#"=SUMIFS(C1:C4,A1:A4,"North",B1:B4,"Ann")"#),
            500.0,
        );
        approx(run(&g, r#"=AVERAGEIFS(C1:C4,A1:A4,"North")"#), 800.0 / 3.0);
        approx(run(&g, r#"=MAXIFS(C1:C4,A1:A4,"North")"#), 400.0);
        approx(run(&g, r#"=MINIFS(C1:C4,A1:A4,"North")"#), 100.0);
        approx(run(&g, r#"=SUMIFS(C1:C4,C1:C4,">150")"#), 900.0);
    }

    #[test]
    fn ifs_with_no_matches_answers_zero_for_max_and_errors_for_average() {
        let g = Grid(vec![vec![t("North"), n(100.0)]]);
        approx(run(&g, r#"=MAXIFS(B1:B1,A1:A1,"West")"#), 0.0);
        assert_eq!(
            run(&g, r#"=AVERAGEIFS(B1:B1,A1:A1,"West")"#),
            CellValue::Error(CellError::Div0)
        );
    }

    #[test]
    fn an_odd_number_of_criteria_arguments_is_rejected() {
        let g = Grid(vec![vec![t("x")]]);
        assert_eq!(
            run(&g, "=COUNTIFS(A1:A1)"),
            CellValue::Error(CellError::Value)
        );
    }

    // --- text --------------------------------------------------------------

    #[test]
    fn find_is_case_sensitive_and_search_is_not() {
        assert_eq!(run(&empty(), r#"=FIND("b","abc")"#), n(2.0));
        assert_eq!(
            run(&empty(), r#"=FIND("B","abc")"#),
            CellValue::Error(CellError::Value)
        );
        assert_eq!(run(&empty(), r#"=SEARCH("B","abc")"#), n(2.0));
        assert_eq!(run(&empty(), r#"=FIND("a","banana",3)"#), n(4.0));
    }

    #[test]
    fn find_counts_characters_not_bytes() {
        // A position from FIND goes straight into MID, so it has to be a
        // character index or accented text silently slices wrongly.
        assert_eq!(run(&empty(), r#"=FIND("z","ünz")"#), n(3.0));
        assert_eq!(run(&empty(), r#"=MID("ünz",3,1)"#), t("z"));
    }

    #[test]
    fn substitute_replaces_all_or_one() {
        assert_eq!(run(&empty(), r#"=SUBSTITUTE("a-b-c","-","+")"#), t("a+b+c"));
        assert_eq!(
            run(&empty(), r#"=SUBSTITUTE("a-b-c","-","+",2)"#),
            t("a-b+c")
        );
        // An empty needle would loop forever if it were not short-circuited.
        assert_eq!(run(&empty(), r#"=SUBSTITUTE("abc","","x")"#), t("abc"));
    }

    #[test]
    fn replace_rept_proper_and_exact() {
        assert_eq!(run(&empty(), r#"=REPLACE("abcdef",2,3,"X")"#), t("aXef"));
        assert_eq!(run(&empty(), r#"=REPT("ab",3)"#), t("ababab"));
        assert_eq!(
            run(&empty(), r#"=PROPER("hello wide world")"#),
            t("Hello Wide World")
        );
        assert_eq!(run(&empty(), r#"=EXACT("a","A")"#), CellValue::Bool(false));
        assert_eq!(run(&empty(), r#"=EXACT("a","a")"#), CellValue::Bool(true));
    }

    #[test]
    fn rept_refuses_to_build_something_larger_than_a_cell() {
        assert_eq!(
            run(&empty(), r#"=REPT("abcdefghij",100000)"#),
            CellValue::Error(CellError::Value)
        );
    }

    #[test]
    fn textjoin_can_keep_or_drop_the_blanks() {
        let g = Grid(vec![vec![t("a")], vec![CellValue::Empty], vec![t("c")]]);
        assert_eq!(run(&g, r#"=TEXTJOIN("-",TRUE,A1:A3)"#), t("a-c"));
        assert_eq!(run(&g, r#"=TEXTJOIN("-",FALSE,A1:A3)"#), t("a--c"));
    }

    #[test]
    fn char_and_code_round_trip() {
        assert_eq!(run(&empty(), "=CHAR(65)"), t("A"));
        assert_eq!(run(&empty(), r#"=CODE("A")"#), n(65.0));
        assert_eq!(run(&empty(), "=UNICHAR(8364)"), t("€"));
        assert_eq!(run(&empty(), r#"=UNICODE("€")"#), n(8364.0));
        assert_eq!(
            run(&empty(), "=CHAR(0)"),
            CellValue::Error(CellError::Value)
        );
    }

    // --- logic -------------------------------------------------------------

    #[test]
    fn xor_is_true_for_an_odd_number_of_truths() {
        assert_eq!(run(&empty(), "=XOR(TRUE(),FALSE())"), CellValue::Bool(true));
        assert_eq!(run(&empty(), "=XOR(TRUE(),TRUE())"), CellValue::Bool(false));
        assert_eq!(
            run(&empty(), "=XOR(TRUE(),TRUE(),TRUE())"),
            CellValue::Bool(true)
        );
    }

    #[test]
    fn ifs_takes_the_first_condition_that_holds() {
        let g = Grid(vec![vec![n(75.0)]]);
        assert_eq!(run(&g, r#"=IFS(A1>90,"A",A1>70,"B",A1>50,"C")"#), t("B"));
        let low = Grid(vec![vec![n(10.0)]]);
        assert_eq!(
            run(&low, r#"=IFS(A1>90,"A",A1>70,"B")"#),
            CellValue::Error(CellError::NA)
        );
    }

    #[test]
    fn switch_matches_a_value_and_falls_back_to_its_default() {
        let g = Grid(vec![vec![n(2.0)]]);
        assert_eq!(run(&g, r#"=SWITCH(A1,1,"one",2,"two")"#), t("two"));
        assert_eq!(
            run(&g, r#"=SWITCH(A1,1,"one",3,"three","other")"#),
            t("other")
        );
        assert_eq!(
            run(&g, r#"=SWITCH(A1,1,"one",3,"three")"#),
            CellValue::Error(CellError::NA)
        );
    }

    #[test]
    fn ifna_catches_only_na_and_lets_other_errors_through() {
        assert_eq!(run(&empty(), r#"=IFNA(NA(),"missing")"#), t("missing"));
        assert_eq!(run(&empty(), r#"=IFNA(5,"missing")"#), n(5.0));
        // A #DIV/0! is a different problem and must stay visible.
        assert_eq!(
            run(&empty(), r#"=IFNA(1/0,"missing")"#),
            CellValue::Error(CellError::Div0)
        );
    }

    #[test]
    fn parity_and_type_tests() {
        assert_eq!(run(&empty(), "=ISEVEN(4)"), CellValue::Bool(true));
        assert_eq!(run(&empty(), "=ISODD(4)"), CellValue::Bool(false));
        assert_eq!(run(&empty(), "=ISLOGICAL(TRUE())"), CellValue::Bool(true));
        assert_eq!(run(&empty(), "=ISLOGICAL(1)"), CellValue::Bool(false));
        assert_eq!(run(&empty(), "=ISNA(NA())"), CellValue::Bool(true));
    }

    // --- lookup ------------------------------------------------------------

    #[test]
    fn choose_rows_and_columns() {
        let g = Grid(vec![
            vec![n(1.0), n(2.0), n(3.0)],
            vec![n(4.0), n(5.0), n(6.0)],
        ]);
        assert_eq!(run(&g, r#"=CHOOSE(2,"a","b","c")"#), t("b"));
        assert_eq!(run(&g, "=ROWS(A1:C2)"), n(2.0));
        assert_eq!(run(&g, "=COLUMNS(A1:C2)"), n(3.0));
        assert_eq!(run(&g, "=ROW(B3)"), n(3.0));
        assert_eq!(run(&g, "=COLUMN(B3)"), n(2.0));
        assert_eq!(
            run(&g, "=CHOOSE(9,1,2)"),
            CellValue::Error(CellError::Value)
        );
    }

    #[test]
    fn hlookup_reads_across_then_down() {
        let g = Grid(vec![
            vec![t("a"), t("b"), t("c")],
            vec![n(1.0), n(2.0), n(3.0)],
        ]);
        assert_eq!(run(&g, r#"=HLOOKUP("b",A1:C2,2,FALSE())"#), n(2.0));
        assert_eq!(
            run(&g, r#"=HLOOKUP("zz",A1:C2,2,FALSE())"#),
            CellValue::Error(CellError::NA)
        );
    }

    #[test]
    fn xlookup_returns_a_parallel_column_and_its_own_fallback() {
        let g = Grid(vec![
            vec![t("apple"), n(10.0)],
            vec![t("pear"), n(20.0)],
            vec![t("plum"), n(30.0)],
        ]);
        assert_eq!(run(&g, r#"=XLOOKUP("pear",A1:A3,B1:B3)"#), n(20.0));
        assert_eq!(run(&g, r#"=XLOOKUP("fig",A1:A3,B1:B3,"none")"#), t("none"));
        assert_eq!(
            run(&g, r#"=XLOOKUP("fig",A1:A3,B1:B3)"#),
            CellValue::Error(CellError::NA)
        );
    }

    #[test]
    fn xlookup_rejects_arrays_of_different_lengths() {
        let g = Grid(vec![vec![t("a"), n(1.0)], vec![t("b"), n(2.0)]]);
        assert_eq!(
            run(&g, r#"=XLOOKUP("a",A1:A2,B1:B1)"#),
            CellValue::Error(CellError::Value)
        );
    }

    // --- dates -------------------------------------------------------------

    #[test]
    fn the_civil_calendar_round_trips() {
        for (y, m, d) in [
            (1900, 1, 1),
            (1970, 1, 1),
            (2000, 2, 29),
            (2024, 12, 31),
            (2099, 6, 15),
        ] {
            let days = days_from_civil(y, m, d);
            assert_eq!(civil_from_days(days), (y, m, d), "{y}-{m}-{d}");
        }
    }

    #[test]
    fn serials_match_the_numbers_excel_actually_stores() {
        // These are the values a real workbook holds, phantom leap day and
        // all. 1900-01-01 is 1; 1900-03-01 is 61, not 60.
        assert_eq!(serial_from_civil(1900, 1, 1), 1.0);
        assert_eq!(serial_from_civil(1900, 2, 28), 59.0);
        assert_eq!(serial_from_civil(1900, 3, 1), 61.0);
        assert_eq!(serial_from_civil(2020, 1, 1), 43831.0);
        assert_eq!(serial_from_civil(2024, 2, 29), 45351.0);
    }

    #[test]
    fn serial_sixty_is_the_phantom_day_and_has_no_real_date() {
        assert_eq!(civil_from_serial(60.0), None);
        assert_eq!(civil_from_serial(59.0), Some((1900, 2, 28)));
        assert_eq!(civil_from_serial(61.0), Some((1900, 3, 1)));
        assert_eq!(run(&empty(), "=YEAR(60)"), CellValue::Error(CellError::Num));
    }

    #[test]
    fn date_parts_come_back_out_of_a_serial() {
        assert_eq!(
            run(&empty(), "=DATE(2020,1,1)"),
            CellValue::DateTime(43831.0)
        );
        assert_eq!(run(&empty(), "=YEAR(43831)"), n(2020.0));
        assert_eq!(run(&empty(), "=MONTH(43831)"), n(1.0));
        assert_eq!(run(&empty(), "=DAY(43831)"), n(1.0));
        assert_eq!(run(&empty(), "=DAYS(43832,43831)"), n(1.0));
    }

    #[test]
    fn date_rolls_over_out_of_range_months_and_days() {
        // DATE(y, m+1, 0) is the idiomatic "last day of month".
        assert_eq!(
            run(&empty(), "=DATE(2020,13,1)"),
            run(&empty(), "=DATE(2021,1,1)")
        );
        assert_eq!(
            run(&empty(), "=DATE(2020,3,0)"),
            run(&empty(), "=DATE(2020,2,29)")
        );
        assert_eq!(
            run(&empty(), "=DATE(2020,0,1)"),
            run(&empty(), "=DATE(2019,12,1)")
        );
    }

    #[test]
    fn weekday_numbering_follows_the_type_argument() {
        // 2020-01-01 (serial 43831) was a Wednesday.
        assert_eq!(run(&empty(), "=WEEKDAY(43831)"), n(4.0)); // Sunday = 1
        assert_eq!(run(&empty(), "=WEEKDAY(43831,2)"), n(3.0)); // Monday = 1
        assert_eq!(run(&empty(), "=WEEKDAY(43831,3)"), n(2.0)); // Monday = 0
        assert_eq!(
            run(&empty(), "=WEEKDAY(43831,9)"),
            CellValue::Error(CellError::Num)
        );
    }

    #[test]
    fn edate_clamps_and_eomonth_lands_on_the_last_day() {
        // 31 January plus one month is 29 February in a leap year.
        assert_eq!(
            run(&empty(), "=EDATE(DATE(2020,1,31),1)"),
            run(&empty(), "=DATE(2020,2,29)")
        );
        assert_eq!(
            run(&empty(), "=EOMONTH(DATE(2020,2,1),0)"),
            run(&empty(), "=DATE(2020,2,29)")
        );
        assert_eq!(
            run(&empty(), "=EOMONTH(DATE(2020,12,15),1)"),
            run(&empty(), "=DATE(2021,1,31)")
        );
        assert_eq!(
            run(&empty(), "=EDATE(DATE(2020,3,15),-3)"),
            run(&empty(), "=DATE(2019,12,15)")
        );
    }

    #[test]
    fn times_are_fractions_of_a_day() {
        approx(run(&empty(), "=TIME(12,0,0)"), 0.5);
        approx(run(&empty(), "=TIME(6,30,0)"), 6.5 / 24.0);
        assert_eq!(run(&empty(), "=HOUR(TIME(13,45,30))"), n(13.0));
        assert_eq!(run(&empty(), "=MINUTE(TIME(13,45,30))"), n(45.0));
        assert_eq!(run(&empty(), "=SECOND(TIME(13,45,30))"), n(30.0));
        // 25:00 wraps to 01:00, as Excel does.
        approx(run(&empty(), "=TIME(25,0,0)"), 1.0 / 24.0);
    }

    #[test]
    fn today_and_now_sit_in_a_plausible_range() {
        // Not pinned to a date — this only has to catch an epoch that is out
        // by decades, which is the mistake worth catching.
        let today = match run(&empty(), "=TODAY()") {
            CellValue::DateTime(v) => v,
            other => panic!("expected a date, got {other:?}"),
        };
        assert!(
            (45_000.0..60_000.0).contains(&today),
            "TODAY() gave {today}, which is not this century"
        );
        assert_eq!(today.fract(), 0.0, "TODAY() must be a whole day");

        let now = match run(&empty(), "=NOW()") {
            CellValue::DateTime(v) => v,
            other => panic!("expected a date, got {other:?}"),
        };
        assert!((now - today).abs() < 1.5, "NOW() and TODAY() must agree");
    }

    #[test]
    fn the_bounds_helper_reads_both_a_cell_and_a_range() {
        let r = RefAddr {
            row: 2,
            col: 3,
            abs_row: false,
            abs_col: false,
        };
        assert_eq!(range_bounds(&Expr::Ref(r)), Some((2, 3, 2, 3)));
        let b = RefAddr {
            row: 5,
            col: 7,
            abs_row: false,
            abs_col: false,
        };
        assert_eq!(range_bounds(&Expr::Range(r, b)), Some((2, 3, 5, 7)));
        assert_eq!(range_bounds(&Expr::Literal(n(1.0))), None);
    }
}

/// Every function name the application's Insert Function browser offers.
///
/// This is the contract between the core and
/// `apps/client/lib/features/editor/sheet/sheet_functions.dart`. Listing a
/// function in the browser that the evaluator does not know would hand the
/// user a `#NAME?` and teach them the browser lies, so the test below refuses
/// to let that happen.
#[cfg(test)]
pub(crate) const CATALOGUE: &[&str] = &[
    // Math
    "SUM",
    "PRODUCT",
    "ABS",
    "SIGN",
    "SQRT",
    "POWER",
    "MOD",
    "QUOTIENT",
    "INT",
    "TRUNC",
    "ROUND",
    "ROUNDUP",
    "ROUNDDOWN",
    "MROUND",
    "CEILING",
    "FLOOR",
    "EVEN",
    "ODD",
    "EXP",
    "LN",
    "LOG",
    "LOG10",
    "PI",
    "SIN",
    "COS",
    "TAN",
    "ASIN",
    "ACOS",
    "ATAN",
    "ATAN2",
    "SINH",
    "COSH",
    "TANH",
    "DEGREES",
    "RADIANS",
    "FACT",
    "COMBIN",
    "GCD",
    "LCM",
    "SUMSQ",
    "SUMPRODUCT",
    "SUMIF",
    "SUMIFS",
    // Statistical
    "AVERAGE",
    "MEDIAN",
    "MODE",
    "MIN",
    "MAX",
    "COUNT",
    "COUNTA",
    "COUNTBLANK",
    "COUNTIF",
    "COUNTIFS",
    "AVERAGEIF",
    "AVERAGEIFS",
    "MAXIFS",
    "MINIFS",
    "STDEV",
    "STDEVP",
    "VAR",
    "VARP",
    "LARGE",
    "SMALL",
    "RANK",
    "PERCENTILE",
    "QUARTILE",
    "GEOMEAN",
    "AVEDEV",
    // Text
    "CONCAT",
    "CONCATENATE",
    "TEXTJOIN",
    "LEFT",
    "RIGHT",
    "MID",
    "LEN",
    "TRIM",
    "CLEAN",
    "UPPER",
    "LOWER",
    "PROPER",
    "FIND",
    "SEARCH",
    "SUBSTITUTE",
    "REPLACE",
    "REPT",
    "EXACT",
    "TEXT",
    "VALUE",
    "CHAR",
    "CODE",
    "UNICHAR",
    "UNICODE",
    "T",
    // Logical
    "IF",
    "IFS",
    "SWITCH",
    "IFERROR",
    "IFNA",
    "AND",
    "OR",
    "XOR",
    "NOT",
    "TRUE",
    "FALSE",
    "NA",
    "ISBLANK",
    "ISNUMBER",
    "ISTEXT",
    "ISLOGICAL",
    "ISERROR",
    "ISNA",
    "ISEVEN",
    "ISODD",
    // Lookup
    "VLOOKUP",
    "HLOOKUP",
    "XLOOKUP",
    "INDEX",
    "MATCH",
    "CHOOSE",
    "ROW",
    "COLUMN",
    "ROWS",
    "COLUMNS",
    // Date
    "TODAY",
    "NOW",
    "DATE",
    "YEAR",
    "MONTH",
    "DAY",
    "WEEKDAY",
    "WEEKNUM",
    "DAYS",
    "EDATE",
    "EOMONTH",
    "TIME",
    "HOUR",
    "MINUTE",
    "SECOND",
];

#[cfg(test)]
mod catalogue_tests {
    use super::*;
    use crate::formula::parse;

    struct Empty;
    impl CellSource for Empty {
        fn value_at(&self, _row: u32, _col: u32) -> CellValue {
            CellValue::Empty
        }
    }

    #[test]
    fn every_catalogued_function_is_known_to_the_evaluator() {
        // Called with plausible arguments. What the call *returns* does not
        // matter — a #VALUE! from the wrong argument count is fine. The only
        // failure that counts is #NAME?, which means the browser would be
        // offering something the core cannot evaluate.
        let mut unknown = Vec::new();
        for name in CATALOGUE {
            let src = format!("{name}(A1,A2,A3)");
            let Some(expr) = parse(&src) else {
                unknown.push(format!("{name} (did not parse)"));
                continue;
            };
            if eval(&expr, &Empty) == CellValue::Error(CellError::Name) {
                unknown.push((*name).to_string());
            }
        }
        assert!(
            unknown.is_empty(),
            "the Insert Function browser lists these, but the evaluator does \
             not know them: {unknown:?}"
        );
    }

    #[test]
    fn the_catalogue_has_no_duplicates() {
        let mut seen = std::collections::BTreeSet::new();
        for name in CATALOGUE {
            assert!(seen.insert(*name), "{name} is listed twice");
        }
    }
}
