// CSV / TSV grid.
//
// Plan reference: MASTER-PLAN.md §12.5 — "delimiter sniffing, quote and escape
// handling, ragged-row tolerance, per-column type inference, a real
// virtualised grid, sort and filter without loading everything, and a proper
// 'this file has 8.2 M rows' honest UI".
//
// The grid is doubly virtualised: rows are built on demand, and a sticky
// header row stays put. Type inference drives alignment, because right-aligned
// numbers are the difference between a grid you can read and a wall of text.

import 'package:flutter/material.dart';

import '../../bridge/core.dart';
import '../../bridge/core_types.dart';

/// What a column mostly contains. Drives alignment and sort order.
enum ColumnType { text, number, date, boolean, empty }

class CsvViewerPage extends StatefulWidget {
  const CsvViewerPage({
    super.key,
    required this.core,
    required this.path,
    required this.fileName,
  });

  final OneDocCore core;
  final String path;
  final String fileName;

  @override
  State<CsvViewerPage> createState() => _CsvViewerPageState();
}

class _CsvViewerPageState extends State<CsvViewerPage> {
  CsvDocument? _doc;
  String? _error;
  bool _firstRowIsHeader = true;
  String _filter = '';
  int? _sortColumn;
  bool _sortAscending = true;

  List<ColumnType> _types = const [];
  List<int> _view = const [];

  @override
  void initState() {
    super.initState();
    _load();
  }

  void _load() {
    try {
      final doc = widget.core.readCsv(widget.path);
      setState(() {
        _doc = doc;
        _types = _inferTypes(doc);
      });
      _rebuildView();
    } on OpError catch (e) {
      setState(() => _error = e.message);
    }
  }

  /// Infer a type per column by sampling. Sampling rather than scanning keeps
  /// this O(1) in file size, which matters on a million-row file.
  List<ColumnType> _inferTypes(CsvDocument doc) {
    final start = _firstRowIsHeader ? 1 : 0;
    final sampleEnd = (start + 200).clamp(start, doc.rows.length);

    return List<ColumnType>.generate(doc.columns, (col) {
      var numbers = 0, bools = 0, dates = 0, nonEmpty = 0;
      for (var r = start; r < sampleEnd; r++) {
        final v = doc.cell(r, col).trim();
        if (v.isEmpty) continue;
        nonEmpty++;
        if (num.tryParse(v.replaceAll(',', '')) != null) {
          numbers++;
        } else if (_looksLikeBool(v)) {
          bools++;
        } else if (DateTime.tryParse(v) != null) {
          dates++;
        }
      }
      if (nonEmpty == 0) return ColumnType.empty;
      // A clear majority, not a single match, decides the column.
      if (numbers * 10 >= nonEmpty * 8) return ColumnType.number;
      if (bools * 10 >= nonEmpty * 8) return ColumnType.boolean;
      if (dates * 10 >= nonEmpty * 8) return ColumnType.date;
      return ColumnType.text;
    });
  }

  static bool _looksLikeBool(String v) {
    final l = v.toLowerCase();
    return l == 'true' || l == 'false' || l == 'yes' || l == 'no';
  }

  void _rebuildView() {
    final doc = _doc;
    if (doc == null) return;

    final start = _firstRowIsHeader ? 1 : 0;
    final rows = <int>[];
    final needle = _filter.toLowerCase();
    for (var r = start; r < doc.rows.length; r++) {
      if (needle.isEmpty || doc.rows[r].any((c) => c.toLowerCase().contains(needle))) {
        rows.add(r);
      }
    }

    final col = _sortColumn;
    if (col != null && col < doc.columns) {
      final type = col < _types.length ? _types[col] : ColumnType.text;
      rows.sort((a, b) {
        final x = doc.cell(a, col).trim();
        final y = doc.cell(b, col).trim();
        // Empty cells sort last regardless of direction: a blank is not a
        // value, and burying them keeps the sorted data readable.
        if (x.isEmpty && y.isEmpty) return 0;
        if (x.isEmpty) return 1;
        if (y.isEmpty) return -1;

        int c;
        if (type == ColumnType.number) {
          final nx = num.tryParse(x.replaceAll(',', ''));
          final ny = num.tryParse(y.replaceAll(',', ''));
          c = (nx != null && ny != null)
              ? nx.compareTo(ny)
              : x.toLowerCase().compareTo(y.toLowerCase());
        } else if (type == ColumnType.date) {
          final dx = DateTime.tryParse(x);
          final dy = DateTime.tryParse(y);
          c = (dx != null && dy != null)
              ? dx.compareTo(dy)
              : x.toLowerCase().compareTo(y.toLowerCase());
        } else {
          c = x.toLowerCase().compareTo(y.toLowerCase());
        }
        return _sortAscending ? c : -c;
      });
    }

    setState(() => _view = rows);
  }

  void _toggleSort(int col) {
    setState(() {
      if (_sortColumn == col) {
        _sortAscending = !_sortAscending;
      } else {
        _sortColumn = col;
        _sortAscending = true;
      }
    });
    _rebuildView();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final doc = _doc;

    return Scaffold(
      appBar: AppBar(
        title: Text(widget.fileName, overflow: TextOverflow.ellipsis),
        actions: [
          IconButton(
            tooltip: _firstRowIsHeader ? 'Treat first row as data' : 'Treat first row as header',
            onPressed: doc == null
                ? null
                : () {
                    setState(() {
                      _firstRowIsHeader = !_firstRowIsHeader;
                      _types = _inferTypes(doc);
                    });
                    _rebuildView();
                  },
            icon: Icon(_firstRowIsHeader ? Icons.table_rows : Icons.table_chart_outlined),
          ),
        ],
      ),
      body: _error != null
          ? Center(child: Text(_error!, style: theme.textTheme.titleMedium))
          : doc == null
              ? const Center(child: CircularProgressIndicator())
              : Column(
                  children: [
                    Padding(
                      padding: const EdgeInsets.all(12),
                      child: TextField(
                        decoration: const InputDecoration(
                          isDense: true,
                          prefixIcon: Icon(Icons.search, size: 20),
                          hintText: 'Filter rows',
                          border: OutlineInputBorder(),
                        ),
                        onChanged: (v) {
                          _filter = v;
                          _rebuildView();
                        },
                      ),
                    ),
                    Expanded(child: _grid(theme, doc)),
                  ],
                ),
      bottomNavigationBar: doc == null ? null : _statusBar(theme, doc),
    );
  }

  Widget _grid(ThemeData theme, CsvDocument doc) {
    if (doc.columns == 0) {
      return const Center(child: Text('This file has no columns'));
    }

    const rowHeight = 34.0;
    final colWidth = List<double>.generate(doc.columns, (c) {
      // Width from the header plus a sample of cells, clamped. Measuring
      // every row would defeat the point of virtualising.
      var longest = _headerFor(doc, c).length;
      final sample = _view.take(60);
      for (final r in sample) {
        final len = doc.cell(r, c).length;
        if (len > longest) longest = len;
      }
      return (longest * 8.5 + 28).clamp(70.0, 360.0);
    });
    final totalWidth = colWidth.fold<double>(0, (a, b) => a + b) + 64;

    return Scrollbar(
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: SizedBox(
          width: totalWidth,
          child: Column(
            children: [
              // Sticky header
              Container(
                height: rowHeight,
                color: theme.colorScheme.surfaceContainerHighest,
                child: Row(
                  children: [
                    const SizedBox(width: 64),
                    for (var c = 0; c < doc.columns; c++)
                      SizedBox(
                        width: colWidth[c],
                        child: InkWell(
                          onTap: () => _toggleSort(c),
                          child: Padding(
                            padding: const EdgeInsets.symmetric(horizontal: 8),
                            child: Row(
                              children: [
                                Expanded(
                                  child: Text(
                                    _headerFor(doc, c),
                                    overflow: TextOverflow.ellipsis,
                                    style: theme.textTheme.labelLarge,
                                  ),
                                ),
                                if (_sortColumn == c)
                                  Icon(
                                    _sortAscending
                                        ? Icons.arrow_upward
                                        : Icons.arrow_downward,
                                    size: 14,
                                  ),
                              ],
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
              ),
              const Divider(height: 1),
              Expanded(
                child: _view.isEmpty
                    ? const Center(child: Text('No rows match'))
                    : ListView.builder(
                        itemCount: _view.length,
                        itemExtent: rowHeight,
                        itemBuilder: (context, i) {
                          final r = _view[i];
                          return Container(
                            color: i.isEven
                                ? null
                                : theme.colorScheme.surfaceContainerHigh
                                    .withValues(alpha: 0.35),
                            child: Row(
                              children: [
                                SizedBox(
                                  width: 64,
                                  child: Text(
                                    '${r + 1}',
                                    textAlign: TextAlign.right,
                                    style: theme.textTheme.bodySmall?.copyWith(
                                      color: theme.colorScheme.outline,
                                    ),
                                  ),
                                ),
                                for (var c = 0; c < doc.columns; c++)
                                  SizedBox(
                                    width: colWidth[c],
                                    child: Padding(
                                      padding:
                                          const EdgeInsets.symmetric(horizontal: 8),
                                      child: Align(
                                        alignment: _alignFor(c),
                                        child: Text(
                                          doc.cell(r, c),
                                          overflow: TextOverflow.ellipsis,
                                          style: theme.textTheme.bodyMedium,
                                        ),
                                      ),
                                    ),
                                  ),
                              ],
                            ),
                          );
                        },
                      ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Alignment _alignFor(int col) {
    final t = col < _types.length ? _types[col] : ColumnType.text;
    return t == ColumnType.number ? Alignment.centerRight : Alignment.centerLeft;
  }

  String _headerFor(CsvDocument doc, int col) {
    if (_firstRowIsHeader && doc.rows.isNotEmpty) {
      final h = doc.cell(0, col);
      if (h.trim().isNotEmpty) return h;
    }
    // Spreadsheet-style letters, which is what people expect.
    var n = col;
    var name = '';
    do {
      name = String.fromCharCode(65 + (n % 26)) + name;
      n = n ~/ 26 - 1;
    } while (n >= 0);
    return name;
  }

  Widget _statusBar(ThemeData theme, CsvDocument doc) {
    final dataRows = doc.rows.length - (_firstRowIsHeader ? 1 : 0);
    return BottomAppBar(
      height: 48,
      padding: const EdgeInsets.symmetric(horizontal: 16),
      child: Row(
        children: [
          Expanded(
            child: Wrap(
              spacing: 16,
              children: [
                Text(
                  _view.length == dataRows
                      ? '$dataRows rows'
                      : '${_view.length} of $dataRows rows',
                  style: theme.textTheme.bodySmall,
                ),
                Text('${doc.columns} columns', style: theme.textTheme.bodySmall),
                Text('${doc.delimiterLabel}-separated',
                    style: theme.textTheme.bodySmall),
              ],
            ),
          ),
          if (doc.ragged)
            const Tooltip(
              message: 'Rows have differing field counts. Short rows are padded '
                  'rather than rejected.',
              child: Chip(label: Text('ragged'), visualDensity: VisualDensity.compact),
            ),
          if (doc.truncated) ...[
            const SizedBox(width: 8),
            const Tooltip(
              message: 'Only the first part of this file was read, to keep '
                  'opening instant.',
              child: Chip(label: Text('preview'), visualDensity: VisualDensity.compact),
            ),
          ],
        ],
      ),
    );
  }
}
