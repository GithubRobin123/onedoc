// Turning the document model into something that can be drawn on a page.
//
// Plan reference: MASTER-PLAN.md §12.7 (steps 2-4 are the real layout engine).
//
// ## What this is, and what it is not
//
// This is a *reflowed page view*, not typesetting. It measures each paragraph
// with Flutter's own text layout and flows the results onto pages of the right
// physical size, which is enough to give the reader a page, a margin and a
// ruler that mean something. It is not a layout engine: there is no HarfBuzz
// shaping, no UAX #14 line breaking beyond what Flutter does, no float
// placement, and no footnote-driven repagination. A page break here can land
// in a different place than Word would put it.
//
// Two consequences are deliberate and visible rather than hidden:
//
//   1. A paragraph is never split across a page. One that does not fit in the
//      space left starts the next page, and one taller than a whole page
//      overflows its own. Splitting mid-paragraph needs line-level layout,
//      which is step 2 of the plan.
//   2. The built-in styles below are a *fallback*. When the document has a
//      readable `styles.xml` the core parses it and those definitions win, so
//      a Word document is drawn with its own fonts, sizes and heading colours.
//      A document with no style part — or a style that resolves to a theme
//      colour, which needs `theme1.xml` — falls back to the set defined here.
//
// Both are stated in the UI rather than left for the user to discover.

import 'package:flutter/material.dart';

import '../../../bridge/core_types.dart';

/// Physical units at a given zoom.
///
/// Everything on the page goes through this: 1440 twips and 72 points are both
/// an inch, and an inch is [basePxPerInch] logical pixels before zoom.
@immutable
class WordMetrics {
  const WordMetrics({this.zoom = 1.0});

  /// Logical pixels per inch at 100%. Matches the CSS reference pixel, which
  /// is what makes a 100% page roughly life-size on a typical display.
  static const double basePxPerInch = 96.0;

  final double zoom;

  double get pxPerInch => basePxPerInch * zoom;

  double get pxPerPoint => pxPerInch / 72.0;

  double get pxPerTwip => pxPerInch / kTwipsPerInch;

  /// Twips to logical pixels.
  double px(num twips) => twips * pxPerTwip;

  /// Points to logical pixels.
  double pt(num points) => points * pxPerPoint;

  /// Logical pixels back to twips, for dragging a ruler marker.
  int twips(double px) => (px / pxPerTwip).round();

  WordMetrics withZoom(double z) => WordMetrics(zoom: z.clamp(0.25, 4.0));
}

/// How a paragraph style should look.
@immutable
class WordStyle {
  const WordStyle({
    required this.sizePoints,
    this.bold = false,
    this.italic = false,
    this.color,
    this.fontFamily,
    this.spaceBeforeTwips = 0,
    this.spaceAfterTwips = 160,
    this.lineSpacing = 1.08,
    this.indentLeftTwips = 0,
  });

  final double sizePoints;
  final bool bold;
  final bool italic;
  final Color? color;
  final String? fontFamily;
  final int spaceBeforeTwips;
  final int spaceAfterTwips;

  /// Line spacing as **Word** means it: 1.0 is "single", which is the font's
  /// own line height and *not* one times the font size. Translating that into
  /// Flutter's `TextStyle.height` is what [WordStyleSheet.displayLineHeight]
  /// is for — passing 1.0 straight through makes lines overlap, because a
  /// typeface's ascent plus descent is around 1.2em.
  final double lineSpacing;

  final int indentLeftTwips;
}

/// Style resolution: the document's own definitions where it has them, the
/// built-in set where it does not.
///
/// The built-ins match the `styles.xml` that `doc_word::empty_document`
/// writes, so a document created in this app looks the same here and in Word.
/// For a document that arrived from Word, [document] carries its real style
/// table and that always wins — which matters more than it sounds: in a real
/// 312-paragraph document, one run had direct formatting and everything else
/// came from the style table.
class WordStyleSheet {
  const WordStyleSheet(this.theme, [this.document]);

  final ThemeData theme;

  /// The document's own styles, when it has readable ones.
  final WordStyles? document;

  /// The style ids the gallery should offer: the document's quick styles when
  /// it has any, otherwise the built-in set.
  List<({String id, String label})> get galleryEntries {
    final doc = document;
    if (doc == null || doc.isEmpty) return gallery;

    final quick = doc.styles.where((s) => s.quick).toList();
    final chosen = quick.isEmpty ? doc.styles : quick;
    return [
      for (final s in chosen.take(14))
        (id: s.isDefault ? '' : s.id, label: s.label),
    ];
  }

  /// Point size of a style, after the document's defaults.
  double _sizeOf(WordRunFormat run, double fallback) =>
      run.pointSize ?? fallback;

  static const Color _headingBlue = Color(0xFF2F5496);
  static const Color _headingDark = Color(0xFF1F3763);

  /// Every style the gallery offers, in the order it shows them.
  static const List<({String id, String label})> gallery = [
    (id: '', label: 'Normal'),
    (id: 'NoSpacing', label: 'No Spacing'),
    (id: 'Title', label: 'Title'),
    (id: 'Subtitle', label: 'Subtitle'),
    (id: 'Heading1', label: 'Heading 1'),
    (id: 'Heading2', label: 'Heading 2'),
    (id: 'Heading3', label: 'Heading 3'),
    (id: 'Heading4', label: 'Heading 4'),
    (id: 'Quote', label: 'Quote'),
    (id: 'ListParagraph', label: 'List Paragraph'),
  ];

  static String labelFor(String styleId) {
    for (final s in gallery) {
      if (s.id.toLowerCase() == styleId.toLowerCase()) return s.label;
    }
    return styleId.isEmpty ? 'Normal' : styleId;
  }

  /// The name to show for a style, preferring what the document calls it.
  String labelOf(String styleId) {
    final doc = document;
    if (doc != null && !doc.isEmpty) {
      if (styleId.isEmpty) {
        final def = doc.byId(doc.defaultStyleId);
        if (def != null) return def.label;
      } else {
        final def = doc.byId(styleId);
        if (def != null) return def.label;
      }
    }
    return labelFor(styleId);
  }

  WordStyle resolve(String styleId) {
    final fromDocument = _fromDocument(styleId);
    if (fromDocument != null) return fromDocument;
    return _builtIn(styleId);
  }

  /// A style as the document itself defines it.
  ///
  /// Returns null when the document has no style table, or none by this id, so
  /// the built-in set can answer instead.
  WordStyle? _fromDocument(String styleId) {
    final doc = document;
    if (doc == null || doc.isEmpty) return null;

    final def = styleId.isEmpty
        ? (doc.byId(doc.defaultStyleId) ??
            doc.styles.where((s) => s.isDefault).firstOrNull)
        : doc.byId(styleId);
    if (def == null) return null;

    // Missing values fall back to the document defaults, then to 11pt — the
    // same chain Word walks.
    final defaultSize = _sizeOf(doc.defaultRun, 11);
    final para = def.para;
    return WordStyle(
      sizePoints: _sizeOf(def.run, defaultSize),
      bold: def.run.bold,
      italic: def.run.italic,
      color: resolveWordColor(def.run.color, highlight: false),
      fontFamily: def.run.font.isNotEmpty
          ? def.run.font
          : (doc.defaultRun.font.isNotEmpty ? doc.defaultRun.font : null),
      spaceBeforeTwips:
          para.spaceBefore > 0 ? para.spaceBefore : doc.defaultPara.spaceBefore,
      spaceAfterTwips:
          para.spaceAfter > 0 ? para.spaceAfter : doc.defaultPara.spaceAfter,
      lineSpacing: _lineSpacingOf(
        para.lineSpacing > 0 ? para.lineSpacing : doc.defaultPara.lineSpacing,
      ),
      indentLeftTwips: para.indentLeft,
    );
  }

  /// A style's line spacing as a Word multiple, where 1.0 is single.
  static double _lineSpacingOf(int twips) =>
      twips <= 0 ? 1.08 : (twips / 240.0).clamp(0.5, 5.0);

  WordStyle _builtIn(String styleId) {
    switch (styleId.toLowerCase()) {
      case 'title':
        return const WordStyle(
          sizePoints: 28,
          fontFamily: 'Calibri Light',
          spaceAfterTwips: 80,
          lineSpacing: 1.0,
        );
      case 'subtitle':
        return WordStyle(
          sizePoints: 14,
          color: theme.colorScheme.onSurfaceVariant,
          spaceAfterTwips: 160,
        );
      case 'heading1':
        return const WordStyle(
          sizePoints: 16,
          bold: true,
          color: _headingBlue,
          spaceBeforeTwips: 240,
          spaceAfterTwips: 80,
        );
      case 'heading2':
        return const WordStyle(
          sizePoints: 13,
          bold: true,
          color: _headingBlue,
          spaceBeforeTwips: 160,
          spaceAfterTwips: 80,
        );
      case 'heading3':
        return const WordStyle(
          sizePoints: 12,
          bold: true,
          color: _headingDark,
          spaceBeforeTwips: 160,
          spaceAfterTwips: 80,
        );
      case 'heading4':
      case 'heading5':
      case 'heading6':
        return const WordStyle(
          sizePoints: 11,
          bold: true,
          italic: true,
          color: _headingBlue,
          spaceBeforeTwips: 160,
          spaceAfterTwips: 80,
        );
      case 'quote':
        return WordStyle(
          sizePoints: 11,
          italic: true,
          color: theme.colorScheme.onSurfaceVariant,
          indentLeftTwips: 720,
        );
      case 'nospacing':
        return const WordStyle(sizePoints: 11, spaceAfterTwips: 0, lineSpacing: 1.0);
      case 'listparagraph':
        return const WordStyle(sizePoints: 11, spaceAfterTwips: 0);
      default:
        return const WordStyle(sizePoints: 11);
    }
  }

  /// The style a block's runs sit on, before their own formatting.
  ///
  /// A heading whose style id is missing still gets heading treatment from its
  /// level, because [WordBlockKind.heading] is what the core inferred and the
  /// reader should see the same structure the navigation pane does.
  WordStyle resolveBlock(WordBlock block) {
    if (block.format.styleId.isNotEmpty) return resolve(block.format.styleId);
    if (block.kind == WordBlockKind.heading) {
      return resolve('Heading${block.headingLevel.clamp(1, 4)}');
    }
    if (block.kind == WordBlockKind.listItem) return resolve('ListParagraph');
    return resolve('');
  }

  /// The base text style for a block at a given zoom.
  TextStyle baseTextStyle(WordBlock block, WordMetrics metrics) {
    final style = resolveBlock(block);
    return TextStyle(
      fontSize: metrics.pt(style.sizePoints),
      fontWeight: style.bold ? FontWeight.w700 : FontWeight.w400,
      fontStyle: style.italic ? FontStyle.italic : FontStyle.normal,
      color: style.color ?? theme.colorScheme.onSurface,
      fontFamily: style.fontFamily ?? 'Calibri',
      fontFamilyFallback: const ['Carlito', 'Segoe UI', 'Helvetica', 'Arial'],
      height: _lineHeight(block, style),
      letterSpacing: 0,
    );
  }

  /// What "single spacing" is worth as a multiple of the font size.
  ///
  /// Word's single spacing is the typeface's own line box — ascent plus
  /// descent plus its built-in leading — which for the faces documents
  /// actually use lands near 1.2em. Flutter's `TextStyle.height` is a multiple
  /// of the font size instead, so the two units have to be translated.
  static const double singleLineHeight = 1.2;

  /// Word line spacing translated into a Flutter `height`, or null to let the
  /// font's own metrics decide — which is what single spacing means.
  static double? displayLineHeight(double wordMultiple) {
    if (wordMultiple <= 0) return null;
    if ((wordMultiple - 1.0).abs() < 0.05) return null;
    return (wordMultiple * singleLineHeight).clamp(0.8, 5.0);
  }

  static double? _lineHeight(WordBlock block, WordStyle style) {
    // The paragraph's own spacing wins over its style's; 240 twips is single.
    final explicit = block.format.lineSpacing;
    final multiple = explicit > 0 ? explicit / 240.0 : style.lineSpacing;
    return displayLineHeight(multiple);
  }

  /// Space above and below a paragraph, in twips.
  (int, int) spacingOf(WordBlock block) {
    final style = resolveBlock(block);
    final before =
        block.format.spaceBefore > 0 ? block.format.spaceBefore : style.spaceBeforeTwips;
    final after =
        block.format.spaceAfter > 0 ? block.format.spaceAfter : style.spaceAfterTwips;
    return (before, after);
  }

  /// Left indent in twips, including what the style contributes and the extra
  /// step each list level adds.
  int indentOf(WordBlock block) {
    final style = resolveBlock(block);
    final own = block.format.indentLeft;
    final base = own > 0 ? own : style.indentLeftTwips;
    final listStep = block.format.list == WordListKind.none
        ? 0
        : 360 * (block.format.listLevel + 1);
    return base + listStep + 360 * block.tableDepth;
  }
}

/// Map a Word colour onto a [Color].
///
/// Word writes character colours as `RRGGBB` and highlights as names from a
/// fixed palette. Anything unrecognised returns null, which means "inherit" —
/// guessing a colour would be worse than leaving the text alone.
Color? resolveWordColor(String value, {required bool highlight}) {
  if (value.isEmpty) return null;
  if (highlight) return _highlightPalette[value.toLowerCase()];

  final hex = value.replaceAll('#', '').trim();
  if (hex.length != 6) return null;
  final v = int.tryParse(hex, radix: 16);
  return v == null ? null : Color(0xFF000000 | v);
}

/// Word's highlight palette. These are the only values `<w:highlight>` takes,
/// so a map is the whole story.
const Map<String, Color> _highlightPalette = {
  'yellow': Color(0xFFFFFF00),
  'green': Color(0xFF00FF00),
  'cyan': Color(0xFF00FFFF),
  'magenta': Color(0xFFFF00FF),
  'blue': Color(0xFF0000FF),
  'red': Color(0xFFFF0000),
  'darkblue': Color(0xFF000080),
  'darkcyan': Color(0xFF008080),
  'darkgreen': Color(0xFF008000),
  'darkmagenta': Color(0xFF800080),
  'darkred': Color(0xFF800000),
  'darkyellow': Color(0xFF808000),
  'darkgray': Color(0xFF808080),
  'lightgray': Color(0xFFC0C0C0),
  'black': Color(0xFF000000),
  'white': Color(0xFFFFFFFF),
};

/// The highlight colours the toolbar offers, in Word's own order.
const List<({String name, Color color, String label})> kHighlightChoices = [
  (name: 'yellow', color: Color(0xFFFFFF00), label: 'Yellow'),
  (name: 'green', color: Color(0xFF00FF00), label: 'Bright green'),
  (name: 'cyan', color: Color(0xFF00FFFF), label: 'Turquoise'),
  (name: 'magenta', color: Color(0xFFFF00FF), label: 'Pink'),
  (name: 'blue', color: Color(0xFF0000FF), label: 'Blue'),
  (name: 'red', color: Color(0xFFFF0000), label: 'Red'),
  (name: 'darkyellow', color: Color(0xFF808000), label: 'Dark yellow'),
  (name: 'lightgray', color: Color(0xFFC0C0C0), label: 'Grey 25%'),
];

/// The text colours the toolbar offers, as `RRGGBB`.
const List<({String hex, String label})> kTextColourChoices = [
  (hex: '', label: 'Automatic'),
  (hex: '000000', label: 'Black'),
  (hex: '404040', label: 'Grey'),
  (hex: 'C00000', label: 'Dark red'),
  (hex: 'FF0000', label: 'Red'),
  (hex: 'ED7D31', label: 'Orange'),
  (hex: 'FFC000', label: 'Gold'),
  (hex: '70AD47', label: 'Green'),
  (hex: '2F5496', label: 'Dark blue'),
  (hex: '4472C4', label: 'Blue'),
  (hex: '7030A0', label: 'Purple'),
  (hex: 'FFFFFF', label: 'White'),
];

/// Font sizes the size box offers, in points.
const List<double> kFontSizes = [
  8, 9, 10, 10.5, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 36, 48, 72,
];

/// Typefaces the font box offers.
///
/// Kept to faces that ship with Windows, macOS and Android, because a name the
/// platform cannot resolve silently falls back and the user sees no change.
const List<String> kFontFamilies = [
  'Calibri',
  'Arial',
  'Helvetica',
  'Times New Roman',
  'Georgia',
  'Garamond',
  'Cambria',
  'Verdana',
  'Tahoma',
  'Trebuchet MS',
  'Courier New',
  'Consolas',
  'Comic Sans MS',
];

/// One paragraph placed on a page.
@immutable
class PlacedBlock {
  const PlacedBlock({
    required this.index,
    required this.top,
    required this.height,
  });

  /// Index into the document's block list.
  final int index;

  /// Offset from the top of the page's content box, in logical pixels.
  final double top;
  final double height;
}

/// One laid-out page.
@immutable
class LaidOutPage {
  const LaidOutPage({required this.blocks});

  final List<PlacedBlock> blocks;
}

/// The whole document, flowed onto pages.
@immutable
class PageFlow {
  const PageFlow({required this.pages, required this.blockPage});

  final List<LaidOutPage> pages;

  /// Which page each block landed on, so the navigation pane and "page N of M"
  /// can answer without searching.
  final Map<int, int> blockPage;

  int get pageCount => pages.isEmpty ? 1 : pages.length;
}

/// Measure every block and flow them onto pages.
///
/// [measure] returns the drawn height of one block at the given width; the
/// caller supplies it so this function stays free of Flutter's text engine and
/// can be tested with a stub.
PageFlow flowPages({
  required List<WordBlock> blocks,
  required WordMetrics metrics,
  required WordPageSetup page,
  required WordStyleSheet styles,
  required double Function(int index, double width) measure,
}) {
  final contentWidth = metrics.px(page.contentWidth);
  final contentHeight = metrics.px(page.contentHeight);

  final pages = <LaidOutPage>[];
  final blockPage = <int, int>{};
  var current = <PlacedBlock>[];
  var y = 0.0;

  void closePage() {
    pages.add(LaidOutPage(blocks: current));
    current = <PlacedBlock>[];
    y = 0.0;
  }

  for (var i = 0; i < blocks.length; i++) {
    final block = blocks[i];
    final (before, after) = styles.spacingOf(block);
    final indent = styles.indentOf(block);
    final available =
        (contentWidth - metrics.px(indent + block.format.indentRight))
            .clamp(metrics.px(720), contentWidth);

    // Space before is suppressed at the top of a page, as Word does.
    final spaceBefore = current.isEmpty ? 0.0 : metrics.px(before);
    final body = measure(i, available);

    // A paragraph that does not fit starts the next page — unless the page is
    // already empty, in which case it has to overflow rather than loop forever.
    if (current.isNotEmpty && y + spaceBefore + body > contentHeight) {
      closePage();
    }

    final top = y + (current.isEmpty ? 0.0 : spaceBefore);
    current.add(PlacedBlock(index: i, top: top, height: body));
    blockPage[i] = pages.length;
    y = top + body + metrics.px(after);
  }

  if (current.isNotEmpty || pages.isEmpty) closePage();
  return PageFlow(pages: pages, blockPage: blockPage);
}

/// The bullet or number shown before a list item.
///
/// Numbering restarts whenever a run of list items is interrupted, which is
/// what Word does for a plain numbered list.
String listMarkerFor(List<WordBlock> blocks, int index) {
  final block = blocks[index];
  if (block.format.list == WordListKind.none) return '';
  if (block.format.list == WordListKind.bullet) {
    const glyphs = ['•', '◦', '▪'];
    return glyphs[block.format.listLevel % glyphs.length];
  }

  var n = 1;
  for (var i = index - 1; i >= 0; i--) {
    final b = blocks[i];
    if (b.format.list != WordListKind.number ||
        b.format.listLevel != block.format.listLevel) {
      break;
    }
    n++;
  }
  return '$n.';
}
