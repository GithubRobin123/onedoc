// PDF page tools: merge, split, extract, delete, rotate.
//
// Plan reference: MASTER-PLAN.md §12.2, §18.1 (v1.0 MVP list).
//
// Every operation writes a NEW file and the core refuses to overwrite an
// existing one (§15.3). That is why each action asks for a save location
// rather than quietly editing in place: until the round-trip save gate exists
// for PDF, never touching the original is the only honest way to keep the
// "never corrupt" promise.

import 'package:file_selector/file_selector.dart';
import 'package:flutter/material.dart';

import '../../bridge/core.dart';
import '../../bridge/core_types.dart';

class PdfToolsPage extends StatefulWidget {
  const PdfToolsPage({super.key, required this.core});

  final OneDocCore core;

  @override
  State<PdfToolsPage> createState() => _PdfToolsPageState();
}

class _PdfToolsPageState extends State<PdfToolsPage> {
  /// Inputs for merge, in order.
  final List<String> _inputs = [];

  /// The single document the page operations act on.
  String? _target;
  int _targetPages = 0;
  final Set<int> _selected = {};

  bool _busy = false;
  String? _lastResult;

  static const _pdfGroup = XTypeGroup(label: 'PDF', extensions: ['pdf']);

  Future<void> _addInputs() async {
    final files = await openFiles(acceptedTypeGroups: const [_pdfGroup]);
    if (files.isEmpty) return;
    setState(() => _inputs.addAll(files.map((f) => f.path)));
  }

  Future<void> _pickTarget() async {
    final file = await openFile(acceptedTypeGroups: const [_pdfGroup]);
    if (file == null) return;
    try {
      final doc = PdfDoc.open(widget.core, file.path);
      setState(() {
        _target = file.path;
        _targetPages = doc.pageCount;
        _selected.clear();
      });
      doc.close();
    } on PdfError catch (e) {
      _say(e.message);
    }
  }

  Future<String?> _askSavePath(String suggested) async {
    final location = await getSaveLocation(
      suggestedName: suggested,
      acceptedTypeGroups: const [_pdfGroup],
    );
    return location?.path;
  }

  void _say(String message) {
    if (!mounted) return;
    setState(() => _lastResult = message);
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(message)));
  }

  /// Runs [action] with a busy flag and uniform error reporting, so every tool
  /// behaves the same on failure.
  Future<void> _run(String label, int Function() action) async {
    setState(() => _busy = true);
    try {
      final n = action();
      _say('$label: $n page${n == 1 ? '' : 's'} written');
    } on OpError catch (e) {
      _say('$label failed — ${e.message}');
    } on PdfError catch (e) {
      _say('$label failed — ${e.message}');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _doMerge() async {
    if (_inputs.length < 2) {
      _say('Add at least two PDFs to merge');
      return;
    }
    final out = await _askSavePath('merged.pdf');
    if (out == null) return;
    await _run('Merge', () => widget.core.mergePdfs(_inputs, out));
  }

  Future<void> _doExtract() async {
    if (_target == null || _selected.isEmpty) {
      _say('Choose a PDF and select pages');
      return;
    }
    final out = await _askSavePath('extracted.pdf');
    if (out == null) return;
    final pages = _selected.toList()..sort();
    await _run('Extract', () => widget.core.extractPages(_target!, pages, out));
  }

  Future<void> _doDelete() async {
    if (_target == null || _selected.isEmpty) {
      _say('Choose a PDF and select pages to remove');
      return;
    }
    if (_selected.length == _targetPages) {
      _say('That would delete every page');
      return;
    }
    final out = await _askSavePath('trimmed.pdf');
    if (out == null) return;
    final pages = _selected.toList()..sort();
    await _run('Delete', () => widget.core.deletePages(_target!, pages, out));
  }

  Future<void> _doRotate(int quarters) async {
    if (_target == null) {
      _say('Choose a PDF first');
      return;
    }
    final out = await _askSavePath('rotated.pdf');
    if (out == null) return;
    // An empty selection means "all pages", which matches the core's contract.
    final pages = _selected.toList()..sort();
    await _run('Rotate', () => widget.core.rotatePages(_target!, pages, quarters, out));
  }

  Future<void> _doSplit() async {
    if (_target == null) {
      _say('Choose a PDF first');
      return;
    }
    final dir = await getDirectoryPath(confirmButtonText: 'Split here');
    if (dir == null) return;
    final stem = _target!.split(RegExp(r'[\\/]')).last.replaceAll('.pdf', '');
    await _run('Split', () => widget.core.splitPdf(_target!, dir, stem));
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);

    return Scaffold(
      appBar: AppBar(title: const Text('PDF tools')),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 760),
          child: ListView(
            padding: const EdgeInsets.all(16),
            children: [
              _mergeSection(theme),
              const SizedBox(height: 24),
              _pageOpsSection(theme),
              if (_lastResult != null) ...[
                const SizedBox(height: 24),
                Card(
                  color: theme.colorScheme.secondaryContainer,
                  child: Padding(
                    padding: const EdgeInsets.all(16),
                    child: Row(
                      children: [
                        const Icon(Icons.check_circle_outline),
                        const SizedBox(width: 12),
                        Expanded(child: Text(_lastResult!)),
                      ],
                    ),
                  ),
                ),
              ],
              const SizedBox(height: 24),
              Text(
                'Every tool writes a new file and never modifies the original. '
                'The core refuses to overwrite an existing file (plan section 15.3).',
                style: theme.textTheme.bodySmall,
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _mergeSection(ThemeData theme) => Card(
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text('Merge', style: theme.textTheme.titleMedium),
              const SizedBox(height: 4),
              Text('Combined in the order listed. Drag to reorder.',
                  style: theme.textTheme.bodySmall),
              const SizedBox(height: 12),
              if (_inputs.isEmpty)
                Text('No files added yet', style: theme.textTheme.bodyMedium)
              else
                SizedBox(
                  height: (_inputs.length * 56).clamp(56, 224).toDouble(),
                  child: ReorderableListView.builder(
                    buildDefaultDragHandles: true,
                    itemCount: _inputs.length,
                    onReorderItem: (from, to) {
                      setState(() {
                        _inputs.insert(to, _inputs.removeAt(from));
                      });
                    },
                    itemBuilder: (context, i) {
                      final name = _inputs[i].split(RegExp(r'[\\/]')).last;
                      return ListTile(
                        key: ValueKey('${_inputs[i]}#$i'),
                        dense: true,
                        leading: Text('${i + 1}'),
                        title: Text(name, overflow: TextOverflow.ellipsis),
                        trailing: IconButton(
                          icon: const Icon(Icons.close, size: 18),
                          onPressed: () => setState(() => _inputs.removeAt(i)),
                        ),
                      );
                    },
                  ),
                ),
              const SizedBox(height: 12),
              Wrap(
                spacing: 8,
                children: [
                  OutlinedButton.icon(
                    onPressed: _busy ? null : _addInputs,
                    icon: const Icon(Icons.add),
                    label: const Text('Add PDFs'),
                  ),
                  if (_inputs.isNotEmpty)
                    TextButton(
                      onPressed: _busy ? null : () => setState(_inputs.clear),
                      child: const Text('Clear'),
                    ),
                  FilledButton.icon(
                    onPressed: _busy || _inputs.length < 2 ? null : _doMerge,
                    icon: const Icon(Icons.merge),
                    label: const Text('Merge'),
                  ),
                ],
              ),
            ],
          ),
        ),
      );

  Widget _pageOpsSection(ThemeData theme) => Card(
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text('Page operations', style: theme.textTheme.titleMedium),
              const SizedBox(height: 12),
              Row(
                children: [
                  OutlinedButton.icon(
                    onPressed: _busy ? null : _pickTarget,
                    icon: const Icon(Icons.picture_as_pdf_outlined),
                    label: Text(_target == null ? 'Choose a PDF' : 'Change'),
                  ),
                  const SizedBox(width: 12),
                  if (_target != null)
                    Expanded(
                      child: Text(
                        '${_target!.split(RegExp(r'[\\/]')).last}  ·  $_targetPages pages',
                        overflow: TextOverflow.ellipsis,
                        style: theme.textTheme.bodySmall,
                      ),
                    ),
                ],
              ),
              if (_target != null) ...[
                const SizedBox(height: 16),
                Text(
                  _selected.isEmpty
                      ? 'No pages selected — rotate acts on all pages'
                      : '${_selected.length} selected',
                  style: theme.textTheme.bodySmall,
                ),
                const SizedBox(height: 8),
                Wrap(
                  spacing: 6,
                  runSpacing: 6,
                  children: [
                    for (var p = 0; p < _targetPages; p++)
                      FilterChip(
                        label: Text('${p + 1}'),
                        selected: _selected.contains(p),
                        onSelected: (on) => setState(() {
                          if (on) {
                            _selected.add(p);
                          } else {
                            _selected.remove(p);
                          }
                        }),
                      ),
                  ],
                ),
                const SizedBox(height: 16),
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: [
                    FilledButton.tonalIcon(
                      onPressed: _busy ? null : _doExtract,
                      icon: const Icon(Icons.content_cut),
                      label: const Text('Extract selected'),
                    ),
                    FilledButton.tonalIcon(
                      onPressed: _busy ? null : _doDelete,
                      icon: const Icon(Icons.delete_outline),
                      label: const Text('Delete selected'),
                    ),
                    FilledButton.tonalIcon(
                      onPressed: _busy ? null : () => _doRotate(1),
                      icon: const Icon(Icons.rotate_right),
                      label: const Text('Rotate right'),
                    ),
                    FilledButton.tonalIcon(
                      onPressed: _busy ? null : () => _doRotate(-1),
                      icon: const Icon(Icons.rotate_left),
                      label: const Text('Rotate left'),
                    ),
                    FilledButton.tonalIcon(
                      onPressed: _busy ? null : _doSplit,
                      icon: const Icon(Icons.call_split),
                      label: const Text('Split into pages'),
                    ),
                  ],
                ),
              ],
              if (_busy) ...[
                const SizedBox(height: 16),
                const LinearProgressIndicator(),
              ],
            ],
          ),
        ),
      );
}
