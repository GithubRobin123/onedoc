// Rich-text editing of one paragraph: run surgery and the controller that
// paints it.
//
// Plan reference: MASTER-PLAN.md §12.7.
//
// A word processor's editing surface is not a text box with a style on it. The
// text is a sequence of *runs*, each with its own formatting, and every edit
// has to keep them straight:
//
//   - Typing in the middle of a bold word stays bold; typing at the boundary
//     between bold and plain takes the formatting to its left, which is what
//     every word processor does and what users have in their fingers.
//   - Selecting part of a run and pressing Bold splits that run in three.
//   - Deleting across a run boundary merges what is left.
//
// The core (`core/doc-word`) owns the same model and does the same surgery on
// its side; this file exists because the *editing* has to happen locally, at
// keystroke latency, without a boundary crossing per character.
//
// ## Run provenance
//
// Every run carries `src`, the index of the run it came from in the unedited
// paragraph. Splitting keeps it on both halves, and that is how run properties
// the core does not model — character styles, language, kerning — survive an
// edit. Text the user types has `src == -1` and takes the formatting, but not
// the provenance, of its neighbour.

import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../../bridge/core_types.dart';

/// Runs with the caret's-eye view of a paragraph: byte-free, character-based
/// offsets that match what a [TextEditingController] reports.
class ParagraphRuns {
  ParagraphRuns(List<WordRun> runs) : _runs = _normalise(runs);

  ParagraphRuns.fromBlock(WordBlock block) : this(block.runs);

  List<WordRun> _runs;

  List<WordRun> get runs => List.unmodifiable(_runs);

  String get text => _runs.map((r) => r.text).join();

  int get length => text.length;

  /// Drop empty runs and merge neighbours that are indistinguishable, so the
  /// list cannot grow one run per keystroke.
  static List<WordRun> _normalise(List<WordRun> input) {
    final out = <WordRun>[];
    for (final r in input) {
      if (r.text.isEmpty) continue;
      if (out.isNotEmpty &&
          out.last.format == r.format &&
          out.last.src == r.src) {
        out[out.length - 1] =
            out.last.copyWith(text: out.last.text + r.text);
      } else {
        out.add(r);
      }
    }
    if (out.isEmpty) {
      // A blank paragraph still needs one run to carry formatting, and to give
      // the caret something to inherit from.
      final template = input.isNotEmpty ? input.first : const WordRun(text: '');
      out.add(WordRun(text: '', format: template.format, src: template.src));
    }
    return out;
  }

  /// Formatting at [offset], which is what newly typed text inherits.
  ///
  /// Takes the run to the *left* of the caret, as every word processor does:
  /// typing right after a bold word continues bold.
  WordRunFormat formatAt(int offset) {
    if (_runs.isEmpty) return const WordRunFormat();
    var at = 0;
    for (final r in _runs) {
      final end = at + r.text.length;
      if (offset > at && offset <= end) return r.format;
      at = end;
    }
    return offset <= 0 ? _runs.first.format : _runs.last.format;
  }

  /// Provenance at [offset], carried onto text typed there.
  int _srcAt(int offset) {
    var at = 0;
    for (final r in _runs) {
      final end = at + r.text.length;
      if (offset > at && offset <= end) return r.src;
      at = end;
    }
    return _runs.isEmpty ? -1 : _runs.first.src;
  }

  /// Formatting shared by every run overlapping `[start, end)` — what the
  /// toolbar should show as active. A property only counts when the whole
  /// selection agrees, so a mixed selection reads as "off".
  WordRunFormat formatOfRange(int start, int end) {
    if (start >= end) return formatAt(start);
    WordRunFormat? acc;
    var at = 0;
    for (final r in _runs) {
      final runEnd = at + r.text.length;
      final overlaps = at < end && runEnd > start;
      if (overlaps && r.text.isNotEmpty) {
        acc = acc == null ? r.format : _intersect(acc, r.format);
      }
      at = runEnd;
    }
    return acc ?? formatAt(start);
  }

  static WordRunFormat _intersect(WordRunFormat a, WordRunFormat b) =>
      WordRunFormat(
        bold: a.bold && b.bold,
        italic: a.italic && b.italic,
        underline: a.underline && b.underline,
        strike: a.strike && b.strike,
        vert: a.vert == b.vert ? a.vert : WordVertAlign.baseline,
        font: a.font == b.font ? a.font : '',
        sizeHalfPoints: a.sizeHalfPoints == b.sizeHalfPoints ? a.sizeHalfPoints : 0,
        color: a.color == b.color ? a.color : '',
        highlight: a.highlight == b.highlight ? a.highlight : '',
      );

  /// Split the run containing [offset] so a boundary lands exactly there.
  void _splitAt(int offset) {
    if (offset <= 0) return;
    var at = 0;
    for (var i = 0; i < _runs.length; i++) {
      final len = _runs[i].text.length;
      if (offset > at && offset < at + len) {
        final cut = offset - at;
        final head = _runs[i].copyWith(text: _runs[i].text.substring(0, cut));
        final tail = _runs[i].copyWith(text: _runs[i].text.substring(cut));
        _runs[i] = head;
        _runs.insert(i + 1, tail);
        return;
      }
      at += len;
    }
  }

  /// Apply [patch] to `[start, end)`, splitting runs at the boundaries.
  ///
  /// An empty range formats the whole paragraph — the toolbar behaviour when
  /// nothing is selected.
  void format(int start, int end, WordFormatPatch patch) {
    var from = start;
    var to = end;
    if (from >= to) {
      from = 0;
      to = length;
    }
    if (length == 0) {
      // Formatting an empty paragraph still has to stick, so it lands on the
      // empty run the caret is sitting in.
      _runs = [_runs.first.copyWith(format: patch.applyTo(_runs.first.format))];
      return;
    }

    _splitAt(from);
    _splitAt(to);

    var at = 0;
    for (var i = 0; i < _runs.length; i++) {
      final runEnd = at + _runs[i].text.length;
      if (at >= from && runEnd <= to && _runs[i].text.isNotEmpty) {
        _runs[i] = _runs[i].copyWith(format: patch.applyTo(_runs[i].format));
      }
      at = runEnd;
    }
    _runs = _normalise(_runs);
  }

  /// Replace `[start, end)` with [inserted], which takes the formatting at the
  /// edit point unless [format] overrides it.
  void replace(int start, int end, String inserted, {WordRunFormat? format}) {
    final from = start.clamp(0, length);
    final to = end.clamp(from, length);

    final inheritedFormat = format ?? formatAt(from);
    final inheritedSrc = format == null ? _srcAt(from) : -1;

    _splitAt(from);
    _splitAt(to);

    final kept = <WordRun>[];
    var at = 0;
    var insertedDone = false;

    void emitInsertion() {
      if (insertedDone || inserted.isEmpty) return;
      kept.add(WordRun(
        text: inserted,
        format: inheritedFormat,
        src: inheritedSrc,
      ));
      insertedDone = true;
    }

    for (final r in _runs) {
      final runEnd = at + r.text.length;
      final inside = at >= from && runEnd <= to && r.text.isNotEmpty;
      if (at >= from && !insertedDone) emitInsertion();
      if (!inside) kept.add(r);
      at = runEnd;
    }
    emitInsertion();

    _runs = _normalise(kept);
  }

  /// Re-map runs onto [newText] after an external edit (typing, paste, an IME
  /// commit) by finding what actually changed.
  ///
  /// Diffing rather than trusting the controller's own diff, because Flutter
  /// hands us only the final string: without this, one keystroke would repaint
  /// the paragraph in a single format and silently flatten it.
  void syncToText(String newText, {WordRunFormat? typingFormat}) {
    final old = text;
    if (old == newText) return;

    var prefix = 0;
    final maxPrefix = math.min(old.length, newText.length);
    while (prefix < maxPrefix && old.codeUnitAt(prefix) == newText.codeUnitAt(prefix)) {
      prefix++;
    }

    var suffix = 0;
    while (suffix < maxPrefix - prefix &&
        old.codeUnitAt(old.length - 1 - suffix) ==
            newText.codeUnitAt(newText.length - 1 - suffix)) {
      suffix++;
    }

    final removedEnd = old.length - suffix;
    final inserted = newText.substring(prefix, newText.length - suffix);
    replace(prefix, removedEnd, inserted, format: typingFormat);
  }
}

/// A [TextEditingController] that paints a paragraph's runs.
///
/// The controller is the single source of truth while a paragraph is being
/// edited; the core is told once, on commit. That keeps typing at local
/// latency and makes every edit one crossing instead of one per character.
class RichParagraphController extends TextEditingController {
  RichParagraphController({
    required ParagraphRuns runs,
    required this.baseStyle,
    required this.resolveColor,
    required this.pxPerPoint,
  })  : _runs = runs,
        super(text: runs.text);

  /// Logical pixels per typographic point at the current zoom.
  double pxPerPoint;

  ParagraphRuns _runs;

  /// The paragraph style the runs sit on: its font, size and colour are what
  /// a run inherits when it sets none of its own.
  TextStyle baseStyle;

  /// Turns a Word colour (`RRGGBB`) or highlight name into a [Color]. Lives
  /// outside so the theme, not this file, decides what "auto" looks like.
  final Color? Function(String value, {required bool highlight}) resolveColor;

  /// Formatting the next typed character will take, when the user has pressed
  /// Bold with an empty selection. Cleared once it has been applied.
  WordFormatPatch? pendingPatch;

  ParagraphRuns get runs => _runs;

  set runs(ParagraphRuns value) {
    _runs = value;
    if (super.text != value.text) {
      // Preserve the caret where we can: re-setting `text` collapses it.
      final offset = selection.baseOffset.clamp(0, value.text.length);
      setTextSilently(value.text, offset);
    } else {
      notifyListeners();
    }
  }

  /// Replace the text without letting the edit round-trip back through
  /// [syncFromText], which would diff our own change against itself.
  void setTextSilently(String text, int caret) {
    _suppress = true;
    value = TextEditingValue(
      text: text,
      selection: TextSelection.collapsed(offset: caret.clamp(0, text.length)),
    );
    _suppress = false;
  }

  bool _suppress = false;

  /// Called from the field's `onChanged`: bring the runs back in step with the
  /// text the user just typed.
  void syncFromText(String newText) {
    if (_suppress) return;
    final patch = pendingPatch;
    _runs.syncToText(
      newText,
      typingFormat: patch?.applyTo(_runs.formatAt(selection.baseOffset)),
    );
    pendingPatch = null;
    notifyListeners();
  }

  /// Apply formatting to the current selection, or arm it for the next typed
  /// character when the selection is empty inside a non-empty paragraph.
  void applyToSelection(WordFormatPatch patch) {
    final sel = selection;
    final start = sel.isValid ? sel.start : 0;
    final end = sel.isValid ? sel.end : 0;

    if (sel.isValid && start == end && _runs.length > 0) {
      pendingPatch = patch;
      notifyListeners();
      return;
    }
    _runs.format(start, end, patch);
    notifyListeners();
  }

  /// Formatting the toolbar should show as active right now.
  WordRunFormat get activeFormat {
    final sel = selection;
    final base = sel.isValid
        ? _runs.formatOfRange(sel.start, sel.end)
        : _runs.formatAt(_runs.length);
    final patch = pendingPatch;
    return patch == null ? base : patch.applyTo(base);
  }

  @override
  TextSpan buildTextSpan({
    required BuildContext context,
    TextStyle? style,
    required bool withComposing,
  }) {
    final base = (style ?? const TextStyle()).merge(baseStyle);
    final children = <TextSpan>[];

    var at = 0;
    for (final run in _runs.runs) {
      if (run.text.isEmpty) continue;
      // The controller's text is authoritative; if the two ever disagree,
      // paint what is actually in the field rather than throwing.
      final end = math.min(at + run.text.length, text.length);
      if (at >= end) break;
      children.add(TextSpan(
        text: text.substring(at, end),
        style: styleForRun(run.format, base, resolveColor, pxPerPoint: pxPerPoint),
      ));
      at = end;
    }
    if (at < text.length) {
      children.add(TextSpan(text: text.substring(at), style: base));
    }

    return TextSpan(style: base, children: children);
  }
}

/// The offset of a single newline a text change introduced, if that is what
/// the change was.
///
/// This is how Enter is detected in the editor. Intercepting the key instead
/// races with the platform's own newline insertion into a multi-line field,
/// and which one wins differs by platform; reacting to the text that actually
/// arrived cannot race with anything.
///
/// Returns null for a paste that happens to contain newlines — that is
/// content, not a paragraph break.
int? insertedNewlineAt(String before, String after) {
  if (after.length != before.length + 1) return null;
  var at = 0;
  while (at < before.length && before.codeUnitAt(at) == after.codeUnitAt(at)) {
    at++;
  }
  return after.codeUnitAt(at) == 0x0A ? at : null;
}

/// Turn run formatting into a [TextStyle] on top of [base].
///
/// Shared by the editor and the read-only view so a paragraph does not shift
/// the moment you click into it.
///
/// [pxPerPoint] converts a run's point size into logical pixels at the current
/// zoom. It is passed in rather than derived from [base], because deriving it
/// would silently break the moment a style changed its own size.
TextStyle styleForRun(
  WordRunFormat fmt,
  TextStyle base,
  Color? Function(String value, {required bool highlight}) resolveColor, {
  required double pxPerPoint,
}) {
  final size = fmt.pointSize;
  final color = fmt.color.isEmpty ? null : resolveColor(fmt.color, highlight: false);
  final highlight =
      fmt.highlight.isEmpty ? null : resolveColor(fmt.highlight, highlight: true);

  var style = base.copyWith(
    fontWeight: fmt.bold ? FontWeight.w700 : null,
    fontStyle: fmt.italic ? FontStyle.italic : null,
    color: color,
    backgroundColor: highlight,
    fontFamily: fmt.font.isEmpty ? null : fmt.font,
  );

  if (size != null) {
    style = style.copyWith(fontSize: size * pxPerPoint);
  }

  final decorations = <TextDecoration>[
    if (fmt.underline) TextDecoration.underline,
    if (fmt.strike) TextDecoration.lineThrough,
  ];
  if (decorations.isNotEmpty) {
    style = style.copyWith(decoration: TextDecoration.combine(decorations));
  }

  switch (fmt.vert) {
    case WordVertAlign.superscript:
    case WordVertAlign.subscript:
      // Flutter has no baseline shift on TextStyle, so the honest
      // approximation is a smaller face; the offset arrives with a real
      // layout engine (plan steps 2-4).
      style = style.copyWith(fontSize: (style.fontSize ?? 14) * 0.72);
      break;
    case WordVertAlign.baseline:
      break;
  }

  return style;
}
