// OneDoc client shell.
//
// Plan reference: MASTER-PLAN.md §7 (presentation layer), §12.10 (shell).
//
// PHASE 0 STATUS: this is the core-integration harness, not the product UI.
// It exists to prove the Flutter -> Rust boundary works on every target before
// any feature is built on top of it (Appendix C, spike S1). The viewer, file
// hub and scanner arrive in Phase 1.

import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';

import 'bridge/core_ffi.dart';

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
      // Honour the OS setting; per-document overrides land with the viewer.
      themeMode: ThemeMode.system,
      home: const DiagnosticsPage(),
    );
  }
}

/// Result of trying to load the native core at startup.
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
    // The web target has no dart:ffi. The core will reach web as WASM in
    // Phase 4 (§3.1) — until then the shell must degrade, not crash.
    if (kIsWeb) {
      setState(() {
        _state = const CoreState(
          error: 'dart:ffi is unavailable on web. The core reaches web as WASM in Phase 4.',
        );
      });
      return;
    }

    try {
      final core = OneDocCore.open();
      setState(() {
        _state = CoreState(core: core, abi: core.abiVersion());
      });
      _runSamples(core);
    } on CoreUnavailable catch (e) {
      setState(() => _state = CoreState(error: e.reason));
    }
  }

  /// Exercise the real sniffer through the real FFI boundary.
  void _runSamples(OneDocCore core) {
    final samples = <String, List<int>>{
      'PDF header': [0x25, 0x50, 0x44, 0x46, 0x2D, 0x31, 0x2E, 0x37],
      'PNG header': [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A],
      'JPEG header': [0xFF, 0xD8, 0xFF, 0xE0],
      'RTF header': '{\\rtf1\\ansi'.codeUnits,
      'CSV (needs filename hint)': 'name,qty\nwidget,4\n'.codeUnits,
      'Empty file': <int>[],
    };

    final out = <(String, SniffResult?)>[];
    samples.forEach((label, bytes) {
      try {
        final hint = label.startsWith('CSV') ? 'data.csv' : null;
        out.add((label, core.sniff(bytes, filename: hint)));
      } on CoreUnavailable {
        out.add((label, null));
      }
    });
    setState(() => _results.addAll(out));
  }

  Future<void> _sniffFile() async {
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

    final file = File(path.trim());
    if (!file.existsSync()) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text('No such file: ${file.path}')),
        );
      }
      return;
    }

    // Read only the sniff window, never the whole file (§15.1).
    final handle = await file.open();
    try {
      final head = await handle.read(OneDocCore.sniffWindowBytes);
      final result = core.sniff(head, filename: file.uri.pathSegments.last);
      setState(() => _results.insert(0, (file.uri.pathSegments.last, result)));
    } finally {
      await handle.close();
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);

    return Scaffold(
      appBar: AppBar(
        title: const Text('OneDoc — core diagnostics'),
        actions: [
          IconButton(
            onPressed: _state.isLoaded ? _sniffFile : null,
            icon: const Icon(Icons.file_open_outlined),
            tooltip: 'Identify a file',
          ),
        ],
      ),
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          _CoreStatusCard(state: _state, onRetry: _loadCore),
          const SizedBox(height: 24),
          Text('Format detection', style: theme.textTheme.titleMedium),
          Text(
            'Each row below went through the real Rust sniffer over dart:ffi.',
            style: theme.textTheme.bodySmall,
          ),
          const SizedBox(height: 8),
          if (_results.isEmpty)
            const Padding(
              padding: EdgeInsets.symmetric(vertical: 24),
              child: Text('No results — the core is not loaded.'),
            )
          else
            ..._results.map((r) => _ResultTile(label: r.$1, result: r.$2)),
        ],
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
                if (!ok)
                  TextButton(onPressed: onRetry, child: const Text('Retry')),
              ],
            ),
            const SizedBox(height: 8),
            if (ok)
              Text('ABI version ${state.abi?.$1}.${state.abi?.$2}  ·  self-test passed')
            else
              Text(state.error ?? 'unknown error'),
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
      trailing: r.supportedInV1
          ? const Chip(label: Text('v1'))
          : const Chip(label: Text('v2+')),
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
