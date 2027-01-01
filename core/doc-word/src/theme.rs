//! Resolving `word/theme/theme1.xml`: the fonts and colours a style points at.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.7.
//!
//! ## Why a third indirection exists
//!
//! A Word document's appearance is three hops deep. A paragraph names a style;
//! the style names a *theme* font and a *theme* colour; the theme says what
//! those actually are. Skipping the last hop is what makes an imported
//! document render in the wrong typeface with black headings:
//!
//! ```text
//! <w:rFonts w:asciiTheme="minorHAnsi"/>   →  <a:minorFont><a:latin typeface="Aptos"/>
//! <w:color w:themeColor="accent1"/>       →  <a:accent1><a:srgbClr val="156082"/>
//! ```
//!
//! Measured on a real 312-paragraph document: every heading colour and the
//! body font came through this path and nothing else.
//!
//! ## Tint and shade
//!
//! A style may lighten or darken its theme colour — `w:themeShade="BF"` is the
//! classic "darker 25%" heading. Those are applied here, in linear byte space,
//! which is what Word does and is close enough that the result matches on
//! screen.

use std::collections::BTreeMap;

use crate::parse::{attr, element};

/// A document's theme, reduced to what affects text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Theme {
    /// The heading typeface, from `<a:majorFont><a:latin>`.
    pub major_latin: String,
    /// The body typeface, from `<a:minorFont><a:latin>`.
    pub minor_latin: String,
    /// Scheme colours as `RRGGBB`, keyed by scheme name (`accent1`, `dk1`, …).
    colors: BTreeMap<String, String>,
}

impl Theme {
    pub fn is_empty(&self) -> bool {
        self.major_latin.is_empty() && self.minor_latin.is_empty() && self.colors.is_empty()
    }

    /// The typeface a `w:asciiTheme`-style attribute refers to.
    pub fn font(&self, theme_ref: &str) -> Option<&str> {
        let name = if theme_ref.starts_with("major") {
            &self.major_latin
        } else if theme_ref.starts_with("minor") {
            &self.minor_latin
        } else {
            return None;
        };
        (!name.is_empty()).then_some(name.as_str())
    }

    /// The colour a `w:themeColor` refers to, as `RRGGBB`.
    ///
    /// Word's names for the scheme slots differ from the scheme's own, which
    /// is a genuine wart in the format rather than something we invented.
    pub fn color(&self, theme_ref: &str) -> Option<&str> {
        let key = match theme_ref {
            "text1" | "tx1" => "dk1",
            "text2" | "tx2" => "dk2",
            "background1" | "bg1" => "lt1",
            "background2" | "bg2" => "lt2",
            "hyperlink" => "hlink",
            "followedHyperlink" => "folHlink",
            other => other,
        };
        self.colors.get(key).map(String::as_str)
    }

    /// Resolve a theme colour with an optional tint or shade, both hex bytes.
    pub fn resolved_color(
        &self,
        theme_ref: &str,
        tint: Option<&str>,
        shade: Option<&str>,
    ) -> Option<String> {
        let base = self.color(theme_ref)?;
        match (tint, shade) {
            (Some(t), _) => Some(apply_tint(base, parse_byte(t)?)),
            (_, Some(s)) => Some(apply_shade(base, parse_byte(s)?)),
            _ => Some(base.to_string()),
        }
    }
}

fn parse_byte(hex: &str) -> Option<u32> {
    u32::from_str_radix(hex.trim(), 16).ok()
}

/// Lighten towards white, as `w:themeTint` specifies.
///
/// Truncating rather than rounding, which is what Word does — see the test
/// below, which pins a value taken from a real document rather than from the
/// specification's prose.
fn apply_tint(hex: &str, amount: u32) -> String {
    map_channels(hex, |c| {
        let a = amount.min(255) as f32 / 255.0;
        (c as f32 * a + 255.0 * (1.0 - a)) as u32
    })
}

/// Darken by scaling towards black, as `w:themeShade` specifies.
fn apply_shade(hex: &str, amount: u32) -> String {
    map_channels(hex, |c| {
        let a = amount.min(255) as f32 / 255.0;
        (c as f32 * a) as u32
    })
}

fn map_channels(hex: &str, f: impl Fn(u32) -> u32) -> String {
    let clean = hex.trim_start_matches('#');
    if clean.len() != 6 {
        return hex.to_string();
    }
    let channel = |at: usize| u32::from_str_radix(&clean[at..at + 2], 16).unwrap_or(0);
    format!(
        "{:02X}{:02X}{:02X}",
        f(channel(0)).min(255),
        f(channel(2)).min(255),
        f(channel(4)).min(255)
    )
}

/// Parse a theme part.
pub fn parse(xml: &str) -> Theme {
    let mut theme = Theme::default();

    if let Some(scheme) = element(xml, "a:fontScheme") {
        theme.major_latin = latin_of(&scheme, "a:majorFont");
        theme.minor_latin = latin_of(&scheme, "a:minorFont");
    }

    if let Some(scheme) = element(xml, "a:clrScheme") {
        for name in [
            "dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5",
            "accent6", "hlink", "folHlink",
        ] {
            if let Some(color) = color_of(&scheme, name) {
                theme.colors.insert(name.to_string(), color);
            }
        }
    }

    theme
}

fn latin_of(font_scheme: &str, which: &str) -> String {
    element(font_scheme, which)
        .and_then(|f| element(&f, "a:latin"))
        .and_then(|l| attr(&l, "typeface"))
        .unwrap_or_default()
}

/// One slot of the colour scheme, as `RRGGBB`.
///
/// A slot holds either an explicit `<a:srgbClr>` or a `<a:sysClr>` — the
/// latter carries the resolved value in `lastClr`, which is the only value we
/// can honour without asking the operating system what "window text" is today.
fn color_of(scheme: &str, name: &str) -> Option<String> {
    let slot = element(scheme, &format!("a:{name}"))?;
    if let Some(srgb) = element(&slot, "a:srgbClr") {
        if let Some(v) = attr(&srgb, "val") {
            return Some(v.trim_start_matches('#').to_ascii_uppercase());
        }
    }
    if let Some(sys) = element(&slot, "a:sysClr") {
        if let Some(v) = attr(&sys, "lastClr") {
            return Some(v.trim_start_matches('#').to_ascii_uppercase());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <a:themeElements>
    <a:clrScheme name="Office">
      <a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1>
      <a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1>
      <a:dk2><a:srgbClr val="0E2841"/></a:dk2>
      <a:accent1><a:srgbClr val="156082"/></a:accent1>
      <a:hlink><a:srgbClr val="467886"/></a:hlink>
    </a:clrScheme>
    <a:fontScheme name="Office">
      <a:majorFont><a:latin typeface="Aptos Display"/></a:majorFont>
      <a:minorFont><a:latin typeface="Aptos"/></a:minorFont>
    </a:fontScheme>
  </a:themeElements>
</a:theme>"#;

    #[test]
    fn fonts_are_read() {
        let theme = parse(SAMPLE);
        assert_eq!(theme.font("minorHAnsi"), Some("Aptos"));
        assert_eq!(theme.font("majorHAnsi"), Some("Aptos Display"));
        assert_eq!(theme.font("nonsense"), None);
    }

    #[test]
    fn colours_are_read_including_system_ones() {
        let theme = parse(SAMPLE);
        assert_eq!(theme.color("accent1"), Some("156082"));
        assert_eq!(theme.color("text1"), Some("000000"), "dk1 via Word's name");
        assert_eq!(theme.color("background1"), Some("FFFFFF"));
        assert_eq!(theme.color("hyperlink"), Some("467886"));
    }

    #[test]
    fn a_shade_darkens_and_a_tint_lightens() {
        let theme = parse(SAMPLE);
        let base = theme.resolved_color("accent1", None, None).unwrap();
        let darker = theme.resolved_color("accent1", None, Some("BF")).unwrap();
        let lighter = theme.resolved_color("accent1", Some("66"), None).unwrap();
        assert_eq!(base, "156082");
        assert!(darker < base, "a shade is darker: {darker} vs {base}");
        assert!(lighter > base, "a tint is lighter: {lighter} vs {base}");
        // Taken from a real document: Word's Heading 1 in this theme is
        // accent1 at `w:themeShade="BF"`, and Word renders it 0F4761.
        assert_eq!(darker, "0F4761");
    }

    #[test]
    fn an_unknown_colour_resolves_to_nothing_rather_than_black() {
        let theme = parse(SAMPLE);
        assert_eq!(theme.resolved_color("accent6", None, None), None);
    }

    #[test]
    fn an_empty_or_broken_part_is_an_empty_theme() {
        assert!(parse("").is_empty());
        assert!(parse("<a:theme/>").is_empty());
    }
}
