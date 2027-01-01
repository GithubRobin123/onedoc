// Page layout arithmetic: units, line spacing, page flow and list markers.
//
// All of it is pure given a measuring function, so it is tested without a
// widget tree. The line-spacing case in particular is worth pinning: getting
// it wrong makes the lines of a paragraph overlap each other, which is exactly
// what happened before `displayLineHeight` existed.

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:onedoc_client/bridge/core_types.dart';
import 'package:onedoc_client/features/editor/word/word_layout.dart';

WordBlock block({
  String text = 'paragraph',
  WordParaFormat format = const WordParaFormat(),
  WordBlockKind kind = WordBlockKind.paragraph,
}) =>
    WordBlock(
      kind: kind,
      headingLevel: 0,
      text: text,
      runs: [WordRun(text: text)],
      format: format,
    );

void main() {
  group('metrics', () {
    test('an inch is an inch in every unit', () {
      const m = WordMetrics();
      expect(m.px(kTwipsPerInch), WordMetrics.basePxPerInch);
      expect(m.pt(72), WordMetrics.basePxPerInch);
      expect(m.twips(WordMetrics.basePxPerInch), kTwipsPerInch);
    });

    test('zoom scales everything together', () {
      const m = WordMetrics(zoom: 2.0);
      expect(m.px(kTwipsPerInch), WordMetrics.basePxPerInch * 2);
      expect(m.pt(12), 12 / 72 * WordMetrics.basePxPerInch * 2);
    });

    test('zoom is clamped to something usable', () {
      expect(const WordMetrics().withZoom(99).zoom, 4.0);
      expect(const WordMetrics().withZoom(0).zoom, 0.25);
    });

    test('pixels back to twips round-trips', () {
      const m = WordMetrics(zoom: 1.5);
      expect(m.twips(m.px(720)), 720);
    });
  });

  group('line spacing', () {
    test('single spacing defers to the font metrics', () {
      // Word's "single" is the typeface's own line box. Returning 1.0 here
      // would set the line box to exactly the font size, and the lines of a
      // paragraph would overlap.
      expect(WordStyleSheet.displayLineHeight(1.0), isNull);
      expect(WordStyleSheet.displayLineHeight(0.98), isNull);
      expect(WordStyleSheet.displayLineHeight(0), isNull);
    });

    test('anything else is translated onto the font size', () {
      expect(
        WordStyleSheet.displayLineHeight(2.0),
        2.0 * WordStyleSheet.singleLineHeight,
      );
      expect(
        WordStyleSheet.displayLineHeight(1.5),
        1.5 * WordStyleSheet.singleLineHeight,
      );
    });

    test('a double-spaced line box is taller than a single one', () {
      final double? single = WordStyleSheet.displayLineHeight(1.0);
      final double? doubled = WordStyleSheet.displayLineHeight(2.0);
      expect(single, isNull, reason: 'natural');
      expect(doubled, greaterThan(WordStyleSheet.singleLineHeight));
    });

    test('a tight spacing is honoured rather than snapped to natural', () {
      final tight = WordStyleSheet.displayLineHeight(0.8);
      expect(tight, isNotNull);
      expect(tight, lessThan(WordStyleSheet.singleLineHeight));
    });
  });

  group('page flow', () {
    const metrics = WordMetrics();
    const page = WordPageSetup();

    // A4 with one-inch margins: 9.69in of text height at 96dpi.
    final contentHeight = metrics.px(page.contentHeight);

    test('a short document is one page', () {
      final flow = flowPages(
        blocks: [block(), block()],
        metrics: metrics,
        page: page,
        styles: WordStyleSheet(ThemeData.light()),
        measure: (_, _) => 20,
      );
      expect(flow.pageCount, 1);
      expect(flow.pages.first.blocks, hasLength(2));
      expect(flow.blockPage[1], 0);
    });

    test('blocks overflow onto a second page', () {
      // Two of these fit on a page once the styles' space-after is added; a
      // third cannot.
      final tall = contentHeight / 2 - 40;
      final flow = flowPages(
        blocks: [block(), block(), block()],
        metrics: metrics,
        page: page,
        styles: WordStyleSheet(ThemeData.light()),
        measure: (_, _) => tall,
      );
      expect(flow.pageCount, 2);
      expect(flow.pages[0].blocks, hasLength(2));
      expect(flow.pages[1].blocks, hasLength(1));
      expect(flow.blockPage[2], 1);
    });

    test('a block taller than a page still gets a page of its own', () {
      final flow = flowPages(
        blocks: [block(), block()],
        metrics: metrics,
        page: page,
        styles: WordStyleSheet(ThemeData.light()),
        measure: (_, _) => contentHeight * 2,
      );
      expect(flow.pageCount, 2, reason: 'it overflows rather than looping');
      expect(flow.pages[0].blocks.first.index, 0);
    });

    test('an empty document still has one page to draw', () {
      final flow = flowPages(
        blocks: const [],
        metrics: metrics,
        page: page,
        styles: WordStyleSheet(ThemeData.light()),
        measure: (_, _) => 0,
      );
      expect(flow.pageCount, 1);
    });

    test('blocks are placed in order down the page', () {
      final flow = flowPages(
        blocks: [block(), block(), block()],
        metrics: metrics,
        page: page,
        styles: WordStyleSheet(ThemeData.light()),
        measure: (_, _) => 20,
      );
      final tops = flow.pages.first.blocks.map((b) => b.top).toList();
      expect(tops, orderedEquals([...tops]..sort()));
      expect(tops.first, 0, reason: 'the first block starts at the top');
    });
  });

  group('list markers', () {
    test('bullets differ by level', () {
      final blocks = [
        block(format: const WordParaFormat(list: WordListKind.bullet)),
        block(
          format: const WordParaFormat(list: WordListKind.bullet, listLevel: 1),
        ),
      ];
      expect(listMarkerFor(blocks, 0), '•');
      expect(listMarkerFor(blocks, 1), isNot('•'));
    });

    test('numbering counts a run of items and restarts after a break', () {
      final blocks = [
        block(format: const WordParaFormat(list: WordListKind.number)),
        block(format: const WordParaFormat(list: WordListKind.number)),
        block(),
        block(format: const WordParaFormat(list: WordListKind.number)),
      ];
      expect(listMarkerFor(blocks, 0), '1.');
      expect(listMarkerFor(blocks, 1), '2.');
      expect(listMarkerFor(blocks, 3), '1.', reason: 'the run was interrupted');
    });

    test('a plain paragraph has no marker', () {
      expect(listMarkerFor([block()], 0), '');
    });
  });

  group('colours', () {
    test('a hex colour is read', () {
      expect(resolveWordColor('FF0000', highlight: false)?.toARGB32(),
          0xFFFF0000);
      expect(resolveWordColor('#00FF00', highlight: false)?.toARGB32(),
          0xFF00FF00);
    });

    test('an unusable value inherits rather than guessing', () {
      expect(resolveWordColor('', highlight: false), isNull);
      expect(resolveWordColor('nonsense', highlight: false), isNull);
      expect(resolveWordColor('FFF', highlight: false), isNull);
    });

    test('highlights come from the fixed palette', () {
      expect(resolveWordColor('yellow', highlight: true), isNotNull);
      expect(resolveWordColor('FFFF00', highlight: true), isNull,
          reason: 'a highlight is a name, not a hex value');
    });
  });
}
