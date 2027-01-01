// The Word editor: a ribbon, a ruler, real pages, and rich editing on them.
//
// Plan reference: MASTER-PLAN.md §12.7 (Word editing), §15.3 (save safety).
//
// ## What this is
//
// A page view with a working ribbon. Text is laid out on pages of the
// document's real size, with its real margins, under a ruler that shows where
// the text starts. Character formatting, paragraph formatting, styles, lists,
// pictures, find-and-replace, undo and page setup all go through the core in
// `core/doc-word`, which owns the document and decides what can be saved.
//
// ## What it is not, stated rather than hidden
//
//  1. **The pagination is approximate.** Pages are the right size and
//     paragraphs flow onto them, but there is no line-level layout engine, so
//     a paragraph is never split across a page break and a break can land
//     somewhere Word would not put it. That engine is steps 2-4 of §12.7.
//  2. **Styles are read, not written.** The document's own `styles.xml` and
//     `theme1.xml` are parsed and used to draw it, so a Word document looks
//     like itself rather than like our defaults — which matters more than it
//     sounds: in a real 312-paragraph document, exactly one run carried direct
//     formatting and everything else came from the style table. Nothing here
//     ever rewrites those parts; they are copied through verbatim on save.
//  3. **Editing a paragraph with a hyperlink, field or tracked change keeps
//     the text and loses that structure.** The core counts those and the save
//     dialog says so before anything is written.
//
// Saving always writes a NEW file. Every part the core does not model —
// styles, headers, footnotes, embedded objects, VBA — is copied through byte
// for byte.

import 'dart:ui' as ui;

import 'package:file_selector/file_selector.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../bridge/core.dart';
import '../../bridge/core_types.dart';
import 'word/rich_paragraph.dart';
import 'word/word_layout.dart';
import 'word/word_ribbon.dart';
import 'word/word_ruler.dart';

class WordEditorPage extends StatefulWidget {
  const WordEditorPage({
    super.key,
    required this.core,
    required this.path,
    required this.fileName,
  });

  final OneDocCore core;
  final String path;
  final String fileName;

  @override
  State<WordEditorPage> createState() => _WordEditorPageState();
}

class _WordEditorPageState extends State<WordEditorPage> implements WordEditorApi {
  WordDoc? _doc;
  String? _error;

  /// The paragraph the caret is in, or null when none is selected.
  int? _active;

  RichParagraphController? _controller;
  final _editFocus = FocusNode();
  final _scroll = ScrollController();
  final _hScroll = ScrollController();

  RibbonTab _tab = RibbonTab.home;
  bool _ribbonCollapsed = false;
  bool _showRuler = true;
  bool _showNavigator = false;
  RulerUnits _units = RulerUnits.inches;

  WordMetrics _metrics = const WordMetrics();

  /// Measured paragraph heights, keyed by what they depend on, so typing one
  /// character re-measures one paragraph rather than three hundred.
  final Map<String, double> _heights = {};

  /// Decoded pictures, keyed by block index.
  final Map<int, Uint8List?> _images = {};

  String _search = '';

  @override
  void initState() {
    super.initState();
    _open();
  }

  @override
  void dispose() {
    _controller?.dispose();
    _editFocus.dispose();
    _scroll.dispose();
    _hScroll.dispose();
    _doc?.close();
    super.dispose();
  }

  void _open() {
    try {
      final doc = WordDoc.open(widget.core, widget.path);
      setState(() {
        _doc = doc;
        _metrics = WordMetrics(zoom: doc.status.page.landscape ? 0.85 : 1.0);
      });
    } on DocOpError catch (e) {
      setState(() => _error = e.message);
    } on CoreUnavailable catch (e) {
      setState(() => _error = e.reason);
    }
  }

  List<WordBlock> get _blocks => _doc?.blocks ?? const [];

  WordStatus get _status => _doc?.status ?? const WordStatus();

  /// Style resolution for this document: its own definitions where it has
  /// them, the built-in set where it does not.
  WordStyleSheet _sheet(ThemeData theme) => WordStyleSheet(theme, _doc?.styles);

  // ---------------------------------------------------------------------------
  // Selection and editing
  // ---------------------------------------------------------------------------

  void _selectBlock(int index, {bool focus = true, int? caret}) {
    if (_active == index) return;
    _commitEdit();

    final doc = _doc;
    if (doc == null || index < 0 || index >= doc.blocks.length) return;

    final theme = Theme.of(context);
    final sheet = _sheet(theme);
    final block = doc.blocks[index];

    _controller?.dispose();
    _controller = RichParagraphController(
      runs: ParagraphRuns.fromBlock(block),
      baseStyle: sheet.baseTextStyle(block, _metrics),
      resolveColor: resolveWordColor,
      pxPerPoint: _metrics.pxPerPoint,
    )..addListener(_onControllerChanged);

    setState(() => _active = index);
    if (!focus) return;

    // Focus, then place the caret: a field that has just taken focus resets
    // its selection, so setting it first would be undone.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      _editFocus.requestFocus();
      final controller = _controller;
      if (controller == null || caret == null) return;
      controller.selection = TextSelection.collapsed(
        offset: caret.clamp(0, controller.text.length),
      );
    });
  }

  /// Select a paragraph and put the caret where the pointer actually landed.
  ///
  /// Without this a click only swapped the paragraph for an editable one and
  /// the caret went to the start, so reaching a word took a second click. The
  /// hit test runs against the same spans the paragraph was drawn with, so the
  /// caret lands on the character under the pointer.
  void _selectBlockAt(int index, Offset local, double textWidth, double markerWidth) {
    final block = _blocks[index];
    if (block.hasImage) {
      _selectBlock(index);
      return;
    }

    final painter = TextPainter(
      text: _spanFor(index),
      textDirection: TextDirection.ltr,
      textAlign: _textAlign(block),
    )..layout(maxWidth: textWidth);

    final position = painter.getPositionForOffset(
      Offset(local.dx - markerWidth, local.dy),
    );
    _selectBlock(index, caret: position.offset);
  }

  /// The controller notifies on selection changes too, and the ribbon's active
  /// states are derived from the selection — so a repaint is exactly right.
  void _onControllerChanged() {
    if (mounted) setState(() {});
  }

  /// Push the edited paragraph back to the core, if it changed.
  void _commitEdit() {
    final doc = _doc;
    final index = _active;
    final controller = _controller;
    if (doc == null || index == null || controller == null) return;
    if (index >= doc.blocks.length) return;

    final before = doc.blocks[index];
    final after = controller.runs.runs;
    if (_runsEqual(before.runs, after)) return;

    try {
      doc.setBlockRuns(index, after);
      _invalidateLayout();
    } on DocOpError catch (e) {
      _say(e.message);
    }
  }

  static bool _runsEqual(List<WordRun> a, List<WordRun> b) {
    // The core normalises runs on the way in, so comparing the *rendered*
    // content is what tells us whether a write is needed.
    if (a.length != b.length) return false;
    for (var i = 0; i < a.length; i++) {
      if (a[i].text != b[i].text || a[i].format != b[i].format) return false;
    }
    return true;
  }

  /// Run a mutation against the core and refresh everything derived from it.
  void _edit(void Function(WordDoc doc) action, {bool commitFirst = true}) {
    final doc = _doc;
    if (doc == null) return;
    if (commitFirst) _commitEdit();
    try {
      action(doc);
      _invalidateLayout();
      _reloadActiveController();
      setState(() {});
    } on DocOpError catch (e) {
      _say(e.message);
    }
  }

  void _invalidateLayout() {
    _heights.clear();
    _images.clear();
  }

  /// Re-seed the editing controller from the core after a structural change.
  void _reloadActiveController() {
    final doc = _doc;
    final index = _active;
    if (doc == null || index == null) return;
    if (index >= doc.blocks.length) {
      _controller?.dispose();
      _controller = null;
      _active = null;
      return;
    }
    final block = doc.blocks[index];
    final sheet = _sheet(Theme.of(context));
    final caret = _controller?.selection.baseOffset ?? 0;

    _controller?.removeListener(_onControllerChanged);
    _controller?.dispose();
    _controller = RichParagraphController(
      runs: ParagraphRuns.fromBlock(block),
      baseStyle: sheet.baseTextStyle(block, _metrics),
      resolveColor: resolveWordColor,
      pxPerPoint: _metrics.pxPerPoint,
    )..addListener(_onControllerChanged);
    _controller!.setTextSilently(block.text, caret.clamp(0, block.text.length));
  }

  /// Enter splits the paragraph at [at], as it does in Word.
  ///
  /// Driven by the text change rather than by a key handler: a key handler on
  /// a multi-line field races with the platform's own newline insertion, and
  /// which one wins differs by platform. Reacting to the newline that actually
  /// arrived cannot race with anything.
  void _splitParagraph(int at) {
    final doc = _doc;
    final index = _active;
    final controller = _controller;
    if (doc == null || index == null || controller == null) return;

    final caret = at.clamp(0, controller.runs.length);
    final head = ParagraphRuns(controller.runs.runs);
    final tail = ParagraphRuns(controller.runs.runs);
    head.replace(caret, controller.runs.length, '');
    tail.replace(0, caret, '');

    final styleId = doc.blocks[index].format.styleId;
    try {
      doc.setBlockRuns(index, head.runs);
      // A heading's next paragraph is body text, which is what `w:next` in a
      // real style sheet says and what a user expects after typing a title.
      final isHeading = doc.blocks[index].kind == WordBlockKind.heading;
      doc.insertParagraph(index + 1, styleId: isHeading ? '' : styleId);
      if (tail.text.isNotEmpty) doc.setBlockRuns(index + 1, tail.runs);
      _invalidateLayout();
      _active = index + 1;
      _reloadActiveController();
      _controller?.setTextSilently(tail.text, 0);
      setState(() {});
    } on DocOpError catch (e) {
      _say(e.message);
    }
  }

  /// Backspace at the very start merges into the paragraph above.
  void _mergeWithPrevious() {
    final doc = _doc;
    final index = _active;
    final controller = _controller;
    if (doc == null || index == null || controller == null || index == 0) return;

    final previous = ParagraphRuns(doc.blocks[index - 1].runs);
    final caret = previous.length;
    final merged = ParagraphRuns([...previous.runs, ...controller.runs.runs]);

    try {
      doc.setBlockRuns(index - 1, merged.runs);
      doc.deleteBlock(index);
      _invalidateLayout();
      _active = index - 1;
      _reloadActiveController();
      _controller?.setTextSilently(merged.text, caret);
      setState(() {});
    } on DocOpError catch (e) {
      _say(e.message);
    }
  }

  // ---------------------------------------------------------------------------
  // WordEditorApi
  // ---------------------------------------------------------------------------

  @override
  WordRunFormat get activeRunFormat =>
      _controller?.activeFormat ??
      (_active != null && _active! < _blocks.length
          ? _blocks[_active!].commonFormat
          : const WordRunFormat());

  @override
  WordParaFormat? get activeParaFormat {
    final index = _active;
    if (index == null || index >= _blocks.length) return null;
    return _blocks[index].format;
  }

  @override
  bool get hasSelection => _controller?.selection.isValid ?? false;

  @override
  bool get canUndo => _status.canUndo;

  @override
  bool get canRedo => _status.canRedo;

  @override
  bool get isDirty => _status.dirty;

  @override
  bool get showRuler => _showRuler;

  @override
  bool get showNavigator => _showNavigator;

  @override
  double get zoom => _metrics.zoom;

  @override
  WordPageSetup get pageSetup => _status.page;

  @override
  RulerUnits get units => _units;

  @override
  WordStyles? get documentStyles => _doc?.styles;

  // --- character formatting ---

  @override
  void applyFormat(WordFormatPatch patch) {
    final controller = _controller;
    final index = _active;
    if (controller == null || index == null) return;

    // While a paragraph is open for editing the controller owns its runs, so
    // the change is applied locally and committed with the rest of the edit.
    // That keeps formatting at keystroke latency and undoable as one step.
    controller.applyToSelection(patch);
    setState(() {});
  }

  @override
  void toggleBold() => applyFormat(WordFormatPatch(bold: !activeRunFormat.bold));

  @override
  void toggleItalic() => applyFormat(WordFormatPatch(italic: !activeRunFormat.italic));

  @override
  void toggleUnderline() =>
      applyFormat(WordFormatPatch(underline: !activeRunFormat.underline));

  @override
  void toggleStrike() => applyFormat(WordFormatPatch(strike: !activeRunFormat.strike));

  @override
  void growFont() => _stepFontSize(1);

  @override
  void shrinkFont() => _stepFontSize(-1);

  /// Step to the next size in the standard list, as Word's grow/shrink does.
  void _stepFontSize(int direction) {
    final index = _active;
    if (index == null) return;
    final current = activeRunFormat.pointSize ??
        _sheet(Theme.of(context)).resolveBlock(_blocks[index]).sizePoints;

    final sizes = [...kFontSizes];
    var at = sizes.indexWhere((s) => s >= current);
    if (at < 0) at = sizes.length - 1;
    if (direction > 0 && sizes[at] <= current) at++;
    if (direction < 0) at--;
    setFontSize(sizes[at.clamp(0, sizes.length - 1)]);
  }

  @override
  void setFontFamily(String family) => applyFormat(WordFormatPatch(font: family));

  @override
  void setFontSize(double points) =>
      applyFormat(WordFormatPatch(sizeHalfPoints: (points * 2).round()));

  @override
  void setTextColour(String hex) => applyFormat(WordFormatPatch(color: hex));

  @override
  void setHighlight(String name) => applyFormat(WordFormatPatch(highlight: name));

  @override
  void setVertAlign(WordVertAlign vert) => applyFormat(WordFormatPatch(vert: vert));

  @override
  void clearFormatting() => applyFormat(const WordFormatPatch(
        bold: false,
        italic: false,
        underline: false,
        strike: false,
        vert: WordVertAlign.baseline,
        font: '',
        sizeHalfPoints: 0,
        color: '',
        highlight: '',
      ));

  // --- paragraph formatting ---

  void _withParagraph(WordParaFormat Function(WordParaFormat current) change) {
    final index = _active;
    final current = activeParaFormat;
    if (index == null || current == null) return;
    _edit((doc) => doc.setParagraphFormat(index, change(current)));
  }

  @override
  void setAlignment(WordAlign align) =>
      _withParagraph((f) => f.copyWith(align: align));

  @override
  void setList(WordListKind list) => _withParagraph((f) => f.copyWith(
        list: list,
        styleId: list == WordListKind.none
            ? (f.styleId.toLowerCase() == 'listparagraph' ? '' : f.styleId)
            : (f.styleId.isEmpty ? 'ListParagraph' : f.styleId),
      ));

  @override
  void changeIndent(int deltaTwips) => _withParagraph(
      (f) => f.copyWith(indentLeft: (f.indentLeft + deltaTwips).clamp(0, 1 << 20)));

  @override
  void setLineSpacing(double multiple) =>
      _withParagraph((f) => f.copyWith(lineSpacing: (multiple * 240).round()));

  @override
  void setSpaceAfter(int twips) => _withParagraph((f) => f.copyWith(spaceAfter: twips));

  @override
  void applyStyle(String styleId) => _withParagraph((f) => f.copyWith(styleId: styleId));

  // --- structure ---

  @override
  void insertParagraph() {
    final at = (_active ?? _blocks.length - 1) + 1;
    _edit((doc) => doc.insertParagraph(at.clamp(0, doc.blocks.length)));
    _selectBlock(at.clamp(0, _blocks.length - 1));
  }

  @override
  void insertHeading(int level) {
    final at = (_active ?? _blocks.length - 1) + 1;
    _edit((doc) => doc.insertParagraph(
          at.clamp(0, doc.blocks.length),
          text: 'Heading',
          styleId: 'Heading$level',
        ));
    _selectBlock(at.clamp(0, _blocks.length - 1));
  }

  @override
  Future<void> insertPicture() async {
    final doc = _doc;
    if (doc == null) return;

    final file = await openFile(acceptedTypeGroups: const [
      XTypeGroup(
        label: 'Images',
        extensions: ['png', 'jpg', 'jpeg', 'gif', 'bmp', 'webp'],
      ),
    ]);
    if (file == null) return;

    final bytes = await file.readAsBytes();
    if (!mounted) return;

    final extension = file.name.contains('.')
        ? file.name.split('.').last
        : 'png';

    // Size the picture to the text column, keeping its aspect ratio, which is
    // what dropping an image into Word does.
    final decoded = await _decodeSize(bytes);
    if (!mounted) return;

    final columnEmu = _status.page.contentWidth * kEmuPerInch ~/ kTwipsPerInch;
    var widthEmu = columnEmu;
    var heightEmu = 0;
    if (decoded != null && decoded.width > 0) {
      final intrinsicEmu = (decoded.width * kEmuPerInch / 96).round();
      widthEmu = intrinsicEmu < columnEmu ? intrinsicEmu : columnEmu;
      heightEmu = (widthEmu * decoded.height / decoded.width).round();
    }

    final at = (_active ?? _blocks.length - 1) + 1;
    _edit((d) => d.insertImage(
          at.clamp(0, d.blocks.length),
          bytes,
          extension,
          widthEmu: widthEmu,
          heightEmu: heightEmu,
        ));
    _say('Picture inserted');
  }

  Future<({int width, int height})?> _decodeSize(Uint8List bytes) async {
    try {
      final codec = await ui.instantiateImageCodec(bytes);
      final frame = await codec.getNextFrame();
      return (width: frame.image.width, height: frame.image.height);
    } catch (_) {
      // An image we cannot decode can still be embedded — Word will render it
      // with its own decoder — so this only costs us the aspect ratio.
      return null;
    }
  }

  @override
  void deleteParagraph() {
    final index = _active;
    if (index == null) return;
    _edit((doc) => doc.deleteBlock(index), commitFirst: false);
    setState(() {
      _active = index > 0 ? index - 1 : 0;
    });
    _reloadActiveController();
  }

  // --- layout ---

  @override
  void setPaperSize(WordPageSetup size) => _edit((doc) => doc.setPageSetup(
        size.copyWith(
          marginLeft: _status.page.marginLeft,
          marginRight: _status.page.marginRight,
          marginTop: _status.page.marginTop,
          marginBottom: _status.page.marginBottom,
          landscape: false,
        ),
      ));

  @override
  void toggleOrientation() => _edit((doc) => doc.setPageSetup(_status.page.rotated));

  @override
  void setMarginPreset(int twips) => _edit((doc) => doc.setPageSetup(
        _status.page.copyWith(
          marginLeft: twips,
          marginRight: twips,
          marginTop: twips,
          marginBottom: twips,
        ),
      ));

  @override
  Future<void> openPageSetup() async {
    final page = await showDialog<WordPageSetup>(
      context: context,
      builder: (context) => _PageSetupDialog(page: _status.page),
    );
    if (page != null) _edit((doc) => doc.setPageSetup(page));
  }

  // --- file ---

  @override
  Future<void> saveCopy() async {
    final doc = _doc;
    if (doc == null) return;
    _commitEdit();

    final warning = doc.warning();
    if (warning != null && mounted) {
      final proceed = await _confirm(warning);
      if (proceed != true) return;
    }

    final suggested = widget.fileName.replaceFirst(
      RegExp(r'\.docx$', caseSensitive: false),
      ' (edited).docx',
    );
    final location = await getSaveLocation(
      suggestedName: suggested,
      acceptedTypeGroups: const [
        XTypeGroup(label: 'Word document', extensions: ['docx']),
      ],
    );
    if (location == null) return;

    try {
      doc.saveAs(location.path);
      setState(() {});
      _say('Saved to ${location.path}');
    } on DocOpError catch (e) {
      _say('Could not save — ${e.message}');
    }
  }

  @override
  void printPreview() {
    setState(() {
      _metrics = _metrics.withZoom(1.0);
      _ribbonCollapsed = true;
      _active = null;
    });
    _say('Page layout at 100%. Expand the ribbon to keep editing.');
  }

  // --- history ---

  @override
  void undo() {
    final doc = _doc;
    if (doc == null) return;
    _commitEdit();
    if (doc.undo()) {
      _invalidateLayout();
      _reloadActiveController();
      setState(() {});
    }
  }

  @override
  void redo() {
    final doc = _doc;
    if (doc == null) return;
    _commitEdit();
    if (doc.redo()) {
      _invalidateLayout();
      _reloadActiveController();
      setState(() {});
    }
  }

  // --- tools ---

  @override
  Future<void> openFindReplace() async {
    final doc = _doc;
    if (doc == null) return;
    _commitEdit();

    final result = await showDialog<_FindReplaceResult>(
      context: context,
      builder: (context) => _FindReplaceDialog(initial: _search),
    );
    if (result == null || !mounted) return;

    setState(() => _search = result.find);
    if (!result.replace) {
      final hits = _countMatches(result.find, result.matchCase);
      _say(hits == 0 ? 'No matches' : '$hits match${hits == 1 ? '' : 'es'} highlighted');
      final first = _firstMatch(result.find, result.matchCase);
      if (first != null) _scrollToBlock(first);
      return;
    }

    try {
      final count = doc.replaceAll(
        result.find,
        result.replaceWith,
        matchCase: result.matchCase,
      );
      _invalidateLayout();
      _reloadActiveController();
      setState(() {});
      _say(count == 0 ? 'Nothing to replace' : 'Replaced $count');
    } on DocOpError catch (e) {
      _say(e.message);
    }
  }

  int _countMatches(String needle, bool matchCase) {
    if (needle.isEmpty) return 0;
    final pattern = matchCase ? needle : needle.toLowerCase();
    var total = 0;
    for (final b in _blocks) {
      final hay = matchCase ? b.text : b.text.toLowerCase();
      var from = 0;
      while (true) {
        final at = hay.indexOf(pattern, from);
        if (at < 0) break;
        total++;
        from = at + pattern.length;
      }
    }
    return total;
  }

  int? _firstMatch(String needle, bool matchCase) {
    if (needle.isEmpty) return null;
    final pattern = matchCase ? needle : needle.toLowerCase();
    for (var i = 0; i < _blocks.length; i++) {
      final hay = matchCase ? _blocks[i].text : _blocks[i].text.toLowerCase();
      if (hay.contains(pattern)) return i;
    }
    return null;
  }

  @override
  void showWordCount() {
    final s = _status;
    showDialog<void>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Word count'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            _CountRow('Words', s.words),
            _CountRow('Characters (with spaces)', s.characters),
            _CountRow('Characters (no spaces)', s.charactersNoSpaces),
            _CountRow('Paragraphs', s.paragraphs),
            _CountRow('Pictures', s.images),
            _CountRow('Pages', _flow?.pageCount ?? 1),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(),
            child: const Text('Close'),
          ),
        ],
      ),
    );
  }

  @override
  void showDocumentInfo() {
    final complex = _blocks.where((b) => b.complex).length;
    showDialog<void>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('What will be saved'),
        content: SizedBox(
          width: 460,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const Text(
                'Saving always writes a new file. Your original is never '
                'modified.',
              ),
              const SizedBox(height: 12),
              const Text(
                'Everything this editor does not model — styles, headers and '
                'footers, footnotes, embedded objects, macros — is copied '
                'across byte for byte, and a paragraph you never touched is '
                'written back exactly as it arrived.',
              ),
              const SizedBox(height: 12),
              Text(
                complex == 0
                    ? 'No paragraph in this document contains a hyperlink, '
                        'field or tracked change.'
                    : '$complex paragraph${complex == 1 ? '' : 's'} contain a '
                        'hyperlink, field, comment or tracked change. Editing '
                        'one keeps its text but drops that structure — you are '
                        'warned again before saving.',
              ),
              const SizedBox(height: 12),
              const Text(
                'Page breaks here are approximate: this view flows paragraphs '
                'onto pages of the right size, but does not split a paragraph '
                'across a break the way a full layout engine would.',
                style: TextStyle(fontStyle: FontStyle.italic),
              ),
            ],
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(),
            child: const Text('Close'),
          ),
        ],
      ),
    );
  }

  // --- view ---

  @override
  void setZoom(double z) => setState(() {
        _metrics = _metrics.withZoom(z);
        _heights.clear();
        _controller?.pxPerPoint = _metrics.pxPerPoint;
      });

  @override
  void fitWidth() {
    final available = context.size?.width;
    if (available == null) return;
    final margin = _showNavigator ? 260.0 : 0.0;
    final target = (available - margin - 80) / (_status.page.width / kTwipsPerInch) / 96;
    setZoom(target);
  }

  @override
  void toggleRuler() => setState(() => _showRuler = !_showRuler);

  @override
  void toggleNavigator() => setState(() => _showNavigator = !_showNavigator);

  @override
  void setUnits(RulerUnits u) => setState(() => _units = u);

  // ---------------------------------------------------------------------------
  // Layout
  // ---------------------------------------------------------------------------

  PageFlow? _flow;

  /// The runs a block should be drawn and measured with *right now*.
  ///
  /// For the paragraph being edited that is the controller's, not the core's:
  /// the core only hears about an edit on commit, so measuring its copy would
  /// keep reporting yesterday's height and the growing text would run into the
  /// paragraph below it.
  List<WordRun> _liveRuns(int index) {
    final controller = _controller;
    if (index == _active && controller != null) return controller.runs.runs;
    return _blocks[index].runs;
  }

  String _liveText(int index) {
    final controller = _controller;
    if (index == _active && controller != null) return controller.runs.text;
    return _blocks[index].text;
  }

  /// Measure a block's drawn height, caching on everything it depends on.
  double _measure(int index, double width) {
    final block = _blocks[index];
    final key = '$index|${width.toStringAsFixed(1)}|${_metrics.zoom}|'
        '${_liveText(index).hashCode}|${block.format.styleId}|'
        '${_liveRuns(index).length}';
    final cached = _heights[key];
    if (cached != null) return cached;

    final height = _measureBlock(index, width);
    _heights[key] = height;
    return height;
  }

  double _measureBlock(int index, double width) {
    final block = _blocks[index];
    if (block.hasImage) return _imageHeight(block, width);

    final painter = TextPainter(
      text: _spanFor(index),
      textDirection: TextDirection.ltr,
      textAlign: _textAlign(block),
    )..layout(maxWidth: width);
    // An empty paragraph is still a line: it is a blank line in the document,
    // and collapsing it would silently reflow the page.
    return painter.height.clamp(_metrics.pt(6), double.infinity);
  }

  double _imageHeight(WordBlock block, double width) {
    final w = block.imageWidthEmu <= 0 ? kEmuPerInch * 4 : block.imageWidthEmu;
    final h = block.imageHeightEmu <= 0 ? (w * 3) ~/ 4 : block.imageHeightEmu;
    final drawnWidth = (w / kEmuPerInch * _metrics.pxPerInch).clamp(1.0, width);
    return drawnWidth * h / w;
  }

  TextSpan _spanFor(int index) {
    final block = _blocks[index];
    final sheet = _sheet(Theme.of(context));
    final base = sheet.baseTextStyle(block, _metrics);
    final runs = _liveRuns(index);

    return TextSpan(
      style: base,
      children: [
        for (final run in runs)
          if (run.text.isNotEmpty)
            TextSpan(
              text: run.text,
              style: styleForRun(
                run.format,
                base,
                resolveWordColor,
                pxPerPoint: _metrics.pxPerPoint,
              ),
            ),
        // A paragraph with no text still needs a span, or TextPainter reports
        // zero height and the blank line disappears.
        if (_liveText(index).isEmpty) const TextSpan(text: '​'),
      ],
    );
  }

  TextAlign _textAlign(WordBlock block) => switch (block.format.align) {
        WordAlign.center => TextAlign.center,
        WordAlign.right => TextAlign.right,
        WordAlign.justify => TextAlign.justify,
        _ => TextAlign.left,
      };

  void _scrollToBlock(int index) {
    final flow = _flow;
    if (flow == null || !_scroll.hasClients) return;
    final page = flow.blockPage[index];
    if (page == null) return;

    final pageHeight = _metrics.px(_status.page.height) + _pageGap;
    final placed = flow.pages[page].blocks.firstWhere(
      (b) => b.index == index,
      orElse: () => const PlacedBlock(index: 0, top: 0, height: 0),
    );
    final target = page * pageHeight +
        _metrics.px(_status.page.marginTop) +
        placed.top -
        120;
    _scroll.animateTo(
      target.clamp(0.0, _scroll.position.maxScrollExtent),
      duration: const Duration(milliseconds: 220),
      curve: Curves.easeOut,
    );
  }

  static const double _pageGap = 22;

  // ---------------------------------------------------------------------------
  // Build
  // ---------------------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);

    if (_error != null) {
      return Scaffold(
        appBar: AppBar(title: Text(widget.fileName, overflow: TextOverflow.ellipsis)),
        body: Center(
          child: Padding(
            padding: const EdgeInsets.all(32),
            child: Text(_error!, style: theme.textTheme.titleMedium),
          ),
        ),
      );
    }

    final doc = _doc;
    if (doc == null) {
      return Scaffold(
        appBar: AppBar(title: Text(widget.fileName, overflow: TextOverflow.ellipsis)),
        body: const Center(child: CircularProgressIndicator()),
      );
    }

    return Scaffold(
      appBar: AppBar(
        toolbarHeight: 44,
        titleSpacing: 0,
        title: Row(
          children: [
            Expanded(
              child: Text(
                widget.fileName,
                overflow: TextOverflow.ellipsis,
                style: theme.textTheme.titleMedium,
              ),
            ),
            if (_status.dirty)
              Padding(
                padding: const EdgeInsets.only(right: 8),
                child: Text('unsaved', style: theme.textTheme.labelSmall),
              ),
          ],
        ),
        actions: [
          IconButton(
            tooltip: 'Undo  (Ctrl+Z)',
            onPressed: canUndo ? undo : null,
            icon: const Icon(Icons.undo, size: 20),
          ),
          IconButton(
            tooltip: 'Redo  (Ctrl+Y)',
            onPressed: canRedo ? redo : null,
            icon: const Icon(Icons.redo, size: 20),
          ),
          IconButton(
            tooltip: 'Save a copy  (Ctrl+S)',
            onPressed: isDirty ? saveCopy : null,
            icon: const Icon(Icons.save_outlined, size: 20),
          ),
          const SizedBox(width: 4),
        ],
      ),
      body: Shortcuts(
        shortcuts: _shortcuts,
        child: Actions(
          actions: _actions,
          child: Focus(
            autofocus: true,
            child: Column(
              children: [
                WordRibbon(
                  api: this,
                  tab: _tab,
                  onTabChanged: (t) => setState(() => _tab = t),
                  collapsed: _ribbonCollapsed,
                  onToggleCollapsed: () =>
                      setState(() => _ribbonCollapsed = !_ribbonCollapsed),
                ),
                Expanded(
                  child: Row(
                    children: [
                      if (_showNavigator) _navigator(theme),
                      Expanded(child: _documentArea(theme)),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
      bottomNavigationBar: _statusBar(theme),
    );
  }

  // --- keyboard ---

  Map<ShortcutActivator, Intent> get _shortcuts => const {
        SingleActivator(LogicalKeyboardKey.keyB, control: true): _BoldIntent(),
        SingleActivator(LogicalKeyboardKey.keyI, control: true): _ItalicIntent(),
        SingleActivator(LogicalKeyboardKey.keyU, control: true): _UnderlineIntent(),
        SingleActivator(LogicalKeyboardKey.keyS, control: true): _SaveIntent(),
        SingleActivator(LogicalKeyboardKey.keyF, control: true): _FindIntent(),
        SingleActivator(LogicalKeyboardKey.keyZ, control: true): _UndoIntent(),
        SingleActivator(LogicalKeyboardKey.keyY, control: true): _RedoIntent(),
        SingleActivator(LogicalKeyboardKey.keyL, control: true): _AlignIntent(WordAlign.left),
        SingleActivator(LogicalKeyboardKey.keyE, control: true): _AlignIntent(WordAlign.center),
        SingleActivator(LogicalKeyboardKey.keyR, control: true): _AlignIntent(WordAlign.right),
        SingleActivator(LogicalKeyboardKey.keyJ, control: true): _AlignIntent(WordAlign.justify),
      };

  Map<Type, Action<Intent>> get _actions => {
        _BoldIntent: CallbackAction<_BoldIntent>(onInvoke: (_) {
          toggleBold();
          return null;
        }),
        _ItalicIntent: CallbackAction<_ItalicIntent>(onInvoke: (_) {
          toggleItalic();
          return null;
        }),
        _UnderlineIntent: CallbackAction<_UnderlineIntent>(onInvoke: (_) {
          toggleUnderline();
          return null;
        }),
        _SaveIntent: CallbackAction<_SaveIntent>(onInvoke: (_) {
          saveCopy();
          return null;
        }),
        _FindIntent: CallbackAction<_FindIntent>(onInvoke: (_) {
          openFindReplace();
          return null;
        }),
        _UndoIntent: CallbackAction<_UndoIntent>(onInvoke: (_) {
          undo();
          return null;
        }),
        _RedoIntent: CallbackAction<_RedoIntent>(onInvoke: (_) {
          redo();
          return null;
        }),
        _AlignIntent: CallbackAction<_AlignIntent>(onInvoke: (intent) {
          setAlignment(intent.align);
          return null;
        }),
      };

  // --- the pages ---

  Widget _documentArea(ThemeData theme) {
    final page = _status.page;
    final pageWidth = _metrics.px(page.width);

    return LayoutBuilder(
      builder: (context, constraints) {
        final sheet = _sheet(theme);
        _flow = flowPages(
          blocks: _blocks,
          metrics: _metrics,
          page: page,
          styles: sheet,
          measure: _measure,
        );
        final flow = _flow!;

        // Zoomed in, the page is wider than the window. One horizontal scroll
        // wraps both the ruler and the pages so the two cannot drift apart —
        // a ruler that does not line up with the text it measures is worse
        // than no ruler.
        final canvasWidth =
            (pageWidth + 48).clamp(constraints.maxWidth, double.infinity);

        return Container(
          color: theme.colorScheme.surfaceContainerHighest,
          child: Scrollbar(
            controller: _hScroll,
            scrollbarOrientation: ScrollbarOrientation.bottom,
            child: SingleChildScrollView(
              controller: _hScroll,
              scrollDirection: Axis.horizontal,
              child: SizedBox(
                width: canvasWidth,
                child: Column(
                  children: [
                    if (_showRuler)
                      Container(
                        padding: const EdgeInsets.only(top: 4, bottom: 2),
                        alignment: Alignment.center,
                        child: WordRuler(
                          metrics: _metrics,
                          page: page,
                          paragraph: activeParaFormat,
                          units: _units,
                          onIndentChanged: (left, first, right) => _withParagraph(
                            (f) => f.copyWith(
                              indentLeft: left,
                              indentFirstLine: first,
                              indentRight: right,
                            ),
                          ),
                          onMarginChanged: (left, right) =>
                              _edit((doc) => doc.setPageSetup(
                                    page.copyWith(
                                      marginLeft: left,
                                      marginRight: right,
                                    ),
                                  )),
                        ),
                      ),
                    Expanded(
                      child: Scrollbar(
                        controller: _scroll,
                        child: SingleChildScrollView(
                          controller: _scroll,
                          child: Column(
                            children: [
                              const SizedBox(height: _pageGap),
                              for (var i = 0; i < flow.pages.length; i++)
                                _page(theme, flow.pages[i], i, flow.pages.length),
                              const SizedBox(height: _pageGap * 2),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _page(ThemeData theme, LaidOutPage page, int index, int total) {
    final setup = _status.page;
    final width = _metrics.px(setup.width);
    final height = _metrics.px(setup.height);

    return Padding(
      padding: const EdgeInsets.only(bottom: _pageGap),
      child: Column(
        children: [
          Container(
            width: width,
            height: height,
            decoration: BoxDecoration(
              color: theme.brightness == Brightness.dark
                  ? theme.colorScheme.surface
                  : Colors.white,
              boxShadow: [
                BoxShadow(
                  color: Colors.black.withValues(alpha: 0.18),
                  blurRadius: 6,
                  offset: const Offset(0, 2),
                ),
              ],
            ),
            child: Stack(
              children: [
                _marginMarks(theme, setup),
                Padding(
                  padding: EdgeInsets.fromLTRB(
                    _metrics.px(setup.marginLeft),
                    _metrics.px(setup.marginTop),
                    _metrics.px(setup.marginRight),
                    _metrics.px(setup.marginBottom),
                  ),
                  child: ClipRect(
                    child: Stack(
                      clipBehavior: Clip.none,
                      children: [
                        for (final placed in page.blocks)
                          Positioned(
                            top: placed.top,
                            left: 0,
                            right: 0,
                            child: _block(theme, placed.index),
                          ),
                      ],
                    ),
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 4),
          Text(
            'Page ${index + 1} of $total',
            style: theme.textTheme.labelSmall?.copyWith(
              color: theme.colorScheme.onSurfaceVariant,
            ),
          ),
        ],
      ),
    );
  }

  /// The corner marks that show where the margins are, as Word draws them.
  Widget _marginMarks(ThemeData theme, WordPageSetup setup) {
    final colour = theme.colorScheme.outlineVariant;
    final left = _metrics.px(setup.marginLeft);
    final right = _metrics.px(setup.marginRight);
    final top = _metrics.px(setup.marginTop);
    final bottom = _metrics.px(setup.marginBottom);

    Widget corner({required bool isLeft, required bool isTop}) => Positioned(
          left: isLeft ? left - 14 : null,
          right: isLeft ? null : right - 14,
          top: isTop ? top - 14 : null,
          bottom: isTop ? null : bottom - 14,
          child: SizedBox(
            width: 14,
            height: 14,
            child: CustomPaint(
              painter: _CornerPainter(colour: colour, isLeft: isLeft, isTop: isTop),
            ),
          ),
        );

    return Stack(
      children: [
        corner(isLeft: true, isTop: true),
        corner(isLeft: false, isTop: true),
        corner(isLeft: true, isTop: false),
        corner(isLeft: false, isTop: false),
      ],
    );
  }

  Widget _block(ThemeData theme, int index) {
    final block = _blocks[index];
    final indent = _metrics.px(_sheet(theme).indentOf(block));
    final rightIndent = _metrics.px(block.format.indentRight);
    final isActive = _active == index;
    final markerWidth =
        block.format.list == WordListKind.none ? 0.0 : _metrics.px(360);

    Widget content;
    if (block.hasImage) {
      content = _imageBlock(theme, index, block);
    } else if (isActive && _controller != null) {
      content = _editor(theme, index, block);
    } else {
      content = _readOnlyBlock(theme, index, block);
    }

    // No box, no outline, no decoration of any kind: the caret is what shows
    // where you are, exactly as in Word. A border here would also occupy a
    // pixel on each side and make the editing width differ from the width the
    // paragraph was measured at, which shifts the text as you click into it.
    final body = Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (markerWidth > 0)
          SizedBox(
            width: markerWidth,
            child: Text(
              listMarkerFor(_blocks, index),
              style: _sheet(theme).baseTextStyle(block, _metrics),
            ),
          ),
        Expanded(child: content),
      ],
    );

    return Padding(
      padding: EdgeInsets.only(left: indent, right: rightIndent),
      child: MouseRegion(
        cursor: SystemMouseCursors.text,
        // Once a paragraph is being edited its own field owns the pointer, so
        // clicking inside it moves the caret instead of being swallowed here —
        // which is what made selecting text take a second click.
        child: isActive
            ? body
            : LayoutBuilder(
                builder: (context, constraints) => GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTapUp: (details) => _selectBlockAt(
                    index,
                    details.localPosition,
                    (constraints.maxWidth - markerWidth).clamp(1.0, double.infinity),
                    markerWidth,
                  ),
                  child: body,
                ),
              ),
      ),
    );
  }

  Widget _readOnlyBlock(ThemeData theme, int index, WordBlock block) {
    final span = _spanFor(index);
    if (_search.isEmpty) {
      return Text.rich(span, textAlign: _textAlign(block));
    }
    return Text.rich(
      _highlightMatches(span, block, theme),
      textAlign: _textAlign(block),
    );
  }

  /// Paint find-matches behind the text, without touching the document.
  TextSpan _highlightMatches(TextSpan span, WordBlock block, ThemeData theme) {
    final needle = _search.toLowerCase();
    final hay = block.text.toLowerCase();
    if (needle.isEmpty || !hay.contains(needle)) return span;

    final base = span.style ?? const TextStyle();
    final children = <TextSpan>[];
    var at = 0;
    while (true) {
      final hit = hay.indexOf(needle, at);
      if (hit < 0) break;
      if (hit > at) {
        children.add(TextSpan(text: block.text.substring(at, hit), style: base));
      }
      children.add(TextSpan(
        text: block.text.substring(hit, hit + needle.length),
        style: base.copyWith(
          backgroundColor: theme.colorScheme.tertiaryContainer,
        ),
      ));
      at = hit + needle.length;
    }
    if (at < block.text.length) {
      children.add(TextSpan(text: block.text.substring(at), style: base));
    }
    return TextSpan(style: base, children: children);
  }

  Widget _editor(ThemeData theme, int index, WordBlock block) {
    final controller = _controller!;
    controller.baseStyle = _sheet(theme).baseTextStyle(block, _metrics);
    controller.pxPerPoint = _metrics.pxPerPoint;

    return Focus(
      onKeyEvent: (node, event) => _onEditorKey(event),
      child: TextField(
        controller: controller,
        focusNode: _editFocus,
        maxLines: null,
        cursorWidth: 1.4,
        textAlign: _textAlign(block),
        style: controller.baseStyle,
        decoration: const InputDecoration(
          isDense: true,
          border: InputBorder.none,
          contentPadding: EdgeInsets.zero,
        ),
        onChanged: (value) => _onTextChanged(controller, value),
        onTapOutside: (_) => _commitEdit(),
      ),
    );
  }

  /// React to what the field actually contains now.
  ///
  /// Enter arrives here as a newline in the text rather than as a key event,
  /// which is the only way to handle it without racing the platform's own
  /// insertion. Shift+Enter keeps the newline: that is a line break inside the
  /// paragraph, which the core writes as `<w:br/>`.
  void _onTextChanged(RichParagraphController controller, String value) {
    final before = controller.runs.text;
    final newline = insertedNewlineAt(before, value);

    if (newline != null && !HardwareKeyboard.instance.isShiftPressed) {
      controller.syncFromText(
        value.substring(0, newline) + value.substring(newline + 1),
      );
      _splitParagraph(newline);
      return;
    }

    controller.syncFromText(value);
    _heights.clear();
    setState(() {});
  }

  KeyEventResult _onEditorKey(KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    final controller = _controller;
    if (controller == null) return KeyEventResult.ignored;

    final shift = HardwareKeyboard.instance.isShiftPressed;

    if (event.logicalKey == LogicalKeyboardKey.backspace) {
      final sel = controller.selection;
      if (sel.isCollapsed && sel.baseOffset == 0 && (_active ?? 0) > 0) {
        _mergeWithPrevious();
        return KeyEventResult.handled;
      }
    }
    if (event.logicalKey == LogicalKeyboardKey.tab &&
        controller.selection.baseOffset == 0) {
      // Tab at the start of a paragraph indents it, as it does in Word.
      changeIndent(shift ? -360 : 360);
      return KeyEventResult.handled;
    }
    if (event.logicalKey == LogicalKeyboardKey.escape) {
      _commitEdit();
      setState(() => _active = null);
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  Widget _imageBlock(ThemeData theme, int index, WordBlock block) {
    final bytes = _images.putIfAbsent(index, () => _doc?.imageBytes(index));
    final width = _metrics.px(_status.page.contentWidth);
    final height = _imageHeight(block, width);

    if (bytes == null || bytes.isEmpty) {
      return Container(
        height: height,
        alignment: Alignment.center,
        decoration: BoxDecoration(
          border: Border.all(color: theme.dividerColor),
          color: theme.colorScheme.surfaceContainerHighest,
        ),
        child: Text('Picture (not readable)', style: theme.textTheme.bodySmall),
      );
    }

    return Align(
      alignment: switch (block.format.align) {
        WordAlign.left => Alignment.centerLeft,
        WordAlign.right => Alignment.centerRight,
        _ => Alignment.center,
      },
      child: Image.memory(
        bytes,
        height: height,
        fit: BoxFit.contain,
        errorBuilder: (context, _, _) => SizedBox(
          height: height,
          child: Center(
            child: Text('Picture', style: theme.textTheme.bodySmall),
          ),
        ),
      ),
    );
  }

  // --- navigator ---

  Widget _navigator(ThemeData theme) {
    final headings = <int>[
      for (var i = 0; i < _blocks.length; i++)
        if (_blocks[i].kind == WordBlockKind.heading) i,
    ];

    return Container(
      width: 240,
      decoration: BoxDecoration(
        color: theme.colorScheme.surfaceContainerLow,
        border: Border(right: BorderSide(color: theme.dividerColor)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(12, 10, 4, 6),
            child: Row(
              children: [
                Text('Navigation', style: theme.textTheme.titleSmall),
                const Spacer(),
                IconButton(
                  tooltip: 'Hide',
                  iconSize: 16,
                  visualDensity: VisualDensity.compact,
                  onPressed: toggleNavigator,
                  icon: const Icon(Icons.close),
                ),
              ],
            ),
          ),
          const Divider(height: 1),
          Expanded(
            child: headings.isEmpty
                ? Center(
                    child: Padding(
                      padding: const EdgeInsets.all(16),
                      child: Text(
                        'No headings yet. Apply a heading style and it appears '
                        'here.',
                        style: theme.textTheme.bodySmall,
                        textAlign: TextAlign.center,
                      ),
                    ),
                  )
                : ListView.builder(
                    itemCount: headings.length,
                    itemBuilder: (context, i) {
                      final index = headings[i];
                      final block = _blocks[index];
                      return InkWell(
                        onTap: () {
                          _selectBlock(index, focus: false);
                          _scrollToBlock(index);
                        },
                        child: Padding(
                          padding: EdgeInsets.only(
                            left: 12.0 + (block.headingLevel - 1) * 12,
                            right: 8,
                            top: 6,
                            bottom: 6,
                          ),
                          child: Text(
                            block.text.isEmpty ? '(empty heading)' : block.text,
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                            style: theme.textTheme.bodySmall?.copyWith(
                              fontWeight: block.headingLevel <= 1
                                  ? FontWeight.w600
                                  : FontWeight.w400,
                              color: _active == index
                                  ? theme.colorScheme.primary
                                  : null,
                            ),
                          ),
                        ),
                      );
                    },
                  ),
          ),
        ],
      ),
    );
  }

  // --- status bar ---

  Widget _statusBar(ThemeData theme) {
    final s = _status;
    final flow = _flow;
    final currentPage = _active == null ? null : flow?.blockPage[_active!];

    return BottomAppBar(
      height: 34,
      padding: const EdgeInsets.symmetric(horizontal: 12),
      child: Row(
        children: [
          Text(
            currentPage == null
                ? '${flow?.pageCount ?? 1} page${(flow?.pageCount ?? 1) == 1 ? '' : 's'}'
                : 'Page ${currentPage + 1} of ${flow?.pageCount ?? 1}',
            style: theme.textTheme.bodySmall,
          ),
          const SizedBox(width: 16),
          Text('${s.words} words', style: theme.textTheme.bodySmall),
          const SizedBox(width: 16),
          Text('${s.characters} characters', style: theme.textTheme.bodySmall),
          if (_active != null) ...[
            const SizedBox(width: 16),
            Text(
              _sheet(theme).labelOf(activeParaFormat?.styleId ?? ''),
              style: theme.textTheme.bodySmall,
            ),
          ],
          const Spacer(),
          IconButton(
            tooltip: 'Zoom out',
            iconSize: 16,
            visualDensity: VisualDensity.compact,
            onPressed: () => setZoom(_metrics.zoom - 0.1),
            icon: const Icon(Icons.remove),
          ),
          SizedBox(
            width: 120,
            child: Slider(
              value: _metrics.zoom.clamp(0.25, 3.0),
              min: 0.25,
              max: 3.0,
              onChanged: setZoom,
            ),
          ),
          IconButton(
            tooltip: 'Zoom in',
            iconSize: 16,
            visualDensity: VisualDensity.compact,
            onPressed: () => setZoom(_metrics.zoom + 0.1),
            icon: const Icon(Icons.add),
          ),
          SizedBox(
            width: 44,
            child: Text(
              '${(_metrics.zoom * 100).round()}%',
              style: theme.textTheme.bodySmall,
              textAlign: TextAlign.right,
            ),
          ),
        ],
      ),
    );
  }

  // --- helpers ---

  Future<bool?> _confirm(String warning) => showDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          title: const Text('Before saving'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(warning),
              const SizedBox(height: 12),
              const Text(
                'Your original file is never modified — a new file is written.',
                style: TextStyle(fontSize: 12),
              ),
            ],
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(context).pop(false),
              child: const Text('Cancel'),
            ),
            FilledButton(
              onPressed: () => Navigator.of(context).pop(true),
              child: const Text('Save anyway'),
            ),
          ],
        ),
      );

  void _say(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text(message)));
  }
}

// ---------------------------------------------------------------------------
// Intents
// ---------------------------------------------------------------------------

class _BoldIntent extends Intent {
  const _BoldIntent();
}

class _ItalicIntent extends Intent {
  const _ItalicIntent();
}

class _UnderlineIntent extends Intent {
  const _UnderlineIntent();
}

class _SaveIntent extends Intent {
  const _SaveIntent();
}

class _FindIntent extends Intent {
  const _FindIntent();
}

class _UndoIntent extends Intent {
  const _UndoIntent();
}

class _RedoIntent extends Intent {
  const _RedoIntent();
}

class _AlignIntent extends Intent {
  const _AlignIntent(this.align);
  final WordAlign align;
}

// ---------------------------------------------------------------------------
// Small widgets
// ---------------------------------------------------------------------------

/// The right-angle mark that shows a margin corner.
class _CornerPainter extends CustomPainter {
  _CornerPainter({required this.colour, required this.isLeft, required this.isTop});

  final Color colour;
  final bool isLeft;
  final bool isTop;

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()
      ..color = colour
      ..strokeWidth = 1;
    final x = isLeft ? size.width : 0.0;
    final y = isTop ? size.height : 0.0;
    canvas.drawLine(Offset(x, y), Offset(isLeft ? 0 : size.width, y), paint);
    canvas.drawLine(Offset(x, y), Offset(x, isTop ? 0 : size.height), paint);
  }

  @override
  bool shouldRepaint(_CornerPainter old) => old.colour != colour;
}

class _CountRow extends StatelessWidget {
  const _CountRow(this.label, this.value);

  final String label;
  final int value;

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.symmetric(vertical: 3),
        child: SizedBox(
          width: 280,
          child: Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: [Text(label), Text('$value')],
          ),
        ),
      );
}

class _FindReplaceResult {
  const _FindReplaceResult({
    required this.find,
    required this.replaceWith,
    required this.matchCase,
    required this.replace,
  });

  final String find;
  final String replaceWith;
  final bool matchCase;

  /// False when the user only pressed Find, so nothing is written.
  final bool replace;
}

class _FindReplaceDialog extends StatefulWidget {
  const _FindReplaceDialog({required this.initial});

  final String initial;

  @override
  State<_FindReplaceDialog> createState() => _FindReplaceDialogState();
}

class _FindReplaceDialogState extends State<_FindReplaceDialog> {
  late final _find = TextEditingController(text: widget.initial);
  final _replace = TextEditingController();
  bool _matchCase = false;

  @override
  void dispose() {
    _find.dispose();
    _replace.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
        title: const Text('Find and replace'),
        content: SizedBox(
          width: 400,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              TextField(
                controller: _find,
                autofocus: true,
                decoration: const InputDecoration(
                  labelText: 'Find',
                  isDense: true,
                  border: OutlineInputBorder(),
                ),
              ),
              const SizedBox(height: 12),
              TextField(
                controller: _replace,
                decoration: const InputDecoration(
                  labelText: 'Replace with',
                  isDense: true,
                  border: OutlineInputBorder(),
                ),
              ),
              const SizedBox(height: 4),
              CheckboxListTile(
                value: _matchCase,
                onChanged: (v) => setState(() => _matchCase = v ?? false),
                title: const Text('Match case'),
                dense: true,
                contentPadding: EdgeInsets.zero,
                controlAffinity: ListTileControlAffinity.leading,
              ),
            ],
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(),
            child: const Text('Cancel'),
          ),
          TextButton(
            onPressed: () => Navigator.of(context).pop(_FindReplaceResult(
              find: _find.text,
              replaceWith: _replace.text,
              matchCase: _matchCase,
              replace: false,
            )),
            child: const Text('Find'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(_FindReplaceResult(
              find: _find.text,
              replaceWith: _replace.text,
              matchCase: _matchCase,
              replace: true,
            )),
            child: const Text('Replace all'),
          ),
        ],
      );
}

class _PageSetupDialog extends StatefulWidget {
  const _PageSetupDialog({required this.page});

  final WordPageSetup page;

  @override
  State<_PageSetupDialog> createState() => _PageSetupDialogState();
}

class _PageSetupDialogState extends State<_PageSetupDialog> {
  late WordPageSetup _page = widget.page;

  String _inches(int twips) => (twips / kTwipsPerInch).toStringAsFixed(2);

  Widget _field(String label, int value, ValueChanged<int> onChanged) => Padding(
        padding: const EdgeInsets.symmetric(vertical: 6),
        child: Row(
          children: [
            SizedBox(width: 90, child: Text(label)),
            SizedBox(
              width: 100,
              child: TextFormField(
                initialValue: _inches(value),
                keyboardType: const TextInputType.numberWithOptions(decimal: true),
                decoration: const InputDecoration(
                  isDense: true,
                  suffixText: 'in',
                  border: OutlineInputBorder(),
                ),
                onChanged: (text) {
                  final inches = double.tryParse(text);
                  if (inches != null && inches >= 0 && inches < 12) {
                    onChanged((inches * kTwipsPerInch).round());
                  }
                },
              ),
            ),
          ],
        ),
      );

  @override
  Widget build(BuildContext context) => AlertDialog(
        title: const Text('Page setup'),
        content: SizedBox(
          width: 320,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const Text('Margins'),
              _field('Top', _page.marginTop,
                  (v) => setState(() => _page = _page.copyWith(marginTop: v))),
              _field('Bottom', _page.marginBottom,
                  (v) => setState(() => _page = _page.copyWith(marginBottom: v))),
              _field('Left', _page.marginLeft,
                  (v) => setState(() => _page = _page.copyWith(marginLeft: v))),
              _field('Right', _page.marginRight,
                  (v) => setState(() => _page = _page.copyWith(marginRight: v))),
              const SizedBox(height: 8),
              Text(
                'Page ${_inches(_page.width)} × ${_inches(_page.height)} in',
                style: Theme.of(context).textTheme.bodySmall,
              ),
            ],
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(_page),
            child: const Text('Apply'),
          ),
        ],
      );
}
