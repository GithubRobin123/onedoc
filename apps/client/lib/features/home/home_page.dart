// The document hub.
//
// Plan reference: MASTER-PLAN.md §12.10 (shell), §12.1 (OS integration).
//
// This replaces the Phase 0 diagnostics harness as the app's front door.
// Scope here is deliberately the *hub*: get a file in, identify it, route it
// to the right viewer, remember what you opened. The SQLite-backed library
// index, tags and full-text search are Phase 1 proper (§10).

import 'dart:io';

import 'package:desktop_drop/desktop_drop.dart';
import 'package:file_selector/file_selector.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';

import '../../bridge/core.dart';
import '../../bridge/core_types.dart';
import '../diagnostics/diagnostics_page.dart';
import '../editor/sheet_editor_page.dart';
import '../editor/word_editor_page.dart';
import '../scanner/scan_page.dart';
import '../tools/pdf_tools_page.dart';
import '../viewer/csv_viewer_page.dart';
import '../viewer/image_viewer_page.dart';
import '../viewer/pdf_viewer_page.dart';
import '../viewer/text_viewer_page.dart';

/// A file the user opened. Recents are in-memory for now; they move to SQLite
/// with the library index (§10, decision D-016).
@immutable
class RecentFile {
  const RecentFile({
    required this.path,
    required this.name,
    required this.size,
    required this.result,
  });

  final String path;
  final String name;
  final int size;
  final SniffResult result;
}

class HomePage extends StatefulWidget {
  const HomePage({super.key});

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  OneDocCore? _core;
  String? _coreError;
  final List<RecentFile> _recents = [];
  bool _dragging = false;

  @override
  void initState() {
    super.initState();
    try {
      _core = OneDocCore.open();
    } on CoreUnavailable catch (e) {
      _coreError = e.reason;
    }
  }

  /// Create a blank document, then open it straight away — a new file you
  /// cannot immediately edit is a dead end.
  Future<void> _createNew(NewDocKind kind) async {
    final core = _core;
    if (core == null) return;

    final location = await getSaveLocation(
      suggestedName: kind.suggestedName,
      acceptedTypeGroups: [
        XTypeGroup(label: kind.label, extensions: [kind.extension]),
      ],
    );
    if (location == null) return;

    try {
      switch (kind) {
        case NewDocKind.spreadsheet:
          core.createWorkbook(location.path);
        case NewDocKind.document:
          core.createDocument(location.path);
        case NewDocKind.text:
          core.writeText(location.path, '');
      }
    } on DocOpError catch (e) {
      _toast('Could not create the file — ${e.message}');
      return;
    }

    await _openPath(location.path);
  }

  Future<void> _pickAndOpen() async {
    // The native Open dialog. Deliberately unfiltered: the whole premise is
    // that we identify by content, so filtering by extension would contradict
    // the product (§12.1).
    final file = await openFile(
      acceptedTypeGroups: const [
        XTypeGroup(label: 'All documents'),
      ],
    );
    if (file != null) await _openPath(file.path);
  }

  Future<void> _openPath(String path) async {
    final core = _core;
    if (core == null) return;

    final head = await readFileHead(path);
    if (!mounted) return;
    if (head == null) {
      _toast('Cannot read that file');
      return;
    }

    final result = core.sniff(head.head, filename: head.name);
    final entry = RecentFile(
      path: path,
      name: head.name,
      size: head.size,
      result: result,
    );

    setState(() {
      _recents.removeWhere((r) => r.path == path);
      _recents.insert(0, entry);
      if (_recents.length > 30) _recents.removeLast();
    });

    await _route(entry);
  }

  Future<void> _route(RecentFile f) async {
    final core = _core;
    if (core == null) return;

    Widget? page;
    switch (f.result.kind) {
      case DocKind.pdf:
        page = PdfViewerPage(core: core, path: f.path, fileName: f.name);
      case DocKind.image:
        page = ImageViewerPage(path: f.path, fileName: f.name);
      case DocKind.sheet:
        page = switch (f.result.format) {
          DocFormat.csv => CsvViewerPage(core: core, path: f.path, fileName: f.name),
          DocFormat.xlsx =>
            SheetEditorPage(core: core, path: f.path, fileName: f.name),
          // .xls is the legacy binary format, not OOXML: different parser.
          _ => null,
        };
      case DocKind.text:
        page = TextViewerPage(
          core: core,
          path: f.path,
          fileName: f.name,
          format: f.result.format,
        );
      case DocKind.word:
        page = f.result.format == DocFormat.docx
            ? WordEditorPage(core: core, path: f.path, fileName: f.name)
            : null;
      case DocKind.slide:
      case DocKind.ebook:
      case DocKind.archive:
        page = null;
    }

    if (page == null) {
      _toast(
        'Identified as ${f.result.format.label}. '
        'A viewer for this format is not built yet '
        '(${f.result.supportedInV1 ? "Phase 1" : "v2.0"}).',
      );
      return;
    }

    await Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => page!));
  }

  void _toast(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context)
        .showSnackBar(SnackBar(content: Text(message)));
  }

  static String human(int b) {
    if (b >= 1024 * 1024 * 1024) {
      return '${(b / (1024 * 1024 * 1024)).toStringAsFixed(1)} GB';
    }
    if (b >= 1024 * 1024) return '${(b / (1024 * 1024)).toStringAsFixed(1)} MB';
    if (b >= 1024) return '${(b / 1024).toStringAsFixed(1)} KB';
    return '$b B';
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final canDrop = !kIsWeb && (Platform.isWindows || Platform.isMacOS || Platform.isLinux);

    return Scaffold(
      appBar: AppBar(
        title: const Text('OneDoc'),
        actions: [
          PopupMenuButton<NewDocKind>(
            tooltip: 'New document',
            icon: const Icon(Icons.note_add_outlined),
            enabled: _core != null,
            onSelected: _createNew,
            itemBuilder: (context) => [
              for (final k in NewDocKind.values)
                PopupMenuItem(
                  value: k,
                  child: Row(
                    children: [
                      Icon(k.icon, size: 18),
                      const SizedBox(width: 12),
                      Text(k.label),
                    ],
                  ),
                ),
            ],
          ),
          IconButton(
            tooltip: 'Scan or import images',
            onPressed: _core == null ? null : () => _push(ScannerPage(core: _core!)),
            icon: const Icon(Icons.document_scanner_outlined),
          ),
          IconButton(
            tooltip: 'PDF tools',
            onPressed: _core == null ? null : () => _push(PdfToolsPage(core: _core!)),
            icon: const Icon(Icons.construction_outlined),
          ),
          IconButton(
            tooltip: 'Core diagnostics',
            onPressed: () => _push(const DiagnosticsPage()),
            icon: const Icon(Icons.monitor_heart_outlined),
          ),
        ],
      ),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 860),
          child: Column(
            children: [
              if (_coreError != null) _coreErrorCard(theme),
              Expanded(
                child: canDrop
                    ? DropTarget(
                        onDragEntered: (_) => setState(() => _dragging = true),
                        onDragExited: (_) => setState(() => _dragging = false),
                        onDragDone: (detail) async {
                          setState(() => _dragging = false);
                          for (final f in detail.files) {
                            await _openPath(f.path);
                            // Open the first droppable file; opening five
                            // viewers at once would be hostile.
                            break;
                          }
                        },
                        child: _body(theme),
                      )
                    : _body(theme),
              ),
            ],
          ),
        ),
      ),
      floatingActionButton: FloatingActionButton.extended(
        onPressed: _core == null ? null : _pickAndOpen,
        icon: const Icon(Icons.folder_open),
        label: const Text('Open file'),
      ),
    );
  }

  void _push(Widget page) {
    Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => page));
  }

  Widget _coreErrorCard(ThemeData theme) => Card(
        margin: const EdgeInsets.all(16),
        color: theme.colorScheme.errorContainer,
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Row(
            children: [
              const Icon(Icons.error_outline),
              const SizedBox(width: 12),
              Expanded(child: Text(_coreError!)),
            ],
          ),
        ),
      );

  Widget _body(ThemeData theme) {
    if (_recents.isEmpty) {
      return _emptyState(theme);
    }
    return ListView.separated(
      padding: const EdgeInsets.fromLTRB(16, 16, 16, 96),
      itemCount: _recents.length + 1,
      separatorBuilder: (_, i) => i == 0 ? const SizedBox.shrink() : const Divider(height: 1),
      itemBuilder: (context, i) {
        if (i == 0) {
          return Padding(
            padding: const EdgeInsets.only(bottom: 8),
            child: Text('Recent', style: theme.textTheme.titleMedium),
          );
        }
        final f = _recents[i - 1];
        return ListTile(
          leading: Icon(_iconFor(f.result.kind)),
          title: Text(f.name, overflow: TextOverflow.ellipsis),
          subtitle: Text(
            '${f.result.format.label}  ·  ${human(f.size)}'
            '${f.result.confidence == SniffConfidence.certain ? "" : "  ·  ${f.result.confidence.name}"}',
          ),
          trailing: f.result.supportedInV1
              ? null
              : const Chip(label: Text('v2+'), visualDensity: VisualDensity.compact),
          onTap: () => _route(f),
        );
      },
    );
  }

  Widget _emptyState(ThemeData theme) {
    final hint = _dragging ? 'Release to open' : 'Drop a file here, or use Open file';
    return DecoratedBox(
      decoration: BoxDecoration(
        color: _dragging ? theme.colorScheme.primaryContainer.withValues(alpha: 0.4) : null,
        border: _dragging
            ? Border.all(color: theme.colorScheme.primary, width: 2)
            : null,
        borderRadius: BorderRadius.circular(12),
      ),
      // Scrollable so the empty state survives a short window (and the 800x600
      // test surface) instead of overflowing.
      child: SingleChildScrollView(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(
                _dragging ? Icons.file_download_outlined : Icons.inbox_outlined,
                size: 56,
                color: theme.colorScheme.outline,
              ),
              const SizedBox(height: 16),
              Text(hint, style: theme.textTheme.titleMedium),
              const SizedBox(height: 8),
              Text(
                'Detection is by content, not by file extension — so a PDF '
                'named .prn still opens as a PDF.',
                textAlign: TextAlign.center,
                style: theme.textTheme.bodySmall,
              ),
              const SizedBox(height: 24),
              Wrap(
                spacing: 8,
                runSpacing: 8,
                alignment: WrapAlignment.center,
                children: const [
                  Chip(label: Text('PDF — view')),
                  Chip(label: Text('Images — view')),
                  Chip(label: Text('Text, Markdown, JSON — view')),
                  Chip(label: Text('CSV — grid')),
                  Chip(label: Text('30+ formats identified')),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }

  static IconData _iconFor(DocKind kind) => switch (kind) {
        DocKind.pdf => Icons.picture_as_pdf_outlined,
        DocKind.word => Icons.description_outlined,
        DocKind.sheet => Icons.table_chart_outlined,
        DocKind.slide => Icons.slideshow_outlined,
        DocKind.image => Icons.image_outlined,
        DocKind.ebook => Icons.menu_book_outlined,
        DocKind.archive => Icons.folder_zip_outlined,
        DocKind.text => Icons.notes_outlined,
      };
}

/// What kind of blank document to create.
enum NewDocKind { spreadsheet, document, text }

extension NewDocKindInfo on NewDocKind {
  String get label => switch (this) {
        NewDocKind.spreadsheet => 'Spreadsheet',
        NewDocKind.document => 'Word document',
        NewDocKind.text => 'Text file',
      };

  String get extension => switch (this) {
        NewDocKind.spreadsheet => 'xlsx',
        NewDocKind.document => 'docx',
        NewDocKind.text => 'txt',
      };

  String get suggestedName => switch (this) {
        NewDocKind.spreadsheet => 'Book1.xlsx',
        NewDocKind.document => 'Document1.docx',
        NewDocKind.text => 'Untitled.txt',
      };

  IconData get icon => switch (this) {
        NewDocKind.spreadsheet => Icons.table_chart_outlined,
        NewDocKind.document => Icons.description_outlined,
        NewDocKind.text => Icons.notes_outlined,
      };
}
