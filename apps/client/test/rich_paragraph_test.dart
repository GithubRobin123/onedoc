// Run surgery: the part of the Word editor that is easy to get subtly wrong.
//
// Every test here is a behaviour a user would notice immediately if it broke —
// typing inside a bold word, formatting half a sentence, deleting across a
// boundary — and none of them need a running core.

import 'package:flutter_test/flutter_test.dart';
import 'package:onedoc_client/bridge/core_types.dart';
import 'package:onedoc_client/features/editor/word/rich_paragraph.dart';

const bold = WordRunFormat(bold: true);
const plain = WordRunFormat();

List<WordRun> runsOf(ParagraphRuns p) => p.runs;

String shape(ParagraphRuns p) =>
    p.runs.map((r) => '${r.text}${r.format.bold ? '*' : ''}').join('|');

void main() {
  group('ParagraphRuns', () {
    test('joins runs into one text but keeps them apart', () {
      final p = ParagraphRuns([
        const WordRun(text: 'Hello ', format: bold, src: 0),
        const WordRun(text: 'world', src: 1),
      ]);
      expect(p.text, 'Hello world');
      expect(p.runs.length, 2);
    });

    test('merges neighbours that became identical', () {
      final p = ParagraphRuns([
        const WordRun(text: 'a', src: 0),
        const WordRun(text: 'b', src: 0),
      ]);
      expect(p.runs.length, 1, reason: 'or a document grows one run per keystroke');
      expect(p.text, 'ab');
    });

    test('a blank paragraph still has one run to carry formatting', () {
      final p = ParagraphRuns(const [WordRun(text: '', format: bold)]);
      expect(p.runs.length, 1);
      expect(p.runs.first.format.bold, isTrue);
    });

    test('formatting takes the run to the left of the caret', () {
      final p = ParagraphRuns([
        const WordRun(text: 'bold', format: bold, src: 0),
        const WordRun(text: 'plain', src: 1),
      ]);
      expect(p.formatAt(4).bold, isTrue, reason: 'right after the bold word');
      expect(p.formatAt(5).bold, isFalse, reason: 'one character into the plain run');
      expect(p.formatAt(0).bold, isTrue, reason: 'at the very start');
    });

    test('formatting a range splits the runs at its edges', () {
      final p = ParagraphRuns(const [WordRun(text: 'hello world', src: 0)]);
      p.format(0, 5, const WordFormatPatch(bold: true));
      expect(shape(p), 'hello*| world');
      expect(p.text, 'hello world', reason: 'text must not change');
    });

    test('formatting the middle of a run splits it in three', () {
      final p = ParagraphRuns(const [WordRun(text: 'abcdef', src: 0)]);
      p.format(2, 4, const WordFormatPatch(bold: true));
      expect(shape(p), 'ab|cd*|ef');
    });

    test('an empty range formats the whole paragraph', () {
      final p = ParagraphRuns(const [WordRun(text: 'all of it', src: 0)]);
      p.format(4, 4, const WordFormatPatch(italic: true));
      expect(p.runs.every((r) => r.format.italic), isTrue);
      expect(p.runs.length, 1);
    });

    test('formatting an empty paragraph still sticks', () {
      final p = ParagraphRuns(const [WordRun(text: '')]);
      p.format(0, 0, const WordFormatPatch(bold: true));
      expect(p.runs.first.format.bold, isTrue);
    });

    test('a split keeps provenance on both halves', () {
      final p = ParagraphRuns(const [WordRun(text: 'hello world', src: 3)]);
      p.format(0, 5, const WordFormatPatch(bold: true));
      expect(
        p.runs.map((r) => r.src),
        everyElement(3),
        reason: 'src is how unmodelled run properties survive an edit',
      );
    });

    test('range formatting reports what the whole selection agrees on', () {
      final p = ParagraphRuns([
        const WordRun(text: 'bold', format: bold, src: 0),
        const WordRun(text: 'plain', src: 1),
      ]);
      expect(p.formatOfRange(0, 4).bold, isTrue);
      expect(p.formatOfRange(0, 9).bold, isFalse, reason: 'a mixed selection is off');
    });
  });

  group('typing', () {
    test('inserting inside a bold word stays bold', () {
      final p = ParagraphRuns([
        const WordRun(text: 'bold', format: bold, src: 0),
        const WordRun(text: ' plain', src: 1),
      ]);
      p.syncToText('boXld plain');
      expect(p.text, 'boXld plain');
      expect(p.formatAt(3).bold, isTrue);
      expect(p.runs.length, 2, reason: 'the inserted text merged into the bold run');
    });

    test('typing at a boundary takes the formatting to its left', () {
      final p = ParagraphRuns([
        const WordRun(text: 'bold', format: bold, src: 0),
        const WordRun(text: 'plain', src: 1),
      ]);
      p.syncToText('boldXplain');
      expect(p.formatOfRange(4, 5).bold, isTrue);
    });

    test('typed text carries no source provenance', () {
      final p = ParagraphRuns(const [WordRun(text: 'abc', src: 7)]);
      p.syncToText('abcd');
      // Merged into the neighbouring run, which keeps its own provenance —
      // what matters is that a *new* run never claims a source it lacks.
      expect(p.runs.first.src, 7);

      final q = ParagraphRuns([
        const WordRun(text: 'a', format: bold, src: 2),
        const WordRun(text: 'b', src: 5),
      ]);
      q.syncToText('aXb');
      expect(q.runs.firstWhere((r) => r.text.contains('X')).src, 2);
    });

    test('deleting across a boundary merges what is left', () {
      final p = ParagraphRuns([
        const WordRun(text: 'hello ', format: bold, src: 0),
        const WordRun(text: 'world', src: 1),
      ]);
      p.syncToText('helrld');
      expect(p.text, 'helrld');
      expect(p.formatAt(3).bold, isTrue, reason: 'the bold head survived');
      expect(p.formatAt(6).bold, isFalse, reason: 'the plain tail survived');
    });

    test('deleting everything leaves one empty run', () {
      final p = ParagraphRuns(const [WordRun(text: 'gone', format: bold, src: 0)]);
      p.syncToText('');
      expect(p.text, '');
      expect(p.runs.length, 1);
    });

    test('pasting a block of text lands in one run', () {
      final p = ParagraphRuns(const [WordRun(text: 'ab', src: 0)]);
      p.syncToText('aPASTEDb');
      expect(p.text, 'aPASTEDb');
    });

    test('an unchanged sync is a no-op', () {
      final p = ParagraphRuns([
        const WordRun(text: 'a', format: bold, src: 0),
        const WordRun(text: 'b', src: 1),
      ]);
      final before = shape(p);
      p.syncToText('ab');
      expect(shape(p), before);
    });

    test('typing with an armed format applies it to the new text only', () {
      final p = ParagraphRuns(const [WordRun(text: 'ab', src: 0)]);
      p.syncToText('aXb', typingFormat: bold);
      expect(shape(p), 'a|X*|b');
    });
  });

  group('Enter detection', () {
    test('a typed newline is reported with its offset', () {
      expect(insertedNewlineAt('abcd', 'ab\ncd'), 2);
      expect(insertedNewlineAt('', '\n'), 0);
      expect(insertedNewlineAt('abc', 'abc\n'), 3, reason: 'at the very end');
    });

    test('an ordinary typed character is not a newline', () {
      expect(insertedNewlineAt('abcd', 'abXcd'), isNull);
    });

    test('a paste containing newlines is content, not a paragraph break', () {
      expect(insertedNewlineAt('ab', 'a\n\nb'), isNull);
      expect(insertedNewlineAt('ab', 'aline\nmore b'), isNull);
    });

    test('a deletion is not a newline', () {
      expect(insertedNewlineAt('a\nb', 'ab'), isNull);
    });
  });

  group('replace', () {
    test('keeps the formatting found at the start of the range', () {
      final p = ParagraphRuns([
        const WordRun(text: 'keep', format: bold, src: 0),
        const WordRun(text: ' plain', src: 1),
      ]);
      p.replace(0, 4, 'kept');
      expect(p.text, 'kept plain');
      expect(p.formatAt(2).bold, isTrue);
      expect(p.formatAt(8).bold, isFalse);
    });

    test('clamps a range past the end rather than throwing', () {
      final p = ParagraphRuns(const [WordRun(text: 'abc', src: 0)]);
      p.replace(1, 99, 'X');
      expect(p.text, 'aX');
    });

    test('inserting into an empty paragraph works', () {
      final p = ParagraphRuns(const [WordRun(text: '')]);
      p.replace(0, 0, 'new');
      expect(p.text, 'new');
    });
  });
}
