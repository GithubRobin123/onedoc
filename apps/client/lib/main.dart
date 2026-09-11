// OneDoc client shell.
//
// Plan reference: MASTER-PLAN.md §7 (presentation layer), §12.10 (shell).
//
// PHASE 0 STATUS: this is the core-integration harness, not the product UI.
// It exists to prove the Flutter -> Rust boundary works on every target before
// any feature is built on top of it (Appendix C, spike S1). The viewer, file
// hub and scanner arrive in Phase 1.
//
// Note the imports: no dart:io, no dart:ffi. All platform specifics live
// behind bridge/core.dart, which is what lets this same file compile for web.

import 'package:flutter/material.dart';

import 'bridge/core.dart';
import 'bridge/core_types.dart';

void main() {
  runApp(const OneDocApp());
}

class OneDocApp extends StatelessWidget {
  const OneDocApp({super.key});

  @override
  Widget build(BuildContext context) {
    const seed = Color(0xFF2D6CDF);
    return MaterialApp(
      title: 'OneDoc',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(
        colorScheme: ColorScheme.fromSeed(seedColor: seed),
        useMaterial3: true,
      ),
      darkTheme: ThemeData(
        colorScheme: ColorScheme.fromSeed(
          seedColor: seed,
          brightness: Brightness.dark,
        ),
        useMaterial3: true,
      ),
      themeMode: ThemeMode.system,
      home: const DiagnosticsPage(),
    );
  }
}

@immutable
class CoreState {
  const CoreState({this.core, this.error, this.abi});

  final OneDocCore? core;
  final String? error;
  final (int, int)? abi;

  bool get isLoaded => core != null;
}

class DiagnosticsPage extends StatefulWidget {
  const DiagnosticsPage({super.key});

  @override
  State<DiagnosticsPage> createState() => _DiagnosticsPageState();
}

class _DiagnosticsPageState extends State<DiagnosticsPage> {
  CoreState _state = const CoreState(error: 'not loaded yet');
  final List<(String, SniffResult?)> _results = [];

  @override
  void initState() {
    super.initState();
    _loadCore();
  }

  void _loadCore() {
    setState(() => _results.clear());
    try {
      final core = OneDocCore.open();
      setState(() => _state = CoreState(core: core, abi: core.abiVersion()));
      _runSamples(core);
    } on CoreUnavailable catch (e) {
      setState(() => _state = CoreState(error: e.reason));
    }
  }

  /// Exercise the real sniffer through the real FFI boundary.
  void _runSamples(OneDocCore core) {
    final samples = <String, (List<int>, String?)>{
      'PDF header': ([0x25, 0x50, 0x44, 0x46, 0x2D, 0x31, 0x2E, 0x37], null),
      'PNG header': ([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A], null),
      'JPEG header': ([0xFF, 0xD8, 0xFF, 0xE0], null),
      'TIFF (big-endian)': ([0x4D, 0x4D, 0x00, 0x2A], null),
      'RTF header': ('{\\rtf1\\ansi'.codeUnits, null),
      'DOCX (zip + word/)': (_zip(['[Content_Types].xml', 'word/document.xml']), 'a.docx'),
      'XLSX named .xls': (_zip(['[Content_Types].xml', 'xl/workbook.xml']), 'report.xls'),
      'CSV (needs hint)': ('name,qty\nwidget,4\n'.codeUnits, 'data.csv'),
      'Empty file': (<int>[], 'empty.txt'),
    };

    final out = <(String, SniffResult?)>[];
    samples.forEach((label, pair) {
      try {
        out.add((label, core.sniff(pair.$1, filename: pair.$2)));
      } on CoreUnavailable {
        out.add((label, null));
      }
    });
    setState(() => _results.addAll(out));
  }

  static List<int> _zip(List<String> names) {
    final v = <int>[...'PK\x03\x04'.codeUnits, ...List.filled(26, 0)];
    for (final n in names) {
      v.addAll(n.codeUnits);
      v.addAll(List.filled(4, 0));
    }
    return v;
  }

  Future<void> _identifyFile() async {
    final core = _state.core;
    if (core == null) return;

    final controller = TextEditingController();
    final path = await showDialog<String>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Identify a file'),
        content: TextField(
          controller: controller,
          autofocus: true,
          decoration: const InputDecoration(
            labelText: 'Full path to a file',
            hintText: r'C:\Users\me\Downloads\something.xlsx',
          ),
          onSubmitted: (v) => Navigator.of(context).pop(v),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(controller.text),
            child: const Text('Identify'),
          ),
        ],
      ),
    );

    if (path == null || path.trim().isEmpty) return;

    // Reads only the sniff window, never the whole file (§15.1).
    final file = await readFileHead(path.trim());
    if (!mounted) return;

    if (file == null) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Cannot read: ${path.trim()}')),
      );
      return;
    }

    final result = core.sniff(file.head, filename: file.name);
    setState(() => _results.insert(0, ('${file.name}  (${_human(file.size)})', result)));
  }

  static String _human(int b) {
    if (b >= 1024 * 1024 * 1024) return '${(b / (1024 * 1024 * 1024)).toStringAsFixed(1)} GB';
    if (b >= 1024 * 1024) return '${(b / (1024 * 1024)).toStringAsFixed(1)} MB';
    if (b >= 1024) return '${(b / 1024).toStringAsFixed(1)} KB';
    return '$b B';
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);

    return Scaffold(
      appBar: AppBar(
        title: const Text('OneDoc'),
        bottom: PreferredSize(
          preferredSize: const Size.fromHeight(20),
          child: Padding(
            padding: const EdgeInsets.only(left: 16, bottom: 8),
            child: Align(
              alignment: Alignment.centerLeft,
              child: Text(
                'Phase 0 — core integration harness',
                style: theme.textTheme.bodySmall,
              ),
            ),
          ),
        ),
        actions: [
          IconButton(
            onPressed: _state.isLoaded ? _identifyFile : null,
            icon: const Icon(Icons.file_open_outlined),
            tooltip: 'Identify a file on disk',
          ),
        ],
      ),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 760),
          child: ListView(
            padding: const EdgeInsets.all(16),
            children: [
              _CoreStatusCard(state: _state, onRetry: _loadCore),
              const SizedBox(height: 24),
              Text('Format detection', style: theme.textTheme.titleMedium),
              const SizedBox(height: 4),
              Text(
                'Detection is by content (magic bytes), never by extension. '
                'Each row below crossed the real dart:ffi boundary into Rust.',
                style: theme.textTheme.bodySmall,
              ),
              const SizedBox(height: 12),
              if (_results.isEmpty)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: 32),
                  child: Center(
                    child: Text(
                      'No results — the core is not loaded.',
                      style: theme.textTheme.bodyMedium,
                    ),
                  ),
                )
              else
                Card(
                  clipBehavior: Clip.antiAlias,
                  child: Column(
                    children: [
                      for (final r in _results) _ResultTile(label: r.$1, result: r.$2),
                    ],
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

class _CoreStatusCard extends StatelessWidget {
  const _CoreStatusCard({required this.state, required this.onRetry});

  final CoreState state;
  final VoidCallback onRetry;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final ok = state.isLoaded;

    return Card(
      color: ok
          ? theme.colorScheme.secondaryContainer
          : theme.colorScheme.errorContainer,
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(ok ? Icons.check_circle_outline : Icons.error_outline),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    ok ? 'Rust core loaded' : 'Rust core not loaded',
                    style: theme.textTheme.titleMedium,
                  ),
                ),
                if (!ok) TextButton(onPressed: onRetry, child: const Text('Retry')),
              ],
            ),
            const SizedBox(height: 8),
            if (ok)
              Text('ABI ${state.abi?.$1}.${state.abi?.$2}  ·  self-test passed')
            else ...[
              Text(state.error ?? 'unknown error'),
              const SizedBox(height: 8),
              Text(
                'This degraded state is a supported path, not a crash — it is '
                'what a user with a broken install sees.',
                style: theme.textTheme.bodySmall,
              ),
            ],
          ],
        ),
      ),
    );
  }
}

class _ResultTile extends StatelessWidget {
  const _ResultTile({required this.label, required this.result});

  final String label;
  final SniffResult? result;

  @override
  Widget build(BuildContext context) {
    final r = result;
    if (r == null) {
      return ListTile(
        leading: const Icon(Icons.help_outline),
        title: Text(label),
        subtitle: const Text('sniff failed'),
      );
    }

    return ListTile(
      leading: Icon(_iconFor(r.kind)),
      title: Text(label),
      subtitle: Text('${r.format.label}  ·  ${r.confidence.name}  ·  ${r.kind.name}'),
      trailing: Chip(
        label: Text(r.supportedInV1 ? 'v1' : 'v2+'),
        visualDensity: VisualDensity.compact,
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
