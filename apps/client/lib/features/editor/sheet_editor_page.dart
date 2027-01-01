// Spreadsheet grid — selection, keyboard navigation, formulas, resizing.
//
// Plan reference: MASTER-PLAN.md §12.6, §15.3.
//
// This aims at the behaviour people actually have in their fingers from Excel,
// because a grid that looks right but does not *behave* right is worse than
// one that looks plain:
//
//   - Click to select, click-drag or Shift+click to select a range.
//   - Arrow keys move; Shift+arrows extend; Ctrl+arrows jump to the edge of
//     the data; Home/Ctrl+Home; Ctrl+A selects the used range.
//   - Type to start overwriting a cell. F2 or double-click edits in place.
//   - Enter commits and moves down; Tab commits and moves right; Escape
//     cancels; Delete clears the selection.
//   - Drag a column border to resize; double-click it to auto-fit.
//   - The selection sum/average/count live in the status bar, as Excel does.
//
// Formulas are live: type `=A1+B1` and it evaluates, and every dependent cell
// updates when you change an input (§12.6, the formula engine in doc-sheet).

import 'package:file_selector/file_selector.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../bridge/core.dart';
import '../../bridge/core_types.dart';

/// An inclusive rectangular selection.
@immutable
class GridRange {
  const GridRange(this.anchorRow, this.anchorCol, this.focusRow, this.focusCol);

  const GridRange.single(int r, int c) : this(r, c, r, c);

  /// Where the selection started — stays put while Shift extends the other end.
  final int anchorRow;
  final int anchorCol;

  /// The moving end, and the cell that keyboard input goes to.
  final int focusRow;
  final int focusCol;

  int get top => anchorRow < focusRow ? anchorRow : focusRow;
  int get bottom => anchorRow < focusRow ? focusRow : anchorRow;
  int get left => anchorCol < focusCol ? anchorCol : focusCol;
  int get right => anchorCol < focusCol ? focusCol : anchorCol;

  bool get isSingle => top == bottom && left == right;
  int get cellCount => (bottom - top + 1) * (right - left + 1);

  bool contains(int r, int c) =>
      r >= top && r <= bottom && c >= left && c <= right;

  GridRange moveTo(int r, int c) => GridRange.single(r, c);
  GridRange extendTo(int r, int c) => GridRange(anchorRow, anchorCol, r, c);
}

class SheetEditorPage extends StatefulWidget {
  const SheetEditorPage({
    super.key,
    required this.core,
    required this.path,
    required this.fileName,
  });

  final OneDocCore core;
  final String path;
  final String fileName;

  @override
  State<SheetEditorPage> createState() => _SheetEditorPageState();
}

class _SheetEditorPageState extends State<SheetEditorPage> {
  SheetDoc? _doc;
  String? _error;
  int _sheetIndex = 0;
  bool _dirty = false;

  Map<(int, int), SheetCell> _cells = {};

  /// Formatting for cells that have any, so painting does not call the core.
  final Map<(int, int), SheetStyle> _styleCache = {};

  GridRange _sel = const GridRange.single(0, 0);
  bool _editing = false;

  final _cellController = TextEditingController();
  final _formulaBarController = TextEditingController();
  final _gridFocus = FocusNode();
  final _cellFocus = FocusNode();

  final _vScroll = ScrollController();
  final _hScroll = ScrollController();

  /// Per-column widths and per-row heights, in screen pixels. Only the ones
  /// that differ from the default are held.
  final Map<int, double> _colWidths = {};
  final Map<int, double> _rowHeights = {};

  /// Which resize grip the pointer is over, so it can be shown.
  int? _hoverColGrip;
  int? _hoverRowGrip;

  /// Whether undo and redo are available, refreshed after every edit.
  bool _canUndo = false;
  bool _canRedo = false;

  /// While dragging the fill handle: how many cells past the selection the
  /// pointer currently is, and in which direction.
  bool _fillDragging = false;
  int _fillCount = 0;
  FillDirection _fillDir = FillDirection.down;

  /// Merged ranges on the current sheet, and a lookup from cell to range.
  List<SheetRange> _merges = const [];
  final Map<(int, int), SheetRange> _mergeIndex = {};

  /// AutoFilter. `_filterHeaderRow` is null when no filter is switched on.
  /// `_filterAllowed` holds, per column, the set of values still shown —
  /// a column absent from the map is unfiltered.
  int? _filterHeaderRow;
  int _filterFirstCol = 0;
  int _filterLastCol = 0;
  final Map<int, Set<String>> _filterAllowed = {};

  /// The last thing Find searched for, so F3 can repeat it.
  String _findText = '';

  /// Rows the filter is hiding, and the visible rows in display order.
  final Set<int> _hiddenRows = {};
  List<int>? _visibleRows;

  static const double _defaultRowHeight = 26;
  static const double _defaultColWidth = 104;
  static const double _gutterWidth = 52;
  static const double _minColWidth = 40;
  static const double _minRowHeight = 14;

  @override
  void initState() {
    super.initState();
    _open();
    // The FocusNode is not attached to a Focus widget until the tree is
    // built, so requesting focus inside initState silently does nothing —
    // which is exactly why no keyboard shortcut fired. Wait one frame.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _gridFocus.requestFocus();
    });
  }

  @override
  void dispose() {
    _cellController.dispose();
    _formulaBarController.dispose();
    _gridFocus.dispose();
    _cellFocus.dispose();
    _vScroll.dispose();
    _hScroll.dispose();
    _doc?.close();
    super.dispose();
  }

  double _colWidth(int c) => _colWidths[c] ?? _defaultColWidth;
  double _rowHeightOf(int r) => _rowHeights[r] ?? _defaultRowHeight;

  /// Resized rows by display position, sorted — the only rows that are not
  /// the default height.
  ///
  /// Both geometry helpers below work off this rather than walking the grid,
  /// because a sheet can be a million rows tall and only a handful of them
  /// are ever resized. Walking row by row would cost a million iterations per
  /// scroll.
  List<(int, double)> _resizedRows() {
    final out = <(int, double)>[];
    for (final e in _rowHeights.entries) {
      final d = _displayIndex(e.key);
      if (d >= 0) out.add((d, e.value));
    }
    out.sort((a, b) => a.$1.compareTo(b.$1));
    return out;
  }

  /// Screen y of the top of a display row.
  double _rowTop(int display) {
    var y = display * _defaultRowHeight;
    for (final (d, h) in _resizedRows()) {
      if (d >= display) break;
      y += h - _defaultRowHeight;
    }
    return y;
  }

  /// The display row at a screen y, the inverse of [_rowTop].
  int _rowAtY(double y) {
    var remaining = y;
    var first = 0; // first display row not yet accounted for
    for (final (d, h) in _resizedRows()) {
      final uniform = (d - first) * _defaultRowHeight;
      if (remaining < uniform) break;
      remaining -= uniform;
      first = d;
      if (remaining < h) return d;
      remaining -= h;
      first = d + 1;
    }
    return first + (remaining / _defaultRowHeight).floor();
  }

  void _open() {
    try {
      final doc = SheetDoc.open(widget.core, widget.path);
      setState(() {
        _doc = doc;
        _reindex(doc);
        _syncFormulaBar();
      });
      _gridFocus.requestFocus();
    } on DocOpError catch (e) {
      setState(() => _error = e.message);
    }
  }

  void _reindex(SheetDoc doc) {
    _cells = {for (final c in doc.data.cells) (c.row, c.col): c};
    // Cache formatting alongside values: the grid paints every visible cell
    // on each frame, and an FFI call per cell per frame would be far too slow.
    _styleCache.clear();
    for (final c in doc.data.cells) {
      final s = doc.styleOf(_sheetIndex, c.row, c.col);
      if (s.bold ||
          s.italic ||
          s.underline ||
          s.fillColor != null ||
          s.fontColor != null ||
          s.fontSize != null) {
        _styleCache[(c.row, c.col)] = s;
      }
    }

    _refreshUndoState(doc);

    // Excel stores widths in character units and heights in points; the grid
    // works in pixels. 7n+5 is the standard width conversion, and a point is
    // 96/72 of a pixel at the default scale.
    _colWidths.clear();
    for (final e in doc.colWidths(_sheetIndex).entries) {
      _colWidths[e.key] = (e.value * 7 + 5).clamp(_minColWidth, 600.0);
    }
    _rowHeights.clear();
    for (final e in doc.rowHeights(_sheetIndex).entries) {
      _rowHeights[e.key] = (e.value * 96 / 72).clamp(_minRowHeight, 400.0);
    }

    _merges = doc.merges(_sheetIndex);
    _mergeIndex.clear();
    for (final m in _merges) {
      for (var r = m.top; r <= m.bottom; r++) {
        for (var c = m.left; c <= m.right; c++) {
          _mergeIndex[(r, c)] = m;
        }
      }
    }

    _recomputeFilter();
  }

  /// The merge covering a cell, if any.
  SheetRange? _mergeAt(int r, int c) => _mergeIndex[(r, c)];

  // --- filtering -----------------------------------------------------------

  /// Recompute which rows the AutoFilter hides.
  ///
  /// A row survives only if every filtered column allows its value, which is
  /// how Excel combines filters across columns.
  void _recomputeFilter() {
    _hiddenRows.clear();
    _visibleRows = null;
    final header = _filterHeaderRow;
    if (header == null || _filterAllowed.isEmpty) return;

    final lastRow = (_info()?.rows ?? 0) - 1;
    for (var r = header + 1; r <= lastRow; r++) {
      for (final entry in _filterAllowed.entries) {
        final v = _cells[(r, entry.key)]?.text ?? '';
        if (!entry.value.contains(v)) {
          _hiddenRows.add(r);
          break;
        }
      }
    }
    if (_hiddenRows.isEmpty) return;

    _visibleRows = [
      for (var r = 0; r <= lastRow; r++)
        if (!_hiddenRows.contains(r)) r,
    ];
  }

  /// Every distinct value below the header in a column, in the order Excel
  /// shows them: numbers ascending first, then text alphabetically.
  List<String> _distinctValues(int col) {
    final header = _filterHeaderRow ?? -1;
    final lastRow = (_info()?.rows ?? 0) - 1;
    final seen = <String>{};
    for (var r = header + 1; r <= lastRow; r++) {
      seen.add(_cells[(r, col)]?.text ?? '');
    }
    final list = seen.toList()
      ..sort((a, b) {
        final na = double.tryParse(a);
        final nb = double.tryParse(b);
        if (na != null && nb != null) return na.compareTo(nb);
        if (na != null) return -1;
        if (nb != null) return 1;
        return a.toLowerCase().compareTo(b.toLowerCase());
      });
    return list;
  }

  /// Turn the AutoFilter on over the selection, or off if it is already on.
  void _toggleFilter() {
    setState(() {
      if (_filterHeaderRow != null) {
        _filterHeaderRow = null;
        _filterAllowed.clear();
        _recomputeFilter();
        return;
      }
      final info = _info();
      // A single cell means "filter the whole table", as Excel assumes.
      if (_sel.isSingle) {
        _filterHeaderRow = 0;
        _filterFirstCol = 0;
        _filterLastCol = ((info?.cols ?? 1) - 1).clamp(0, 16383);
      } else {
        _filterHeaderRow = _sel.top;
        _filterFirstCol = _sel.left;
        _filterLastCol = _sel.right;
      }
    });
    _say(_filterHeaderRow == null
        ? 'Filters off'
        : 'Filters on — click the arrow in a header to pick values');
  }

  Future<void> _showFilterMenu(int col) async {
    final values = _distinctValues(col);
    // Start from what is currently allowed; an unfiltered column allows all.
    final allowed = {..._filterAllowed[col] ?? values.toSet()};
    var query = '';

    final result = await showDialog<Set<String>?>(
      context: context,
      builder: (context) => StatefulBuilder(
        builder: (context, setLocal) {
          final shown = query.isEmpty
              ? values
              : values
                  .where((v) => v.toLowerCase().contains(query.toLowerCase()))
                  .toList();
          return AlertDialog(
            title: Text('Filter ${columnName(col)}'),
            content: SizedBox(
              width: 320,
              height: 420,
              child: Column(
                children: [
                  TextField(
                    autofocus: true,
                    decoration: const InputDecoration(
                      isDense: true,
                      prefixIcon: Icon(Icons.search, size: 18),
                      hintText: 'Search values',
                    ),
                    onChanged: (v) => setLocal(() => query = v),
                  ),
                  Row(
                    children: [
                      TextButton(
                        onPressed: () =>
                            setLocal(() => allowed.addAll(shown)),
                        child: const Text('Select all'),
                      ),
                      TextButton(
                        onPressed: () =>
                            setLocal(() => allowed.removeAll(shown)),
                        child: const Text('Clear'),
                      ),
                    ],
                  ),
                  Expanded(
                    child: ListView.builder(
                      itemCount: shown.length,
                      itemBuilder: (context, i) {
                        final v = shown[i];
                        return CheckboxListTile(
                          dense: true,
                          value: allowed.contains(v),
                          title: Text(
                            v.isEmpty ? '(Blanks)' : v,
                            overflow: TextOverflow.ellipsis,
                            style: v.isEmpty
                                ? const TextStyle(fontStyle: FontStyle.italic)
                                : null,
                          ),
                          onChanged: (on) => setLocal(() {
                            if (on ?? false) {
                              allowed.add(v);
                            } else {
                              allowed.remove(v);
                            }
                          }),
                        );
                      },
                    ),
                  ),
                ],
              ),
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.of(context).pop(values.toSet()),
                child: const Text('Show all'),
              ),
              TextButton(
                onPressed: () => Navigator.of(context).pop(null),
                child: const Text('Cancel'),
              ),
              FilledButton(
                onPressed: () => Navigator.of(context).pop(allowed),
                child: const Text('Apply'),
              ),
            ],
          );
        },
      ),
    );
    if (result == null || !mounted) return;

    setState(() {
      // A column that allows everything is not filtered — drop it, so the
      // funnel icon only marks columns that are actually narrowing the view.
      if (result.length == values.length) {
        _filterAllowed.remove(col);
      } else {
        _filterAllowed[col] = result;
      }
      _recomputeFilter();
    });
  }

  /// What the formula bar should show: the formula source if there is one,
  /// otherwise the literal value. This is the Excel behaviour — the bar shows
  /// what the cell *contains*, the grid shows what it *evaluates to*.
  String _cellSource(int r, int c) {
    final cell = _cells[(r, c)];
    if (cell == null) return '';
    if (cell.hasFormula && cell.formula.isNotEmpty) return '=${cell.formula}';
    return cell.text;
  }

  void _syncFormulaBar() {
    _formulaBarController.text = _cellSource(_sel.focusRow, _sel.focusCol);
  }

  // --- selection -----------------------------------------------------------

  void _select(int r, int c, {bool extend = false}) {
    setState(() {
      _sel = extend ? _sel.extendTo(r, c) : _sel.moveTo(r, c);
      if (!extend) _syncFormulaBar();
    });
    _scrollTo(r, c);
  }

  /// The sheet row shown at a display position, once a filter has hidden some.
  int _rowAt(int i) {
    final vis = _visibleRows;
    if (vis == null) return i;
    return i < vis.length ? vis[i] : -1;
  }

  /// Where a sheet row appears on screen, or -1 if a filter is hiding it.
  int _displayIndex(int r) {
    final vis = _visibleRows;
    if (vis == null) return r;
    return vis.indexOf(r);
  }

  /// Keep the focused cell on screen, the way arrow-key navigation must.
  void _scrollTo(int r, int c) {
    if (!_vScroll.hasClients || !_hScroll.hasClients) return;

    final display = _displayIndex(r);
    if (display < 0) return; // hidden by a filter; nothing to scroll to
    final top = _rowTop(display);
    final bottom = top + _rowHeightOf(r);
    final viewTop = _vScroll.offset;
    final viewBottom = viewTop + _vScroll.position.viewportDimension;
    if (top < viewTop) {
      _vScroll.jumpTo(top);
    } else if (bottom > viewBottom) {
      _vScroll.jumpTo(bottom - _vScroll.position.viewportDimension);
    }

    var x = 0.0;
    for (var i = 0; i < c; i++) {
      x += _colWidth(i);
    }
    final right = x + _colWidth(c);
    final viewLeft = _hScroll.offset;
    final viewRight = viewLeft + _hScroll.position.viewportDimension;
    if (x < viewLeft) {
      _hScroll.jumpTo(x);
    } else if (right > viewRight) {
      _hScroll.jumpTo(right - _hScroll.position.viewportDimension);
    }
  }

  /// Ctrl+arrow: jump to the edge of the contiguous data block, as Excel does.
  (int, int) _jump(int r, int c, int dr, int dc) {
    var rr = r;
    var cc = c;
    bool occupied(int a, int b) => (_cells[(a, b)]?.text ?? '').isNotEmpty;
    final startOccupied = occupied(rr, cc);

    for (var step = 0; step < 5000; step++) {
      final nr = rr + dr;
      final nc = cc + dc;
      if (nr < 0 || nc < 0 || nr > 1048575 || nc > 16383) break;
      if (startOccupied) {
        // Run to the last filled cell before a gap.
        if (!occupied(nr, nc)) break;
      } else {
        // Run to the first filled cell.
        rr = nr;
        cc = nc;
        if (occupied(rr, cc)) return (rr, cc);
        continue;
      }
      rr = nr;
      cc = nc;
    }
    return (rr, cc);
  }

  // --- editing -------------------------------------------------------------

  void _beginEdit({String? seed}) {
    final r = _sel.focusRow;
    final c = _sel.focusCol;
    _cellController.text = seed ?? _cellSource(r, c);
    _cellController.selection = TextSelection.collapsed(
      offset: _cellController.text.length,
    );
    setState(() => _editing = true);
    // The TextField does not exist until the frame after `_editing` flips, and
    // requesting focus on a node that is not yet attached to the tree silently
    // does nothing. Waiting a frame is what actually moves the caret into the
    // cell; without it the grid keeps focus and swallows every keystroke.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && _editing) _cellFocus.requestFocus();
    });
  }

  void _cancelEdit() {
    setState(() => _editing = false);
    _syncFormulaBar();
    _gridFocus.requestFocus();
  }

  void _commit(String text, {int moveRow = 0, int moveCol = 0}) {
    final doc = _doc;
    if (doc == null) return;

    final r = _sel.focusRow;
    final c = _sel.focusCol;
    final existing = _cellSource(r, c);

    if (text != existing) {
      try {
        doc.setCell(_sheetIndex, r, c, text);
        setState(() {
          _dirty = true;
          _reindex(doc);
        });
      } on DocOpError catch (e) {
        _say(e.message);
      }
    }

    setState(() => _editing = false);
    if (moveRow != 0 || moveCol != 0) {
      _select(
        (r + moveRow).clamp(0, 1048575),
        (c + moveCol).clamp(0, 16383),
      );
    } else {
      _syncFormulaBar();
    }
    _gridFocus.requestFocus();
  }

  void _clearSelection() {
    final doc = _doc;
    if (doc == null) return;
    var changed = false;
    for (var r = _sel.top; r <= _sel.bottom; r++) {
      for (var c = _sel.left; c <= _sel.right; c++) {
        if ((_cells[(r, c)]?.text ?? '').isEmpty &&
            !(_cells[(r, c)]?.hasFormula ?? false)) {
          continue;
        }
        try {
          doc.setCell(_sheetIndex, r, c, '');
          changed = true;
        } on DocOpError {
          // A cell outside the grid cannot be cleared; skip rather than abort.
        }
      }
    }
    if (changed) {
      setState(() {
        _dirty = true;
        _reindex(doc);
        _syncFormulaBar();
      });
    }
  }

  Future<void> _copySelection() async {
    // TSV is what Excel puts on the clipboard, so this pastes straight into it.
    final rows = <String>[];
    for (var r = _sel.top; r <= _sel.bottom; r++) {
      final cols = <String>[];
      for (var c = _sel.left; c <= _sel.right; c++) {
        cols.add(_cells[(r, c)]?.text ?? '');
      }
      rows.add(cols.join('\t'));
    }
    await Clipboard.setData(ClipboardData(text: rows.join('\n')));
    _say('Copied ${_sel.cellCount} cell${_sel.cellCount == 1 ? '' : 's'}');
  }

  Future<void> _paste() async {
    final doc = _doc;
    if (doc == null) return;
    final data = await Clipboard.getData(Clipboard.kTextPlain);
    final text = data?.text;
    if (text == null || text.isEmpty) return;

    final rows = text.replaceAll('\r\n', '\n').split('\n');
    var changed = false;
    for (var i = 0; i < rows.length; i++) {
      if (rows[i].isEmpty && i == rows.length - 1) break; // trailing newline
      final cols = rows[i].split('\t');
      for (var j = 0; j < cols.length; j++) {
        try {
          doc.setCell(_sheetIndex, _sel.top + i, _sel.left + j, cols[j]);
          changed = true;
        } on DocOpError {
          // Past the grid edge; stop filling this row.
        }
      }
    }
    if (changed) {
      setState(() {
        _dirty = true;
        _reindex(doc);
        _syncFormulaBar();
      });
    }
  }

  // --- keyboard ------------------------------------------------------------

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }

    // While a cell is being edited, every key belongs to the text field and
    // this handler must keep its hands off.
    //
    // This node is an ANCESTOR of the editing TextField, and Flutter walks key
    // events from the focused node up through its ancestors until one claims
    // them. A TextField takes printable characters over the text-input
    // channel, not as key events, so it reports them unhandled and they
    // arrive here — where, without this guard, the printable-character branch
    // below restarted the edit with just that one character. That is why
    // typing replaced instead of appending. Backspace had the same shape: it
    // reached the Delete branch and cleared the selection rather than
    // deleting a character. Escape and Tab are handled by the cell's own
    // Focus, which sits below the field and so sees them first.
    if (_editing) {
      return KeyEventResult.ignored;
    }

    final keys = HardwareKeyboard.instance;
    final ctrl = keys.isControlPressed || keys.isMetaPressed;
    final shift = keys.isShiftPressed;
    final k = event.logicalKey;

    int dr = 0, dc = 0;
    if (k == LogicalKeyboardKey.arrowUp) {
      dr = -1;
    } else if (k == LogicalKeyboardKey.arrowDown) {
      dr = 1;
    } else if (k == LogicalKeyboardKey.arrowLeft) {
      dc = -1;
    } else if (k == LogicalKeyboardKey.arrowRight) {
      dc = 1;
    }

    if (dr != 0 || dc != 0) {
      final r = _sel.focusRow;
      final c = _sel.focusCol;
      late int nr;
      late int nc;
      if (ctrl) {
        (nr, nc) = _jump(r, c, dr, dc);
      } else {
        nr = (r + dr).clamp(0, 1048575);
        nc = (c + dc).clamp(0, 16383);
      }
      _select(nr, nc, extend: shift);
      return KeyEventResult.handled;
    }

    if (k == LogicalKeyboardKey.enter || k == LogicalKeyboardKey.numpadEnter) {
      _select(
        (_sel.focusRow + (shift ? -1 : 1)).clamp(0, 1048575),
        _sel.focusCol,
      );
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.tab) {
      _select(
        _sel.focusRow,
        (_sel.focusCol + (shift ? -1 : 1)).clamp(0, 16383),
      );
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.f2) {
      _beginEdit();
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.delete || k == LogicalKeyboardKey.backspace) {
      _clearSelection();
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.home) {
      _select(ctrl ? 0 : _sel.focusRow, 0, extend: shift);
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.pageDown) {
      _select((_sel.focusRow + 20).clamp(0, 1048575), _sel.focusCol, extend: shift);
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.pageUp) {
      _select((_sel.focusRow - 20).clamp(0, 1048575), _sel.focusCol, extend: shift);
      return KeyEventResult.handled;
    }

    if (ctrl && k == LogicalKeyboardKey.keyC) {
      _copySelection();
      return KeyEventResult.handled;
    }
    if (ctrl && k == LogicalKeyboardKey.keyV) {
      _paste();
      return KeyEventResult.handled;
    }
    if (ctrl && k == LogicalKeyboardKey.keyA) {
      final info = _info();
      setState(() {
        _sel = GridRange(0, 0, (info?.rows ?? 1) - 1, (info?.cols ?? 1) - 1);
      });
      return KeyEventResult.handled;
    }
    if (ctrl && k == LogicalKeyboardKey.keyS) {
      if (_dirty) _save();
      return KeyEventResult.handled;
    }
    if (ctrl && k == LogicalKeyboardKey.keyB) {
      _toggleBold();
      return KeyEventResult.handled;
    }
    if (ctrl && k == LogicalKeyboardKey.keyI) {
      _toggleItalic();
      return KeyEventResult.handled;
    }
    if (ctrl && k == LogicalKeyboardKey.keyU) {
      _toggleUnderline();
      return KeyEventResult.handled;
    }
    if (ctrl && k == LogicalKeyboardKey.keyZ) {
      // Ctrl+Shift+Z is the other redo binding people reach for.
      if (shift) {
        _redo();
      } else {
        _undo();
      }
      return KeyEventResult.handled;
    }
    if (ctrl && k == LogicalKeyboardKey.keyY) {
      _redo();
      return KeyEventResult.handled;
    }
    if (ctrl && k == LogicalKeyboardKey.keyF) {
      _showFind();
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.f3) {
      // Excel repeats the last search on F3, backwards with Shift.
      if (_findText.isEmpty) {
        _showFind();
      } else {
        _findNext(backwards: shift);
      }
      return KeyEventResult.handled;
    }
    if (ctrl && k == LogicalKeyboardKey.keyD) {
      // Ctrl+D fills down from the top row of the selection, as in Excel.
      _fillFromSelection(FillDirection.down);
      return KeyEventResult.handled;
    }
    if (ctrl && k == LogicalKeyboardKey.keyR) {
      _fillFromSelection(FillDirection.right);
      return KeyEventResult.handled;
    }

    // A printable character starts editing and replaces the cell, exactly as
    // typing over a selected cell does in Excel.
    final ch = event.character;
    if (!ctrl && ch != null && ch.isNotEmpty && ch.codeUnitAt(0) >= 32) {
      _beginEdit(seed: ch);
      return KeyEventResult.handled;
    }

    return KeyEventResult.ignored;
  }

  // --- fill handle ---------------------------------------------------------

  /// Work out how far, and in which direction, a fill-handle drag has gone.
  ///
  /// Excel commits to one axis: whichever the pointer has travelled further
  /// along wins, so a slightly diagonal drag still does the obvious thing.
  void _updateFillDrag(Offset delta) {
    // Horizontal distance is measured against the columns actually to the
    // right of the selection, not a nominal width, so a drag over resized
    // columns still lands where the pointer is.
    var cols = 0;
    var travelled = 0.0;
    final sign = delta.dx < 0 ? -1 : 1;
    while (cols < 256) {
      final next = _colWidth(
        (sign > 0 ? _sel.right + cols + 1 : _sel.left - cols - 1).clamp(0, 16383),
      );
      if (travelled + next / 2 > delta.dx.abs()) break;
      travelled += next;
      cols++;
    }
    cols *= sign;
    final rows = (delta.dy / _defaultRowHeight).round();

    late FillDirection dir;
    late int count;
    if (rows.abs() >= cols.abs()) {
      dir = rows >= 0 ? FillDirection.down : FillDirection.up;
      count = rows.abs();
    } else {
      dir = cols >= 0 ? FillDirection.right : FillDirection.left;
      count = cols.abs();
    }
    if (dir != _fillDir || count != _fillCount) {
      setState(() {
        _fillDir = dir;
        _fillCount = count;
      });
    }
  }

  void _commitFillDrag() {
    final doc = _doc;
    final count = _fillCount;
    setState(() {
      _fillDragging = false;
      _fillCount = 0;
    });
    if (doc == null || count == 0) return;

    try {
      doc.autofill(_sheetIndex, _sel.top, _sel.left, _sel.bottom, _sel.right,
          count, _fillDir);
      setState(() {
        _dirty = true;
        _reindex(doc);
        // Grow the selection over what was just filled, as Excel does.
        switch (_fillDir) {
          case FillDirection.down:
            _sel = GridRange(_sel.top, _sel.left, _sel.bottom + count, _sel.right);
          case FillDirection.up:
            _sel = GridRange(_sel.bottom, _sel.right,
                (_sel.top - count).clamp(0, 1048575), _sel.left);
          case FillDirection.right:
            _sel = GridRange(_sel.top, _sel.left, _sel.bottom, _sel.right + count);
          case FillDirection.left:
            _sel = GridRange(_sel.bottom, _sel.right, _sel.top,
                (_sel.left - count).clamp(0, 16383));
        }
        _syncFormulaBar();
      });
      _gridFocus.requestFocus();
    } on DocOpError catch (e) {
      _say(e.message);
    }
  }

  /// Ctrl+D / Ctrl+R: fill the selection from its first row or column.
  ///
  /// The source is the leading edge, the destination is the rest of the
  /// selection — no dragging involved.
  void _fillFromSelection(FillDirection dir) {
    final doc = _doc;
    if (doc == null) return;

    final int count;
    final int top, left, bottom, right;
    switch (dir) {
      case FillDirection.down:
        count = _sel.bottom - _sel.top;
        (top, left, bottom, right) = (_sel.top, _sel.left, _sel.top, _sel.right);
      case FillDirection.right:
        count = _sel.right - _sel.left;
        (top, left, bottom, right) = (_sel.top, _sel.left, _sel.bottom, _sel.left);
      case FillDirection.up:
      case FillDirection.left:
        // Not something Excel binds to a key; the handle covers these.
        return;
    }
    if (count <= 0) return;

    try {
      doc.autofill(_sheetIndex, top, left, bottom, right, count, dir);
      setState(() {
        _dirty = true;
        _reindex(doc);
        _syncFormulaBar();
      });
    } on DocOpError catch (e) {
      _say(e.message);
    }
  }

  /// The cells a fill drag would write, for the preview outline.
  bool _inFillPreview(int r, int c) {
    if (!_fillDragging || _fillCount == 0) return false;
    switch (_fillDir) {
      case FillDirection.down:
        return c >= _sel.left &&
            c <= _sel.right &&
            r > _sel.bottom &&
            r <= _sel.bottom + _fillCount;
      case FillDirection.up:
        return c >= _sel.left &&
            c <= _sel.right &&
            r < _sel.top &&
            r >= _sel.top - _fillCount;
      case FillDirection.right:
        return r >= _sel.top &&
            r <= _sel.bottom &&
            c > _sel.right &&
            c <= _sel.right + _fillCount;
      case FillDirection.left:
        return r >= _sel.top &&
            r <= _sel.bottom &&
            c < _sel.left &&
            c >= _sel.left - _fillCount;
    }
  }

  // --- undo ----------------------------------------------------------------

  /// Pull the undo/redo availability out of the core after every change.
  void _refreshUndoState(SheetDoc doc) {
    final (canUndo, canRedo) = doc.undoState();
    _canUndo = canUndo;
    _canRedo = canRedo;
  }

  void _undo() {
    final doc = _doc;
    if (doc == null) return;
    try {
      if (!doc.undo(_sheetIndex)) {
        _say('Nothing to undo');
        return;
      }
      setState(() {
        _dirty = true;
        _editing = false;
        _reindex(doc);
        _syncFormulaBar();
      });
      _gridFocus.requestFocus();
    } on DocOpError catch (e) {
      _say(e.message);
    }
  }

  void _redo() {
    final doc = _doc;
    if (doc == null) return;
    try {
      if (!doc.redo(_sheetIndex)) {
        _say('Nothing to redo');
        return;
      }
      setState(() {
        _dirty = true;
        _editing = false;
        _reindex(doc);
        _syncFormulaBar();
      });
      _gridFocus.requestFocus();
    } on DocOpError catch (e) {
      _say(e.message);
    }
  }

  // --- find ----------------------------------------------------------------

  /// Move the selection to the next cell containing `_findText`.
  ///
  /// Scans in reading order from just after the focused cell and wraps around,
  /// which is what Find Next does in Excel — including landing back where it
  /// started when there is only one match.
  void _findNext({bool backwards = false}) {
    final needle = _findText.toLowerCase();
    if (needle.isEmpty) return;

    // Sorting the populated cells once gives a stable order to walk, and the
    // sheet only ever holds the cells that actually have content.
    final ordered = _cells.keys.toList()
      ..sort((a, b) => a.$1 != b.$1 ? a.$1.compareTo(b.$1) : a.$2.compareTo(b.$2));
    if (ordered.isEmpty) {
      _say('Nothing to search');
      return;
    }

    final from = (_sel.focusRow, _sel.focusCol);
    var start = ordered.indexWhere(
      (k) => k.$1 > from.$1 || (k.$1 == from.$1 && k.$2 >= from.$2),
    );
    if (start < 0) start = 0;

    final step = backwards ? -1 : 1;
    // Start one past the current cell so Find Next actually advances.
    var i = start + (backwards ? -1 : (ordered[start] == from ? 1 : 0));

    for (var n = 0; n < ordered.length; n++) {
      final at = (i + ordered.length * 2) % ordered.length;
      final key = ordered[at];
      final text = _cells[key]?.text ?? '';
      if (text.toLowerCase().contains(needle)) {
        _select(key.$1, key.$2);
        _gridFocus.requestFocus();
        return;
      }
      i += step;
    }
    _say('No cell contains "$_findText"');
  }

  Future<void> _showFind() async {
    final controller = TextEditingController(text: _findText);
    final entered = await showDialog<String>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Find'),
        content: SizedBox(
          width: 320,
          child: TextField(
            controller: controller,
            autofocus: true,
            decoration: const InputDecoration(
              isDense: true,
              prefixIcon: Icon(Icons.search, size: 18),
              hintText: 'Text to find',
              helperText: 'F3 finds the next one',
            ),
            onSubmitted: (v) => Navigator.of(context).pop(v),
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(controller.text),
            child: const Text('Find next'),
          ),
        ],
      ),
    );
    controller.dispose();
    if (entered == null || !mounted) return;
    _findText = entered;
    _findNext();
  }

  // --- formatting ----------------------------------------------------------

  /// Formatting of the focused cell — what the toolbar shows as pressed.
  SheetStyle get _focusStyle =>
      _styleCache[(_sel.focusRow, _sel.focusCol)] ?? const SheetStyle();

  /// Apply a change to every cell in the selection.
  ///
  /// The change is computed per cell from that cell's own style, so turning
  /// bold on over a mixed selection does not flatten everything else.
  void _restyle(SheetStyle Function(SheetStyle) change) {
    final doc = _doc;
    if (doc == null) return;
    try {
      for (var r = _sel.top; r <= _sel.bottom; r++) {
        for (var c = _sel.left; c <= _sel.right; c++) {
          final current = _styleCache[(r, c)] ?? const SheetStyle();
          doc.setStyle(_sheetIndex, r, c, r, c, change(current));
        }
      }
      setState(() {
        _dirty = true;
        _reindex(doc);
      });
      _gridFocus.requestFocus();
    } on DocOpError catch (e) {
      _say(e.message);
    }
  }

  /// Toggle a boolean attribute across the selection.
  ///
  /// Excel's rule: if the focused cell has it, the whole selection loses it;
  /// otherwise the whole selection gains it. That is what makes a second click
  /// on Bold undo the first.
  void _toggleBold() {
    final on = !_focusStyle.bold;
    _restyle((s) => s.copyWith(bold: on));
  }

  void _toggleItalic() {
    final on = !_focusStyle.italic;
    _restyle((s) => s.copyWith(italic: on));
  }

  void _toggleUnderline() {
    final on = !_focusStyle.underline;
    _restyle((s) => s.copyWith(underline: on));
  }

  void _toggleWrap() {
    final on = !_focusStyle.wrap;
    _restyle((s) => s.copyWith(wrap: on));
  }

  void _setAlign(CellAlign a) {
    // Clicking the alignment you already have clears it, back to the default
    // of numbers right and text left.
    final next = _focusStyle.align == a ? CellAlign.none : a;
    _restyle((s) => s.copyWith(align: next));
  }

  void _setFontSize(double pt) => _restyle((s) => s.copyWith(fontSize: pt));

  void _setFontColor(int? rgb) => _restyle(
        (s) => rgb == null
            ? s.copyWith(clearFontColor: true)
            : s.copyWith(fontColor: rgb),
      );

  void _setFillColor(int? rgb) => _restyle(
        (s) => rgb == null
            ? s.copyWith(clearFillColor: true)
            : s.copyWith(fillColor: rgb),
      );

  // --- merge ---------------------------------------------------------------

  void _mergeOrSplit() {
    final doc = _doc;
    if (doc == null) return;

    final existing = _mergeAt(_sel.focusRow, _sel.focusCol);
    try {
      if (existing != null) {
        doc.unmerge(_sheetIndex, _sel.focusRow, _sel.focusCol);
      } else {
        if (_sel.isSingle) {
          _say('Select two or more cells to merge');
          return;
        }
        // Excel warns that only the top-left value survives. Values are not
        // actually discarded here — the core keeps them — but the grid will
        // stop showing the covered ones, so say so.
        final covered = _sel.cellCount - 1;
        var occupied = 0;
        for (var r = _sel.top; r <= _sel.bottom; r++) {
          for (var c = _sel.left; c <= _sel.right; c++) {
            if (r == _sel.top && c == _sel.left) continue;
            if ((_cells[(r, c)]?.text ?? '').isNotEmpty) occupied++;
          }
        }
        doc.mergeCells(_sheetIndex, _sel.top, _sel.left, _sel.bottom, _sel.right);
        if (occupied > 0) {
          _say('Merged — $occupied of $covered covered cells still hold values, '
              'hidden behind the merge');
        }
      }
      setState(() {
        _dirty = true;
        _reindex(doc);
      });
      _gridFocus.requestFocus();
    } on DocOpError catch (e) {
      _say(e.message);
    }
  }

  // --- sort ----------------------------------------------------------------

  /// Sort by the selection's left column.
  ///
  /// A single selected cell means "sort the table around me", which is what
  /// Excel does: grow to the contiguous block of data and treat a text row
  /// above numbers as a header.
  void _sort({required bool ascending}) {
    final doc = _doc;
    if (doc == null) return;

    var top = _sel.top;
    var left = _sel.left;
    var bottom = _sel.bottom;
    var right = _sel.right;
    final keyCol = _sel.focusCol;

    if (_sel.isSingle) {
      final info = _info();
      top = 0;
      left = 0;
      bottom = ((info?.rows ?? 1) - 1).clamp(0, 1048575);
      right = ((info?.cols ?? 1) - 1).clamp(0, 16383);
    }
    if (bottom <= top) {
      _say('Nothing to sort');
      return;
    }

    // Header heuristic: a non-numeric first row over a numeric second row.
    final first = _cells[(top, keyCol)]?.text ?? '';
    final second = _cells[(top + 1, keyCol)]?.text ?? '';
    final hasHeader = _filterHeaderRow == top ||
        (first.isNotEmpty &&
            double.tryParse(first) == null &&
            double.tryParse(second) != null);

    try {
      doc.sort(_sheetIndex, top, left, bottom, right, keyCol,
          ascending: ascending, hasHeader: hasHeader);
      setState(() {
        _dirty = true;
        _reindex(doc);
        _syncFormulaBar();
      });
      _gridFocus.requestFocus();
      _say('Sorted by ${columnName(keyCol)} '
          '${ascending ? 'A to Z' : 'Z to A'}'
          '${hasHeader ? ', keeping the header row' : ''}');
    } on DocOpError catch (e) {
      _say(e.message);
    }
  }

  // --- save ----------------------------------------------------------------

  Future<void> _save() async {
    final doc = _doc;
    if (doc == null) return;

    final warning = doc.warning();
    if (warning != null) {
      final ok = await showDialog<bool>(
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
      if (ok != true) return;
    }

    final location = await getSaveLocation(
      suggestedName: widget.fileName.replaceFirst(
        RegExp(r'\.xlsx$', caseSensitive: false),
        ' (edited).xlsx',
      ),
      acceptedTypeGroups: const [
        XTypeGroup(label: 'Excel workbook', extensions: ['xlsx']),
      ],
    );
    if (location == null) return;

    try {
      doc.saveAs(location.path);
      setState(() => _dirty = false);
      _say('Saved to ${location.path}');
    } on DocOpError catch (e) {
      _say('Could not save — ${e.message}');
    }
  }

  void _say(String m) {
    if (!mounted) return;
    ScaffoldMessenger.of(context)
      ..clearSnackBars()
      ..showSnackBar(SnackBar(content: Text(m)));
  }

  SheetInfo? _info() {
    final sheets = _doc?.data.sheets ?? const <SheetInfo>[];
    return _sheetIndex < sheets.length ? sheets[_sheetIndex] : null;
  }

  void _selectSheet(int index) {
    final doc = _doc;
    if (doc == null) return;
    doc.selectSheet(index);
    setState(() {
      _sheetIndex = index;
      _sel = const GridRange.single(0, 0);
      _editing = false;
      _reindex(doc);
      _syncFormulaBar();
    });
  }

  // --- build ---------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final doc = _doc;
    final sheets = doc?.data.sheets ?? const <SheetInfo>[];

    return Scaffold(
      appBar: AppBar(
        title: Text(widget.fileName, overflow: TextOverflow.ellipsis),
        actions: [
          IconButton(
            tooltip: 'Copy  (Ctrl+C)',
            onPressed: doc == null ? null : _copySelection,
            icon: const Icon(Icons.copy_outlined),
          ),
          IconButton(
            tooltip: 'Paste  (Ctrl+V)',
            onPressed: doc == null ? null : _paste,
            icon: const Icon(Icons.paste_outlined),
          ),
          IconButton(
            tooltip: 'Save a copy  (Ctrl+S)',
            onPressed: doc == null || !_dirty ? null : _save,
            icon: const Icon(Icons.save_outlined),
          ),
        ],
      ),
      body: _error != null
          ? Center(
              child: Padding(
                padding: const EdgeInsets.all(32),
                child: Text(_error!, style: theme.textTheme.titleMedium),
              ),
            )
          : doc == null
              ? const Center(child: CircularProgressIndicator())
              : Column(
                  children: [
                    _toolbar(theme),
                    _formulaBar(theme),
                    Expanded(child: _gridArea(theme)),
                    if (sheets.length > 1) _sheetTabs(theme, sheets),
                  ],
                ),
      bottomNavigationBar: doc == null ? null : _statusBar(theme, sheets),
    );
  }

  /// The ribbon above the formula bar.
  ///
  /// Every control here does something today — nothing is decorative. The
  /// order follows Excel's Home tab, because that is where hands go looking:
  /// clipboard, font, alignment, then the data tools.
  Widget _toolbar(ThemeData theme) {
    Widget divider() => Container(
          width: 1,
          height: 22,
          margin: const EdgeInsets.symmetric(horizontal: 5),
          color: theme.dividerColor,
        );

    Widget button(
      IconData icon,
      String tip,
      VoidCallback? onTap, {
      bool active = false,
    }) =>
        IconButton(
          icon: Icon(icon, size: 18),
          tooltip: tip,
          onPressed: onTap,
          isSelected: active,
          visualDensity: VisualDensity.compact,
          constraints: const BoxConstraints(minWidth: 32, minHeight: 32),
          padding: EdgeInsets.zero,
          style: active
              ? IconButton.styleFrom(
                  backgroundColor: theme.colorScheme.primaryContainer,
                  foregroundColor: theme.colorScheme.onPrimaryContainer,
                )
              : null,
        );

    final ready = _doc != null;
    final s = _focusStyle;
    final merged = _mergeAt(_sel.focusRow, _sel.focusCol) != null;

    return Container(
      height: 40,
      decoration: BoxDecoration(
        color: theme.colorScheme.surfaceContainerLow,
        border: Border(bottom: BorderSide(color: theme.dividerColor)),
      ),
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: Row(
          children: [
            const SizedBox(width: 6),

            // Clipboard and file.
            button(Icons.save_outlined, 'Save a copy  (Ctrl+S)',
                ready && _dirty ? _save : null),
            button(Icons.undo, 'Undo  (Ctrl+Z)',
                ready && _canUndo ? _undo : null),
            button(Icons.redo, 'Redo  (Ctrl+Y)',
                ready && _canRedo ? _redo : null),
            button(Icons.copy_outlined, 'Copy  (Ctrl+C)',
                ready ? _copySelection : null),
            button(Icons.paste_outlined, 'Paste  (Ctrl+V)', ready ? _paste : null),
            button(Icons.backspace_outlined, 'Clear contents  (Delete)',
                ready ? _clearSelection : null),
            divider(),

            // Font.
            _fontSizeField(theme, ready),
            const SizedBox(width: 4),
            button(Icons.format_bold, 'Bold  (Ctrl+B)', ready ? _toggleBold : null,
                active: s.bold),
            button(Icons.format_italic, 'Italic  (Ctrl+I)',
                ready ? _toggleItalic : null,
                active: s.italic),
            button(Icons.format_underlined, 'Underline  (Ctrl+U)',
                ready ? _toggleUnderline : null,
                active: s.underline),
            _colorButton(
              theme,
              icon: Icons.format_color_text,
              tip: 'Font colour',
              swatch: s.fontColor,
              enabled: ready,
              onPick: _setFontColor,
              clearLabel: 'Automatic',
            ),
            _colorButton(
              theme,
              icon: Icons.format_color_fill,
              tip: 'Fill colour',
              swatch: s.fillColor,
              enabled: ready,
              onPick: _setFillColor,
              clearLabel: 'No fill',
            ),
            divider(),

            // Alignment and merge.
            button(Icons.format_align_left, 'Align left',
                ready ? () => _setAlign(CellAlign.left) : null,
                active: s.align == CellAlign.left),
            button(Icons.format_align_center, 'Align centre',
                ready ? () => _setAlign(CellAlign.center) : null,
                active: s.align == CellAlign.center),
            button(Icons.format_align_right, 'Align right',
                ready ? () => _setAlign(CellAlign.right) : null,
                active: s.align == CellAlign.right),
            button(Icons.wrap_text, 'Wrap text', ready ? _toggleWrap : null,
                active: s.wrap),
            button(
              merged ? Icons.call_split : Icons.join_full,
              merged ? 'Unmerge cells' : 'Merge cells',
              ready ? _mergeOrSplit : null,
              active: merged,
            ),
            divider(),

            // Data.
            button(Icons.functions, 'AutoSum the selection',
                ready ? _insertSum : null),
            button(Icons.arrow_downward, 'Sort A to Z',
                ready ? () => _sort(ascending: true) : null),
            button(Icons.arrow_upward, 'Sort Z to A',
                ready ? () => _sort(ascending: false) : null),
            button(
              Icons.filter_alt_outlined,
              _filterHeaderRow == null ? 'Turn on filters' : 'Turn off filters',
              ready ? _toggleFilter : null,
              active: _filterHeaderRow != null,
            ),
            divider(),

            // View.
            button(Icons.edit_outlined, 'Edit cell  (F2)',
                ready ? _beginEdit : null),
            button(Icons.width_normal, 'Fit column to contents',
                ready ? () => _autoFit(_sel.focusCol) : null),
            button(Icons.search, 'Find  (Ctrl+F)', ready ? _showFind : null),
            button(Icons.select_all, 'Select all  (Ctrl+A)',
                ready ? _selectAll : null),
            const SizedBox(width: 12),
          ],
        ),
      ),
    );
  }

  /// Font size, editable like Excel's box rather than a fixed dropdown.
  Widget _fontSizeField(ThemeData theme, bool ready) {
    const sizes = [8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 36.0, 48.0, 72.0];
    final current = _focusStyle.fontSize ?? 11.0;
    return SizedBox(
      width: 62,
      height: 30,
      child: DropdownButtonFormField<double>(
        initialValue: sizes.contains(current) ? current : null,
        isDense: true,
        decoration: InputDecoration(
          isDense: true,
          contentPadding: const EdgeInsets.symmetric(horizontal: 6, vertical: 4),
          border: OutlineInputBorder(borderRadius: BorderRadius.circular(3)),
          hintText: current.toStringAsFixed(0),
        ),
        style: theme.textTheme.bodySmall,
        items: [
          for (final z in sizes)
            DropdownMenuItem(value: z, child: Text(z.toStringAsFixed(0))),
        ],
        onChanged: ready ? (v) => v == null ? null : _setFontSize(v) : null,
      ),
    );
  }

  /// A colour button with Excel's palette underneath it.
  Widget _colorButton(
    ThemeData theme, {
    required IconData icon,
    required String tip,
    required int? swatch,
    required bool enabled,
    required void Function(int?) onPick,
    required String clearLabel,
  }) {
    // The standard-colours row plus a few greys, which is what people reach
    // for; a full colour wheel is a later job.
    const palette = <int>[
      0xC00000, 0xFF0000, 0xFFC000, 0xFFFF00, 0x92D050, 0x00B050,
      0x00B0F0, 0x0070C0, 0x002060, 0x7030A0,
      0x000000, 0x404040, 0x808080, 0xBFBFBF, 0xD9D9D9, 0xFFFFFF,
    ];

    return Tooltip(
      message: tip,
      child: SizedBox(
        width: 34,
        height: 34,
        child: PopupMenuButton<int>(
          enabled: enabled,
          tooltip: '',
          padding: EdgeInsets.zero,
          position: PopupMenuPosition.under,
          itemBuilder: (context) => [
            PopupMenuItem(
              value: -1,
              height: 36,
              child: Row(
                children: [
                  const Icon(Icons.format_color_reset, size: 16),
                  const SizedBox(width: 8),
                  Text(clearLabel),
                ],
              ),
            ),
            PopupMenuItem(
              enabled: false,
              height: 96,
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
              child: SizedBox(
                width: 200,
                child: Wrap(
                  spacing: 4,
                  runSpacing: 4,
                  children: [
                    for (final rgb in palette)
                      InkWell(
                        onTap: () {
                          Navigator.of(context).pop();
                          onPick(rgb);
                        },
                        child: Container(
                          width: 20,
                          height: 20,
                          decoration: BoxDecoration(
                            color: Color(0xFF000000 | rgb),
                            border: Border.all(
                              color: rgb == swatch
                                  ? theme.colorScheme.primary
                                  : theme.dividerColor,
                              width: rgb == swatch ? 2 : 1,
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            ),
          ],
          onSelected: (v) => onPick(v == -1 ? null : v),
          child: Column(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              Icon(icon, size: 18),
              Container(
                width: 18,
                height: 3,
                margin: const EdgeInsets.only(top: 1),
                color: swatch == null
                    ? theme.colorScheme.outlineVariant
                    : Color(0xFF000000 | swatch),
              ),
            ],
          ),
        ),
      ),
    );
  }

  void _selectAll() {
    final info = _info();
    setState(() {
      _sel = GridRange(0, 0, (info?.rows ?? 1) - 1, (info?.cols ?? 1) - 1);
    });
    _gridFocus.requestFocus();
  }

  /// AutoSum: put =SUM(range) directly below the selected column of numbers,
  /// which is the single most-used button in Excel.
  void _insertSum() {
    final doc = _doc;
    if (doc == null) return;
    final col = _sel.left;
    final from = _sel.top;
    final to = _sel.bottom;
    final target = to + 1;
    final range = '${columnName(col)}${from + 1}:${columnName(col)}${to + 1}';
    try {
      doc.setCell(_sheetIndex, target, col, '=SUM($range)');
      setState(() {
        _dirty = true;
        _reindex(doc);
        _sel = GridRange.single(target, col);
        _syncFormulaBar();
      });
      _gridFocus.requestFocus();
    } on DocOpError catch (e) {
      _say(e.message);
    }
  }

  Widget _formulaBar(ThemeData theme) {
    final ref = _sel.isSingle
        ? '${columnName(_sel.focusCol)}${_sel.focusRow + 1}'
        : '${_sel.bottom - _sel.top + 1}R x ${_sel.right - _sel.left + 1}C';

    return Container(
      decoration: BoxDecoration(
        border: Border(bottom: BorderSide(color: theme.dividerColor)),
      ),
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
      child: Row(
        children: [
          Container(
            width: 92,
            alignment: Alignment.center,
            padding: const EdgeInsets.symmetric(vertical: 4),
            decoration: BoxDecoration(
              border: Border.all(color: theme.dividerColor),
              borderRadius: BorderRadius.circular(3),
            ),
            child: Text(ref, style: theme.textTheme.labelMedium),
          ),
          const SizedBox(width: 8),
          Icon(Icons.functions, size: 16, color: theme.colorScheme.outline),
          const SizedBox(width: 8),
          Expanded(
            child: TextField(
              controller: _formulaBarController,
              style: theme.textTheme.bodyMedium,
              decoration: const InputDecoration(
                isDense: true,
                border: InputBorder.none,
                hintText: 'Value or =formula',
              ),
              onSubmitted: (v) => _commit(v, moveRow: 1),
            ),
          ),
        ],
      ),
    );
  }

  Widget _gridArea(ThemeData theme) {
    final info = _info();
    // With a filter on, the grid shows exactly the rows that survive it;
    // otherwise it runs past the data so there is always somewhere to type.
    final rows = _visibleRows?.length ??
        ((info?.rows ?? 0) + 30).clamp(40, 1048576);
    final cols = ((info?.cols ?? 0) + 6).clamp(12, 16384);

    var totalWidth = 0.0;
    for (var c = 0; c < cols; c++) {
      totalWidth += _colWidth(c);
    }

    return Focus(
      focusNode: _gridFocus,
      autofocus: true,
      onKeyEvent: _onKey,
      child: GestureDetector(
        // Clicking anywhere in the grid returns keyboard focus to it.
        onTap: () => _gridFocus.requestFocus(),
        child: Scrollbar(
          controller: _hScroll,
          child: SingleChildScrollView(
            controller: _hScroll,
            scrollDirection: Axis.horizontal,
            child: SizedBox(
              width: _gutterWidth + totalWidth,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  _columnHeaders(theme, cols),
                  Expanded(
                    child: Scrollbar(
                      controller: _vScroll,
                      child: ListView.builder(
                        controller: _vScroll,
                        itemCount: rows,
                        // Rows can be resized, so each one reports its own
                        // height rather than sharing a single extent.
                        itemExtentBuilder: (i, _) {
                          final r = _rowAt(i);
                          return r < 0 ? _defaultRowHeight : _rowHeightOf(r);
                        },
                        itemBuilder: (context, i) {
                          final r = _rowAt(i);
                          return r < 0
                              ? const SizedBox.shrink()
                              : _row(theme, r, cols);
                        },
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _columnHeaders(ThemeData theme, int cols) {
    final headerColor = theme.colorScheme.surfaceContainerHighest;
    return SizedBox(
      height: _defaultRowHeight,
      child: Row(
        children: [
          Container(width: _gutterWidth, color: headerColor),
          for (var c = 0; c < cols; c++) _columnHeader(theme, c, headerColor),
        ],
      ),
    );
  }

  Widget _columnHeader(ThemeData theme, int c, Color headerColor) {
    final inSel = c >= _sel.left && c <= _sel.right;
    final filterable = _filterHeaderRow != null &&
        c >= _filterFirstCol &&
        c <= _filterLastCol;
    final filtered = _filterAllowed.containsKey(c);

    return SizedBox(
      width: _colWidth(c),
      child: Stack(
        children: [
          // Clicking the header selects the whole column, as in Excel.
          GestureDetector(
            onTap: () {
              final rows = (_info()?.rows ?? 1).clamp(1, 1048576);
              setState(() => _sel = GridRange(0, c, rows - 1, c));
              _gridFocus.requestFocus();
            },
            child: Container(
              height: _defaultRowHeight,
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color: inSel ? theme.colorScheme.primaryContainer : headerColor,
                border: Border(
                  left: BorderSide(color: theme.dividerColor),
                  bottom: BorderSide(color: theme.dividerColor),
                ),
              ),
              child: Text(columnName(c), style: theme.textTheme.labelMedium),
            ),
          ),
          // The AutoFilter arrow, which turns into a funnel once the column
          // is actually narrowing the view — same signal Excel gives.
          if (filterable)
            Positioned(
              right: 8,
              top: 0,
              bottom: 0,
              child: InkWell(
                onTap: () => _showFilterMenu(c),
                child: Icon(
                  filtered ? Icons.filter_alt : Icons.arrow_drop_down,
                  size: filtered ? 13 : 16,
                  color: filtered
                      ? theme.colorScheme.primary
                      : theme.colorScheme.outline,
                ),
              ),
            ),
          // The resize grip on the right border. Wide enough to hit without
          // aiming, and it lights up on hover so it can be found at all —
          // an invisible 1px border is not a discoverable control.
          Positioned(
            right: 0,
            top: 0,
            bottom: 0,
            width: 10,
            child: MouseRegion(
              cursor: SystemMouseCursors.resizeColumn,
              onEnter: (_) => setState(() => _hoverColGrip = c),
              onExit: (_) => setState(() {
                if (_hoverColGrip == c) _hoverColGrip = null;
              }),
              child: GestureDetector(
                behavior: HitTestBehavior.translucent,
                onHorizontalDragUpdate: (d) {
                  // Dragging one border of a multi-column selection resizes
                  // every column in it to the same width, as Excel does.
                  final width =
                      (_colWidth(c) + d.delta.dx).clamp(_minColWidth, 600.0);
                  setState(() {
                    for (final t in _colsToResize(c)) {
                      _colWidths[t] = width;
                    }
                  });
                },
                // Write the width into the workbook once, at the end of the
                // drag, rather than on every pixel of movement.
                onHorizontalDragEnd: (_) {
                  for (final t in _colsToResize(c)) {
                    _persistColWidth(t);
                  }
                },
                onDoubleTap: () {
                  _autoFit(c);
                  _persistColWidth(c);
                },
                child: Align(
                  alignment: Alignment.centerRight,
                  child: Container(
                    width: 2,
                    color: _hoverColGrip == c
                        ? theme.colorScheme.primary
                        : Colors.transparent,
                  ),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  /// Which columns a drag on column `c`'s border should resize.
  ///
  /// Dragging inside a multi-column selection resizes the whole selection, so
  /// "select A:D, drag once, all four match" works. Dragging a column outside
  /// the selection resizes only that one.
  Iterable<int> _colsToResize(int c) {
    if (c < _sel.left || c > _sel.right || _sel.left == _sel.right) {
      return [c];
    }
    return [for (var i = _sel.left; i <= _sel.right; i++) i];
  }

  /// The row counterpart of [_colsToResize].
  Iterable<int> _rowsToResize(int r) {
    if (r < _sel.top || r > _sel.bottom || _sel.top == _sel.bottom) {
      return [r];
    }
    return [for (var i = _sel.top; i <= _sel.bottom; i++) i];
  }

  /// Excel stores column widths in character units, not pixels.
  ///
  /// The conversion is the standard one: a column of n characters in the
  /// default font is 7n + 5 pixels wide.
  void _persistColWidth(int c) {
    final doc = _doc;
    if (doc == null) return;
    final chars = ((_colWidth(c) - 5) / 7).clamp(0.0, 255.0);
    try {
      doc.setColWidth(_sheetIndex, c, chars);
      setState(() => _dirty = true);
    } on DocOpError catch (e) {
      _say(e.message);
    }
  }

  /// Double-clicking a column border sizes it to its widest value.
  void _autoFit(int c) {
    var widest = columnName(c).length;
    for (final entry in _cells.entries) {
      if (entry.key.$2 != c) continue;
      final len = entry.value.text.length;
      if (len > widest) widest = len;
    }
    setState(() {
      _colWidths[c] = (widest * 8.0 + 24).clamp(_minColWidth, 600.0);
    });
  }

  Widget _row(ThemeData theme, int r, int cols) {
    final headerColor = theme.colorScheme.surfaceContainerHighest;
    final inSel = r >= _sel.top && r <= _sel.bottom;

    return Row(
      children: [
        SizedBox(
          width: _gutterWidth,
          height: _rowHeightOf(r),
          child: Stack(
            children: [
              GestureDetector(
                onTap: () {
                  final cols = (_info()?.cols ?? 1).clamp(1, 16384);
                  setState(() => _sel = GridRange(r, 0, r, cols - 1));
                  _gridFocus.requestFocus();
                },
                child: Container(
                  width: _gutterWidth,
                  height: _rowHeightOf(r),
                  alignment: Alignment.centerRight,
                  padding: const EdgeInsets.only(right: 6),
                  decoration: BoxDecoration(
                    color:
                        inSel ? theme.colorScheme.primaryContainer : headerColor,
                    border: Border(
                      right: BorderSide(color: theme.dividerColor),
                      bottom: BorderSide(color: theme.dividerColor),
                    ),
                  ),
                  child: Text('${r + 1}', style: theme.textTheme.bodySmall),
                ),
              ),
              // Drag the bottom border to resize the row, the mirror of the
              // column grip in the header.
              Positioned(
                left: 0,
                right: 0,
                bottom: 0,
                height: 6,
                child: MouseRegion(
                  cursor: SystemMouseCursors.resizeRow,
                  onEnter: (_) => setState(() => _hoverRowGrip = r),
                  onExit: (_) => setState(() {
                    if (_hoverRowGrip == r) _hoverRowGrip = null;
                  }),
                  child: GestureDetector(
                    behavior: HitTestBehavior.translucent,
                    onVerticalDragUpdate: (d) {
                      final height = (_rowHeightOf(r) + d.delta.dy)
                          .clamp(_minRowHeight, 400.0);
                      setState(() {
                        for (final t in _rowsToResize(r)) {
                          _rowHeights[t] = height;
                        }
                      });
                    },
                    onVerticalDragEnd: (_) {
                      for (final t in _rowsToResize(r)) {
                        _persistRowHeight(t);
                      }
                    },
                    onDoubleTap: () {
                      setState(() => _rowHeights.remove(r));
                      _persistRowHeight(r);
                    },
                    child: Align(
                      alignment: Alignment.bottomCenter,
                      child: Container(
                        height: 2,
                        color: _hoverRowGrip == r
                            ? theme.colorScheme.primary
                            : Colors.transparent,
                      ),
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
        ..._rowCells(theme, r, cols),
      ],
    );
  }

  /// Write a row height back to the workbook, converting pixels to points.
  void _persistRowHeight(int r) {
    final doc = _doc;
    if (doc == null) return;
    try {
      doc.setRowHeight(_sheetIndex, r, _rowHeightOf(r) * 72 / 96);
      setState(() {
        _dirty = true;
        _refreshUndoState(doc);
      });
    } on DocOpError catch (e) {
      _say(e.message);
    }
  }

  /// Build one row's cells, letting merged ranges span their columns.
  ///
  /// A cell that a merge covers horizontally is not built at all — the
  /// anchor is simply made as wide as the columns it spans, so the row keeps
  /// its total width and the merge reads as one box.
  List<Widget> _rowCells(ThemeData theme, int r, int cols) {
    final out = <Widget>[];
    for (var c = 0; c < cols; c++) {
      final m = _mergeAt(r, c);
      if (m == null) {
        out.add(_cell(theme, r, c));
        continue;
      }
      if (c > m.left) continue; // covered by the anchor to its left
      var width = 0.0;
      for (var i = m.left; i <= m.right && i < cols; i++) {
        width += _colWidth(i);
      }
      out.add(_cell(theme, r, c, width: width, merge: m));
    }
    return out;
  }

  Widget _cell(ThemeData theme, int r, int c, {double? width, SheetRange? merge}) {
    final w = width ?? _colWidth(c);
    // A merge behaves as one cell: selecting or focusing any part of it
    // lights the whole thing up.
    final isFocus = merge != null
        ? merge.contains(_sel.focusRow, _sel.focusCol)
        : _sel.focusRow == r && _sel.focusCol == c;
    final inSel = merge != null
        ? merge.right >= _sel.left &&
            merge.left <= _sel.right &&
            merge.bottom >= _sel.top &&
            merge.top <= _sel.bottom
        : _sel.contains(r, c);

    if (_editing && isFocus) {
      return Container(
        width: w,
        height: _rowHeightOf(r),
        decoration: BoxDecoration(
          color: theme.colorScheme.surface,
          border: Border.all(color: theme.colorScheme.primary, width: 2),
        ),
        // Escape must abandon the edit and Tab must commit and move right;
        // both are muscle memory from Excel, and a TextField handles neither.
        child: Focus(
          onKeyEvent: (node, event) {
            if (event is! KeyDownEvent) return KeyEventResult.ignored;
            if (event.logicalKey == LogicalKeyboardKey.escape) {
              _cancelEdit();
              return KeyEventResult.handled;
            }
            if (event.logicalKey == LogicalKeyboardKey.tab) {
              final back = HardwareKeyboard.instance.isShiftPressed;
              _commit(_cellController.text, moveCol: back ? -1 : 1);
              return KeyEventResult.handled;
            }
            return KeyEventResult.ignored;
          },
          child: TextField(
            controller: _cellController,
            focusNode: _cellFocus,
            autofocus: true,
            style: theme.textTheme.bodySmall,
            decoration: const InputDecoration(
              border: InputBorder.none,
              isDense: true,
              contentPadding: EdgeInsets.symmetric(horizontal: 4, vertical: 4),
            ),
            onSubmitted: (v) => _commit(v, moveRow: 1),
            onTapOutside: (_) => _commit(_cellController.text),
          ),
        ),
      );
    }

    final cell = _cells[(r, c)];
    // Only a merge's top-left cell shows its value; the rest of the range is
    // part of the same box, which is exactly Excel's rule.
    final isContinuation = merge != null && !(r == merge.top && c == merge.left);
    final text = isContinuation ? '' : cell?.text ?? '';
    final style = _styleCache[(r, c)];
    // The handle sits on the bottom-right corner of the selection, exactly as
    // in Excel, and only when the selection is not being edited.
    final isHandleCell = !_editing &&
        (merge != null
            ? merge.contains(_sel.bottom, _sel.right) &&
                r == merge.top &&
                c == merge.left
            : r == _sel.bottom && c == _sel.right);
    final inFill = _inFillPreview(r, c);
    // Numbers right-align, text left — the eye reads a column of figures that
    // way, and it is how every spreadsheet behaves. An explicit alignment
    // from the toolbar overrides it.
    final numeric =
        text.isNotEmpty && double.tryParse(text.replaceAll(',', '')) != null;
    final align = switch (style?.align ?? CellAlign.none) {
      CellAlign.left => Alignment.centerLeft,
      CellAlign.center => Alignment.center,
      CellAlign.right => Alignment.centerRight,
      CellAlign.none =>
        numeric ? Alignment.centerRight : Alignment.centerLeft,
    };
    final rowAlign = switch (style?.align ?? CellAlign.none) {
      CellAlign.left => MainAxisAlignment.start,
      CellAlign.center => MainAxisAlignment.center,
      CellAlign.right => MainAxisAlignment.end,
      CellAlign.none =>
        numeric ? MainAxisAlignment.end : MainAxisAlignment.start,
    };
    final isError = text.startsWith('#') && text.endsWith('!') ||
        text == '#N/A' ||
        text == '#NAME?';

    final body = GestureDetector(
      onTapDown: (_) {
        final extend = HardwareKeyboard.instance.isShiftPressed;
        _select(r, c, extend: extend);
        _gridFocus.requestFocus();
      },
      onDoubleTap: () {
        _select(r, c);
        _beginEdit();
      },
      onPanStart: (_) => _select(r, c),
      onPanUpdate: (d) {
        // Drag-select: work out which cell the pointer is over.
        final box = context.findRenderObject() as RenderBox?;
        if (box == null) return;
        final local = box.globalToLocal(d.globalPosition);
        var x = _gutterWidth - _hScroll.offset;
        var col = 0;
        while (col < 16383 && x + _colWidth(col) < local.dx) {
          x += _colWidth(col);
          col++;
        }
        final display = _rowAtY(
          local.dy + _vScroll.offset - _defaultRowHeight * 2,
        ).clamp(0, 1048575);
        // With a filter on, screen position and sheet row are not the same.
        final row = _rowAt(display);
        if (row < 0) return;
        _select(row, col, extend: true);
      },
      child: Container(
        width: w,
        height: _rowHeightOf(r),
        padding: const EdgeInsets.symmetric(horizontal: 4),
        alignment: align,
        decoration: BoxDecoration(
          color: style?.fillColor != null
              ? Color(0xFF000000 | style!.fillColor!)
              : isFocus
                  ? null
                  : inSel
                      ? theme.colorScheme.primary.withValues(alpha: 0.12)
                      : null,
          border: Border(
            left: BorderSide(color: theme.dividerColor.withValues(alpha: 0.6)),
            // A merge that carries on below draws no bottom rule, so the
            // range looks like the single box it now is.
            bottom: merge != null && r < merge.bottom
                ? BorderSide.none
                : BorderSide(color: theme.dividerColor.withValues(alpha: 0.6)),
            // The focused cell gets Excel's heavy outline.
            top: isFocus
                ? BorderSide(color: theme.colorScheme.primary, width: 2)
                : BorderSide.none,
            right: isFocus
                ? BorderSide(color: theme.colorScheme.primary, width: 2)
                : BorderSide.none,
          ),
        ),
        child: Row(
          mainAxisAlignment: rowAlign,
          children: [
            if (cell?.unevaluated ?? false)
              Padding(
                padding: const EdgeInsets.only(right: 2),
                child: Icon(
                  Icons.help_outline,
                  size: 10,
                  color: theme.colorScheme.outline,
                ),
              ),
            Flexible(
              child: Text(
                text,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: theme.textTheme.bodySmall?.copyWith(
                  color: isError
                      ? theme.colorScheme.error
                      : style?.fontColor != null
                          ? Color(0xFF000000 | style!.fontColor!)
                          : null,
                  fontWeight: (style?.bold ?? false) ? FontWeight.bold : null,
                  fontStyle: (style?.italic ?? false) ? FontStyle.italic : null,
                  decoration:
                      (style?.underline ?? false) ? TextDecoration.underline : null,
                  fontSize: style?.fontSize,
                  fontFeatures:
                      numeric ? const [FontFeature.tabularFigures()] : null,
                ),
              ),
            ),
          ],
        ),
      ),
    );

    if (!isHandleCell && !inFill) return body;

    return Stack(
      clipBehavior: Clip.none,
      children: [
        body,
        if (inFill)
          // Ghost outline showing what the drag will write.
          Positioned.fill(
            child: IgnorePointer(
              child: Container(
                decoration: BoxDecoration(
                  color: theme.colorScheme.primary.withValues(alpha: 0.08),
                  border: Border.all(
                    color: theme.colorScheme.primary.withValues(alpha: 0.5),
                  ),
                ),
              ),
            ),
          ),
        if (isHandleCell)
          // Flush with the corner rather than overhanging it: the row is laid
          // out at a fixed height inside a ListView, so anything past the
          // cell's edge is clipped away and cannot be grabbed.
          Positioned(
            right: 0,
            bottom: 0,
            child: FillHandle(
              color: theme.colorScheme.primary,
              onStart: () => setState(() {
                _fillDragging = true;
                _fillCount = 0;
              }),
              onUpdate: _updateFillDrag,
              onEnd: _commitFillDrag,
            ),
          ),
      ],
    );
  }

  Widget _sheetTabs(ThemeData theme, List<SheetInfo> sheets) => Container(
        height: 34,
        decoration: BoxDecoration(
          border: Border(top: BorderSide(color: theme.dividerColor)),
        ),
        child: ListView.builder(
          scrollDirection: Axis.horizontal,
          itemCount: sheets.length,
          itemBuilder: (context, i) {
            final active = i == _sheetIndex;
            return InkWell(
              onTap: () => _selectSheet(i),
              child: Container(
                padding: const EdgeInsets.symmetric(horizontal: 16),
                alignment: Alignment.center,
                decoration: BoxDecoration(
                  color: active ? theme.colorScheme.primaryContainer : null,
                  border: Border(right: BorderSide(color: theme.dividerColor)),
                ),
                child: Text(
                  sheets[i].name,
                  style: active
                      ? theme.textTheme.labelLarge
                      : theme.textTheme.bodyMedium,
                ),
              ),
            );
          },
        ),
      );

  /// Excel's status bar: live Sum / Average / Count of the selection.
  Widget _statusBar(ThemeData theme, List<SheetInfo> sheets) {
    final nums = <double>[];
    var filled = 0;
    for (var r = _sel.top; r <= _sel.bottom; r++) {
      for (var c = _sel.left; c <= _sel.right; c++) {
        final t = _cells[(r, c)]?.text ?? '';
        if (t.isEmpty) continue;
        filled++;
        final v = double.tryParse(t.replaceAll(',', ''));
        if (v != null) nums.add(v);
      }
    }
    final sum = nums.fold<double>(0, (a, b) => a + b);

    String fmt(double v) =>
        v == v.roundToDouble() && v.abs() < 1e15
            ? v.toInt().toString()
            : v.toStringAsFixed(2);

    return BottomAppBar(
      height: 40,
      padding: const EdgeInsets.symmetric(horizontal: 16),
      child: Row(
        children: [
          Expanded(
            child: Wrap(
              spacing: 18,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                Text('${_info()?.cellCount ?? 0} cells',
                    style: theme.textTheme.bodySmall),
                if (nums.isNotEmpty) ...[
                  Text('Sum: ${fmt(sum)}', style: theme.textTheme.bodySmall),
                  Text('Average: ${fmt(sum / nums.length)}',
                      style: theme.textTheme.bodySmall),
                ],
                if (filled > 0)
                  Text('Count: $filled', style: theme.textTheme.bodySmall),
              ],
            ),
          ),
          if (_dirty)
            const Chip(label: Text('unsaved'), visualDensity: VisualDensity.compact),
        ],
      ),
    );
  }
}

/// The small square at the bottom-right of a selection.
///
/// Dragging it continues the pattern in the selected cells. The cursor becomes
/// a cross-hair over it, which is the affordance people look for.
class FillHandle extends StatelessWidget {
  const FillHandle({
    super.key,
    required this.color,
    required this.onStart,
    required this.onUpdate,
    required this.onEnd,
  });

  final Color color;
  final VoidCallback onStart;
  final void Function(Offset totalDelta) onUpdate;
  final VoidCallback onEnd;

  @override
  Widget build(BuildContext context) {
    return MouseRegion(
      cursor: SystemMouseCursors.precise,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onPanStart: (_) => onStart(),
        onPanUpdate: (d) => onUpdate(d.localPosition),
        onPanEnd: (_) => onEnd(),
        child: Container(
          width: 9,
          height: 9,
          decoration: BoxDecoration(
            color: color,
            border: Border.all(color: Colors.white, width: 1),
          ),
        ),
      ),
    );
  }
}
