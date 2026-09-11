//! Developer CLI for exercising the document core against real files.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.1.
//!
//! This is a **test harness, not a product**. It exists so the core can be
//! driven against real-world files long before the UI can run, and so the
//! §15.1 budgets can be measured on actual documents.
//!
//! ```text
//! onedoc <file>           identify one file
//! onedoc scan <dir>       identify every file in a directory (recursive)
//! onedoc selftest         run the built-in signature checks
//! ```

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use doc_io::{sniff_with_hint, Confidence, FileFormat, SNIFF_WINDOW};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let code = match args.first().map(String::as_str) {
        None | Some("-h") | Some("--help") | Some("help") => {
            usage();
            0
        }
        Some("selftest") => selftest(),
        Some("scan") => match args.get(1) {
            Some(dir) => scan_dir(Path::new(dir)),
            None => {
                eprintln!("error: `scan` needs a directory");
                2
            }
        },
        Some(path) => identify_one(Path::new(path)),
    };

    std::process::exit(code);
}

fn usage() {
    println!(
        "\
onedoc — document core test harness

USAGE:
  onedoc <file>          Identify one file
  onedoc scan <dir>      Identify every file under a directory
  onedoc selftest        Run built-in signature checks

Detection is by CONTENT (magic bytes), not by extension. The filename is used
only to break ties content cannot resolve, such as .csv vs .txt.

Only the first {SNIFF_WINDOW} bytes of any file are read — a 200 MB PDF costs the
same as a 2 KB one."
    );
}

/// Read at most the sniff window. Never read a whole document (§15.1).
fn read_head(path: &Path) -> std::io::Result<(Vec<u8>, u64)> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    let mut buf = vec![0u8; SNIFF_WINDOW];
    let n = f.read(&mut buf)?;
    buf.truncate(n);
    Ok((buf, size))
}

fn identify_one(path: &Path) -> i32 {
    if !path.exists() {
        eprintln!("error: no such file: {}", path.display());
        return 1;
    }
    if path.is_dir() {
        eprintln!(
            "error: {} is a directory — use `onedoc scan`",
            path.display()
        );
        return 2;
    }

    let started = Instant::now();
    let (head, size) = match read_head(path) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: cannot read {}: {e}", path.display());
            return 1;
        }
    };

    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let r = sniff_with_hint(&head, &name);
    let elapsed = started.elapsed();

    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_else(|| "(none)".to_string());

    println!("{}", path.display());
    println!("  format       {:?}", r.format);
    println!("  mime         {}", r.format.mime());
    println!(
        "  kind         {:?}   (which viewer would open it)",
        r.format.kind()
    );
    println!("  confidence   {}", describe_confidence(r.confidence));
    println!(
        "  in v1.0      {}",
        if r.format.supported_in_v1() {
            "yes"
        } else {
            "no — v2.0+"
        }
    );
    println!("  size         {}", human(size));
    println!("  read         {} bytes in {:.2?}", head.len(), elapsed);

    // The headline case from the plan: an extension that lies.
    if let Some(warning) = extension_mismatch(&ext, r.format) {
        println!("  ** {warning}");
    }
    0
}

fn describe_confidence(c: Confidence) -> &'static str {
    match c {
        Confidence::Certain => "certain  (unambiguous magic bytes)",
        Confidence::Likely => "likely   (structural probe agreed)",
        Confidence::Guess => "guess    (heuristic or extension)",
    }
}

/// Report when the extension disagrees with the content. This is the whole
/// reason sniffing exists.
fn extension_mismatch(ext: &str, format: FileFormat) -> Option<String> {
    let expected: &[&str] = match format {
        FileFormat::Pdf => &[".pdf"],
        FileFormat::Docx => &[".docx", ".docm"],
        FileFormat::Xlsx => &[".xlsx", ".xlsm", ".xlsb"],
        FileFormat::Pptx => &[".pptx", ".pptm"],
        FileFormat::Doc => &[".doc"],
        FileFormat::Xls => &[".xls"],
        FileFormat::Ppt => &[".ppt"],
        FileFormat::Jpeg => &[".jpg", ".jpeg", ".jfif"],
        FileFormat::Png => &[".png"],
        FileFormat::Gif => &[".gif"],
        FileFormat::Tiff => &[".tif", ".tiff"],
        FileFormat::WebP => &[".webp"],
        FileFormat::Heic => &[".heic", ".heif"],
        FileFormat::Zip => &[".zip"],
        FileFormat::Rtf => &[".rtf"],
        FileFormat::Epub => &[".epub"],
        // Formats where the extension genuinely carries the meaning.
        _ => return None,
    };

    if ext == "(none)" || expected.contains(&ext) {
        None
    } else {
        Some(format!(
            "EXTENSION LIES: named {ext} but the content is {format:?}. \
             Content wins — this is the case that breaks other apps."
        ))
    }
}

fn scan_dir(dir: &Path) -> i32 {
    if !dir.is_dir() {
        eprintln!("error: not a directory: {}", dir.display());
        return 2;
    }

    let mut files = Vec::new();
    collect(dir, &mut files, 0);
    files.sort();

    if files.is_empty() {
        println!("No files found under {}", dir.display());
        return 0;
    }

    println!(
        "{:<42} {:>10}  {:<14} {:<9} V1",
        "FILE", "SIZE", "FORMAT", "CONF"
    );
    println!("{}", "-".repeat(88));

    let started = Instant::now();
    let mut counts: Vec<(FileFormat, usize)> = Vec::new();
    let mut mismatches = Vec::new();
    let mut unreadable = 0usize;

    for path in &files {
        let Ok((head, size)) = read_head(path) else {
            unreadable += 1;
            continue;
        };
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let r = sniff_with_hint(&head, &name);

        let shown = elide(&name, 42);
        println!(
            "{:<42} {:>10}  {:<14} {:<9} {}",
            shown,
            human(size),
            format!("{:?}", r.format),
            format!("{:?}", r.confidence).to_lowercase(),
            if r.format.supported_in_v1() {
                "yes"
            } else {
                "-"
            }
        );

        let ext = path
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
            .unwrap_or_else(|| "(none)".to_string());
        if extension_mismatch(&ext, r.format).is_some() {
            mismatches.push(name);
        }

        match counts.iter_mut().find(|(f, _)| *f == r.format) {
            Some((_, n)) => *n += 1,
            None => counts.push((r.format, 1)),
        }
    }

    let elapsed = started.elapsed();
    counts.sort_by_key(|a| std::cmp::Reverse(a.1));

    println!("\n{}", "-".repeat(88));
    println!("{} files in {:.2?}", files.len(), elapsed);
    if files.len() > 1 {
        println!("average {:.2?} per file", elapsed / files.len() as u32);
    }
    if unreadable > 0 {
        println!("{unreadable} unreadable (permissions or locked)");
    }

    println!("\nBy format:");
    for (f, n) in counts.iter().take(15) {
        let v1 = if f.supported_in_v1() { "v1" } else { "v2+" };
        println!("  {:<16} {:>4}   [{}]", format!("{f:?}"), n, v1);
    }

    if !mismatches.is_empty() {
        println!(
            "\n{} file(s) whose extension disagrees with their content:",
            mismatches.len()
        );
        for m in mismatches.iter().take(10) {
            println!("  {m}");
        }
    }
    0
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            // Skip the usual noise.
            let name = p
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if name.starts_with('.') || name == "node_modules" || name == "target" {
                continue;
            }
            collect(&p, out, depth + 1);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

fn selftest() -> i32 {
    // Each case is (label, bytes, filename hint, expected format).
    let zip = |names: &[&str]| {
        let mut v = b"PK\x03\x04".to_vec();
        v.extend_from_slice(&[0u8; 26]);
        for n in names {
            v.extend_from_slice(n.as_bytes());
            v.extend_from_slice(&[0u8; 4]);
        }
        v
    };

    let cases: Vec<(&str, Vec<u8>, &str, FileFormat)> = vec![
        ("PDF", b"%PDF-1.7\n".to_vec(), "a.pdf", FileFormat::Pdf),
        (
            "PNG",
            b"\x89PNG\r\n\x1a\n".to_vec(),
            "a.png",
            FileFormat::Png,
        ),
        (
            "JPEG",
            vec![0xFF, 0xD8, 0xFF, 0xE0],
            "a.jpg",
            FileFormat::Jpeg,
        ),
        ("RTF", b"{\\rtf1\\ansi".to_vec(), "a.rtf", FileFormat::Rtf),
        (
            "DOCX",
            zip(&["[Content_Types].xml", "word/document.xml"]),
            "a.docx",
            FileFormat::Docx,
        ),
        (
            "XLSX mislabelled .xls",
            zip(&["[Content_Types].xml", "xl/workbook.xml"]),
            "report.xls",
            FileFormat::Xlsx,
        ),
        (
            "CSV via hint",
            b"a,b\n1,2\n".to_vec(),
            "data.csv",
            FileFormat::Csv,
        ),
        ("Empty file", Vec::new(), "empty.txt", FileFormat::PlainText),
    ];

    let mut failed = 0;
    println!("Core self-test — {} cases\n", cases.len());
    for (label, bytes, name, expected) in cases {
        let r = sniff_with_hint(&bytes, name);
        let ok = r.format == expected;
        if !ok {
            failed += 1;
        }
        println!(
            "  [{}] {:<24} -> {:?} ({:?})",
            if ok { "PASS" } else { "FAIL" },
            label,
            r.format,
            r.confidence
        );
    }

    println!();
    if failed == 0 {
        println!("All checks passed.");
        0
    } else {
        println!("{failed} check(s) FAILED.");
        1
    }
}

fn human(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    match bytes {
        b if b >= GB => format!("{:.1} GB", b as f64 / GB as f64),
        b if b >= MB => format!("{:.1} MB", b as f64 / MB as f64),
        b if b >= KB => format!("{:.1} KB", b as f64 / KB as f64),
        b => format!("{b} B"),
    }
}

fn elide(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let keep: String = s.chars().take(max.saturating_sub(3)).collect();
        format!("{keep}...")
    }
}
