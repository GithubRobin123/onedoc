// The Word bridge against the real core.
//
// The Rust side pins its own wire format in `core/ffi/src/word.rs`, and the
// Dart side decodes it in `bridge/core_native.dart`. Both being individually
// correct is not the same as agreeing, and a disagreement would surface as a
// garbled document at runtime rather than as a failing build — so this test
// drives the actual DLL and reads back what it wrote.
//
// It skips when the native core is not loadable, because `flutter test` has to
// keep working on a machine that has not built the Rust side yet. Set
// `ONEDOC_TEST_DOCX` to exercise it against a real Word document as well as
// against one this test creates.

import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:onedoc_client/bridge/core.dart';
import 'package:onedoc_client/bridge/core_types.dart';

/// The core, or null when the library is not where the loader can find it.
///
/// `core_native.dart` opens the library by bare name, which the OS resolves
/// against the process's working directory among other places. The test runner
/// starts in the package root, not beside the built library, so this walks the
/// places a build puts it — and gives up quietly rather than failing a suite on
/// a machine where the Rust side has not been built.
OneDocCore? tryOpenCore() {
  final started = Directory.current;
  // Absolute up front: each attempt changes the working directory, so a
  // relative candidate would be resolved against the previous attempt's
  // directory rather than against the package root.
  final candidates = [
    for (final dir in const [
      // The Rust build output first: it is the freshest, and Windows caches
      // a DLL by name, so a stale copy loaded first would win for the rest of
      // the process.
      '../../target/release',
      '../../target/debug',
      'build/windows/x64/runner/Debug',
      'build/windows/x64/runner/Release',
    ])
      Directory('${started.path}${Platform.pathSeparator}$dir'),
  ];

  try {
    for (final dir in candidates) {
      if (!dir.existsSync()) continue;
      try {
        Directory.current = dir;
        // Loading is what needs the directory; once the library is open the
        // handle stands on its own.
        return OneDocCore.open();
      } catch (_) {
        // A build output can be stale — missing a symbol another part of the
        // bridge now expects — so keep looking rather than giving up here.
      }
    }
    return null;
  } finally {
    Directory.current = started;
  }
}

void main() {
  final core = tryOpenCore();

  group('Word bridge', skip: core == null ? 'native core not loadable' : null, () {
    late Directory temp;

    setUp(() => temp = Directory.systemTemp.createTempSync('onedoc_word_test'));
    tearDown(() => temp.deleteSync(recursive: true));

    String pathIn(String name) => '${temp.path}${Platform.pathSeparator}$name';

    WordDoc newDocument({String first = 'Hello world'}) {
      final path = pathIn('new.docx');
      core!.createDocument(path, firstParagraph: first);
      return WordDoc.open(core, path);
    }

    test('a created document reads back over the wire', () {
      final doc = newDocument();
      addTearDown(doc.close);

      expect(doc.blocks, hasLength(1));
      expect(doc.blocks.first.text, 'Hello world');
      expect(doc.blocks.first.runs, isNotEmpty);
      expect(doc.status.words, 2);
      expect(doc.status.page.width, 11906, reason: 'A4 in twips');
      expect(doc.status.page.marginLeft, 1440);
      expect(doc.status.dirty, isFalse);
      expect(doc.status.canUndo, isFalse);
    });

    test('the style table crosses the wire', () {
      final doc = newDocument();
      addTearDown(doc.close);

      final styles = doc.styles;
      expect(styles.isEmpty, isFalse, reason: 'a created document has styles');
      expect(styles.defaultStyleId, 'Normal');

      final heading = styles.byId('Heading1');
      expect(heading, isNotNull);
      expect(heading!.run.bold, isTrue);
      expect(heading.run.sizeHalfPoints, 32, reason: '16pt');
      expect(heading.run.color, '2F5496');
      expect(heading.headingLevel, 1);
      expect(heading.label, 'Heading 1');
    });

    test('character formatting round-trips through a save', () {
      final doc = newDocument();
      addTearDown(doc.close);

      // Bold the first word only, exactly as the toolbar does.
      doc.formatRange(0, 0, 5, const WordFormatPatch(bold: true, color: 'C00000'));
      expect(doc.blocks.first.runs, hasLength(2));
      expect(doc.blocks.first.runs[0].text, 'Hello');
      expect(doc.blocks.first.runs[0].format.bold, isTrue);
      expect(doc.blocks.first.runs[0].format.color, 'C00000');
      expect(doc.blocks.first.runs[1].format.bold, isFalse);
      expect(doc.status.dirty, isTrue);

      final out = pathIn('formatted.docx');
      doc.saveAs(out);

      final reopened = WordDoc.open(core!, out);
      addTearDown(reopened.close);
      expect(reopened.blocks.first.text, 'Hello world');
      expect(reopened.blocks.first.runs[0].format.bold, isTrue);
      expect(reopened.blocks.first.runs[0].format.color, 'C00000');
      expect(reopened.blocks.first.runs[1].format.bold, isFalse);
    });

    test('setting runs sends the whole paragraph in one crossing', () {
      final doc = newDocument();
      addTearDown(doc.close);

      doc.setBlockRuns(0, const [
        WordRun(
          text: 'Bold ',
          format: WordRunFormat(bold: true, font: 'Georgia', sizeHalfPoints: 28),
        ),
        WordRun(text: 'and plain'),
      ]);

      expect(doc.blocks.first.text, 'Bold and plain');
      expect(doc.blocks.first.runs[0].format.font, 'Georgia');
      expect(doc.blocks.first.runs[0].format.sizeHalfPoints, 28);
      expect(doc.blocks.first.runs[1].format.bold, isFalse);
    });

    test('paragraph formatting and styles round-trip', () {
      final doc = newDocument();
      addTearDown(doc.close);

      doc.setParagraphFormat(
        0,
        const WordParaFormat(
          styleId: 'Heading2',
          align: WordAlign.center,
          indentLeft: 720,
          indentFirstLine: -360,
          spaceBefore: 240,
          spaceAfter: 120,
          lineSpacing: 360,
        ),
      );

      final out = pathIn('styled.docx');
      doc.saveAs(out);

      final reopened = WordDoc.open(core!, out);
      addTearDown(reopened.close);
      final block = reopened.blocks.first;
      expect(block.kind, WordBlockKind.heading);
      expect(block.headingLevel, 2);
      expect(block.format.styleId, 'Heading2');
      expect(block.format.align, WordAlign.center);
      expect(block.format.indentLeft, 720);
      expect(block.format.indentFirstLine, -360);
      expect(block.format.lineSpacing, 360);
    });

    test('lists round-trip as the kind they were set to', () {
      final doc = newDocument();
      addTearDown(doc.close);

      doc.setParagraphFormat(0, const WordParaFormat(list: WordListKind.number));
      final out = pathIn('list.docx');
      doc.saveAs(out);

      final reopened = WordDoc.open(core!, out);
      addTearDown(reopened.close);
      expect(reopened.blocks.first.format.list, WordListKind.number);
      expect(reopened.blocks.first.kind, WordBlockKind.listItem);
    });

    test('inserting and deleting paragraphs keeps the block list in step', () {
      final doc = newDocument();
      addTearDown(doc.close);

      doc.insertParagraph(1, text: 'Second', styleId: 'Heading1');
      expect(doc.blocks, hasLength(2));
      expect(doc.blocks[1].text, 'Second');
      expect(doc.blocks[1].kind, WordBlockKind.heading);

      doc.deleteBlock(0);
      expect(doc.blocks, hasLength(1));
      expect(doc.blocks.first.text, 'Second');
    });

    test('a picture round-trips byte for byte', () {
      final doc = newDocument();
      addTearDown(doc.close);

      // Not a real PNG: the core embeds bytes, it does not decode them.
      final pixels = Uint8List.fromList(List<int>.generate(64, (i) => i));
      doc.insertImage(1, pixels, 'png', widthEmu: kEmuPerInch, heightEmu: kEmuPerInch ~/ 2);

      expect(doc.blocks, hasLength(2));
      expect(doc.blocks[1].kind, WordBlockKind.image);
      expect(doc.blocks[1].hasImage, isTrue);
      expect(doc.blocks[1].imageWidthEmu, kEmuPerInch);
      expect(doc.imageBytes(1), pixels);
      expect(doc.status.images, 1);

      final out = pathIn('picture.docx');
      doc.saveAs(out);

      final reopened = WordDoc.open(core!, out);
      addTearDown(reopened.close);
      expect(reopened.blocks[1].kind, WordBlockKind.image);
      expect(reopened.imageBytes(1), pixels);
    });

    test('page setup round-trips', () {
      final doc = newDocument();
      addTearDown(doc.close);

      doc.setPageSetup(WordPageSetup.letter.copyWith(marginLeft: 720, marginTop: 1080));
      expect(doc.status.page.width, WordPageSetup.letter.width);

      final out = pathIn('page.docx');
      doc.saveAs(out);

      final reopened = WordDoc.open(core!, out);
      addTearDown(reopened.close);
      expect(reopened.status.page.width, WordPageSetup.letter.width);
      expect(reopened.status.page.marginLeft, 720);
      expect(reopened.status.page.marginTop, 1080);
    });

    test('undo and redo report honestly', () {
      final doc = newDocument();
      addTearDown(doc.close);

      expect(doc.undo(), isFalse, reason: 'nothing to undo yet');
      doc.setBlockText(0, 'Changed');
      expect(doc.status.canUndo, isTrue);

      expect(doc.undo(), isTrue);
      expect(doc.blocks.first.text, 'Hello world');
      expect(doc.redo(), isTrue);
      expect(doc.blocks.first.text, 'Changed');
      expect(doc.redo(), isFalse);
    });

    test('replace all reports what it changed', () {
      final doc = newDocument(first: 'cat and cat and Cat');
      addTearDown(doc.close);

      expect(doc.replaceAll('cat', 'dog', matchCase: true), 2);
      expect(doc.blocks.first.text, 'dog and dog and Cat');
      expect(doc.replaceAll('cat', 'dog'), 1);
      expect(doc.blocks.first.text, 'dog and dog and dog');
      expect(doc.replaceAll('', 'x'), 0, reason: 'an empty needle is a no-op');
    });

    test('a closed document refuses further work instead of crashing', () {
      final doc = newDocument();
      doc.close();
      expect(() => doc.setBlockText(0, 'x'), throwsA(isA<DocOpError>()));
      doc.close(); // idempotent
    });

    test('an out-of-range block is an error, not a crash', () {
      final doc = newDocument();
      addTearDown(doc.close);
      expect(() => doc.setBlockText(99, 'x'), throwsA(isA<DocOpError>()));
      expect(() => doc.deleteBlock(99), throwsA(isA<DocOpError>()));
    });

    test('a real Word document reads with its own styles', () {
      final path = Platform.environment['ONEDOC_TEST_DOCX'];
      if (path == null || !File(path).existsSync()) {
        markTestSkipped('set ONEDOC_TEST_DOCX to a .docx to run this');
        return;
      }

      final doc = WordDoc.open(core!, path);
      addTearDown(doc.close);

      expect(doc.blocks, isNotEmpty);
      expect(doc.status.words, greaterThan(0));
      expect(doc.styles.isEmpty, isFalse, reason: 'Word documents define styles');

      // The point of reading styles.xml: almost nothing in a real document
      // carries direct formatting, so the heading style is where the
      // appearance lives.
      final headings =
          doc.blocks.where((b) => b.kind == WordBlockKind.heading).toList();
      if (headings.isNotEmpty) {
        final style = doc.styles.byId(headings.first.format.styleId);
        expect(style, isNotNull);
        expect(style!.run.sizeHalfPoints, greaterThan(0));
      }
    });
  });
}
