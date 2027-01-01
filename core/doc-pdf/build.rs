// Link against the prebuilt PDFium import library.
//
// PDFium is BSD-3 (Appendix B: permitted). We use the bblanchon/pdfium-binaries
// build, which is the standard prebuilt distribution of Chromium's PDFium.
//
// On Windows the import library is named `pdfium.dll.lib`, so the link name is
// `pdfium.dll` — MSVC appends `.lib` itself.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo_root = manifest
        .parent()
        .and_then(|p| p.parent())
        .expect("core/doc-pdf must live two levels below the repo root");
    let pdfium = repo_root.join("third_party").join("pdfium");

    let (subdir, link_name) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => ("win-x64", "pdfium.dll"),
        ("windows", "aarch64") => ("win-arm64", "pdfium.dll"),
        ("macos", "aarch64") => ("mac-arm64", "pdfium"),
        ("macos", "x86_64") => ("mac-x64", "pdfium"),
        ("linux", "x86_64") => ("linux-x64", "pdfium"),
        ("android", "aarch64") => ("android-arm64", "pdfium"),
        (os, arch) => panic!("no PDFium binaries vendored for {os}/{arch} yet"),
    };

    let lib_dir = pdfium.join(subdir).join("lib");
    if !lib_dir.exists() {
        panic!(
            "PDFium not vendored at {}. Download it from \
             https://github.com/bblanchon/pdfium-binaries/releases and extract \
             into third_party/pdfium/{}/",
            lib_dir.display(),
            subdir
        );
    }

    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    println!("cargo:rustc-link-lib=dylib={link_name}");
    println!("cargo:rerun-if-changed=build.rs");
}
