// Text, Markdown, JSON and log viewer.
//
// Plan reference: MASTER-PLAN.md §12.5.
//
// The status bar showing encoding and line ending is not decoration: getting
// either wrong is exactly how a text viewer corrupts a file on save, and
// showing them makes the detection auditable by the person who can tell
// whether it is right.

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../bridge/core.dart';
import '../../bridge/core_types.dart';

class TextViewerPage extends StatefulWidget {
  const TextViewerPage({
    super.key,
    required this.core,
    required this.path,
    required this.fileName,
    required this.format,
  });

  final OneDocCore core;
  final String path;
  final String fileName;
  final DocFormat format;

  @override
  State<TextViewerPage> createState() => _TextViewerPageState();
}

class _TextViewerPageState extends State<TextViewerPage> {
  TextDocument? _doc;
  String? _error;
  bool _wrap = false;
  bool _showLineNumbers = true;
  bool _editing = false;
  bool _dirty = false;
  final _editController = TextEditingController();
  final _searchController = TextEditingController();
  String _query = '';

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void dispose() {
    _searchController.dispose();
    _editController.dispose();
    super.dispose();
  }

  void _toggleEdit() {
    final doc = _doc;
    if (doc == null) return;
    setState(() {
      if (!_editing) {
        _editController.text = doc.text;
      }
      _editing = !_editing;
    });
  }

  Future<void> _save() async {
    final doc = _doc;
    if (doc == null) return;

    // Overwrite in place: this is a text file we fully understand, so the
    // section 15.3 gate allows a rewrite rather than forcing a copy.
    try {
      widget.core.writeText(
        widget.path,
        _editController.text,
        encoding: doc.encoding,
        lineEnding: doc.lineEnding,
        bom: doc.hadBom,
      );
      setState(() {
        _dirty = false;
        _doc = widget.core.readText(widget.path);
      });
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(
              'Saved — ${doc.encoding}, '
              '${_endingLabel(doc.lineEnding)} line endings preserved',
            ),
          ),
        );
      }
    } on DocOpError catch (e) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text(e.message)),
      );
    }
  }

  static String _endingLabel(SourceLineEnding e) => switch (e) {
        SourceLineEnding.lf => 'LF',
        SourceLineEnding.crlf => 'CRLF',
        SourceLineEnding.cr => 'CR',
        SourceLineEnding.none => 'no line breaks',
      };

  void _load() {
    try {
      setState(() => _doc = widget.core.readText(widget.path));
    } on OpError catch (e) {
      setState(() => _error = e.message);
    }
  }

  List<String> get _lines => (_doc?.text ?? '').split(RegExp(r'\r\n|\r|\n'));

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final doc = _doc;

    return Scaffold(
      appBar: AppBar(
        title: Text(widget.fileName, overflow: TextOverflow.ellipsis),
        actions: [
          IconButton(
            tooltip: 'Line numbers',
            onPressed: () => setState(() => _showLineNumbers = !_showLineNumbers),
            icon: Icon(_showLineNumbers ? Icons.format_list_numbered : Icons.notes),
          ),
          IconButton(
            tooltip: _wrap ? 'No wrap' : 'Wrap lines',
            onPressed: () => setState(() => _wrap = !_wrap),
            icon: Icon(_wrap ? Icons.wrap_text : Icons.short_text),
          ),
          IconButton(
            tooltip: _editing ? 'Stop editing' : 'Edit',
            onPressed: doc == null ? null : _toggleEdit,
            icon: Icon(_editing ? Icons.done : Icons.edit_outlined),
          ),
          IconButton(
            tooltip: 'Save',
            onPressed: doc == null || !_dirty ? null : _save,
            icon: const Icon(Icons.save_outlined),
          ),
          IconButton(
            tooltip: 'Copy all',
            onPressed: doc == null
                ? null
                : () async {
                    await Clipboard.setData(ClipboardData(text: doc.text));
                    if (context.mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(
                        const SnackBar(content: Text('Copied')),
                      );
                    }
                  },
            icon: const Icon(Icons.copy_all_outlined),
          ),
        ],
      ),
      body: _error != null
          ? Center(child: Text(_error!, style: theme.textTheme.titleMedium))
          : doc == null
              ? const Center(child: CircularProgressIndicator())
              : _editing
                  ? _editor(theme)
                  : Column(
                      children: [
                        _searchBar(theme),
                        Expanded(child: _content(theme, doc)),
                      ],
                    ),
      bottomNavigationBar: doc == null ? null : _statusBar(theme, doc),
    );
  }

  /// Plain editable text. A syntax-aware editor is a later concern; the
  /// valuable part today is that saving preserves encoding and line endings.
  Widget _editor(ThemeData theme) => Padding(
        padding: const EdgeInsets.all(16),
        child: TextField(
          controller: _editController,
          maxLines: null,
          expands: true,
          autofocus: true,
          textAlignVertical: TextAlignVertical.top,
          style: theme.textTheme.bodyMedium?.copyWith(
            fontFamily: 'monospace',
            height: 1.45,
          ),
          decoration: const InputDecoration(
            border: OutlineInputBorder(),
            alignLabelWithHint: true,
          ),
          onChanged: (_) {
            if (!_dirty) setState(() => _dirty = true);
          },
        ),
      );

  Widget _searchBar(ThemeData theme) => Padding(
        padding: const EdgeInsets.fromLTRB(12, 12, 12, 4),
        child: TextField(
          controller: _searchController,
          decoration: InputDecoration(
            isDense: true,
            prefixIcon: const Icon(Icons.search, size: 20),
            hintText: 'Filter lines',
            border: const OutlineInputBorder(),
            suffixIcon: _query.isEmpty
                ? null
                : IconButton(
                    icon: const Icon(Icons.clear, size: 18),
                    onPressed: () {
                      _searchController.clear();
                      setState(() => _query = '');
                    },
                  ),
          ),
          onChanged: (v) => setState(() => _query = v),
        ),
      );

  Widget _content(ThemeData theme, TextDocument doc) {
    final all = _lines;
    // Filtering by line keeps the original numbering visible, which is what
    // makes this useful on a log file.
    final entries = <(int, String)>[];
    for (var i = 0; i < all.length; i++) {
      if (_query.isEmpty || all[i].toLowerCase().contains(_query.toLowerCase())) {
        entries.add((i + 1, all[i]));
      }
    }

    if (entries.isEmpty) {
      return Center(
        child: Text('No lines match', style: theme.textTheme.bodyMedium),
      );
    }

    final gutterWidth = (all.length.toString().length * 10.0) + 16;
    final mono = theme.textTheme.bodyMedium?.copyWith(
      fontFamily: 'monospace',
      height: 1.45,
    );

    // Virtualised: a 2 GB log must scroll without materialising every line.
    final list = ListView.builder(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      itemCount: entries.length,
      itemBuilder: (context, i) {
        final (number, line) = entries[i];
        return Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (_showLineNumbers)
              SizedBox(
                width: gutterWidth,
                child: Text(
                  '$number',
                  textAlign: TextAlign.right,
                  style: mono?.copyWith(color: theme.colorScheme.outline),
                ),
              ),
            const SizedBox(width: 8),
            Expanded(
              child: SelectableText(
                line.isEmpty ? ' ' : line,
                style: mono,
                maxLines: _wrap ? null : 1,
              ),
            ),
          ],
        );
      },
    );

    // Without wrap, long lines need horizontal room. A fixed generous width
    // inside a horizontal scroller is how editors do this.
    return _wrap
        ? list
        : Scrollbar(
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: SizedBox(width: 2400, child: list),
            ),
          );
  }

  Widget _statusBar(ThemeData theme, TextDocument doc) {
    final lineEnding = switch (doc.lineEnding) {
      SourceLineEnding.lf => 'LF',
      SourceLineEnding.crlf => 'CRLF',
      SourceLineEnding.cr => 'CR',
      SourceLineEnding.none => 'no line breaks',
    };

    return BottomAppBar(
      height: 48,
      padding: const EdgeInsets.symmetric(horizontal: 16),
      child: Row(
        children: [
          Expanded(
            child: Wrap(
              spacing: 16,
              children: [
                Text(widget.format.label, style: theme.textTheme.bodySmall),
                Text('${_lines.length} lines', style: theme.textTheme.bodySmall),
                Text(
                  doc.encoding + (doc.hadBom ? ' (BOM)' : ''),
                  style: theme.textTheme.bodySmall,
                ),
                Text(lineEnding, style: theme.textTheme.bodySmall),
                Text(_human(doc.totalBytes), style: theme.textTheme.bodySmall),
              ],
            ),
          ),
          if (doc.truncated)
            Tooltip(
              message: 'Only the first part of this file was read, to keep '
                  'opening instant. Full streaming lands in Phase 1.',
              child: Chip(
                avatar: const Icon(Icons.info_outline, size: 16),
                label: const Text('preview'),
                visualDensity: VisualDensity.compact,
              ),
            ),
        ],
      ),
    );
  }

  static String _human(int b) {
    if (b >= 1024 * 1024) return '${(b / (1024 * 1024)).toStringAsFixed(1)} MB';
    if (b >= 1024) return '${(b / 1024).toStringAsFixed(1)} KB';
    return '$b B';
  }
}
