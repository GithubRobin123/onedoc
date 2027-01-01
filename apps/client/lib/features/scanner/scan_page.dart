// Scanner: import images, enhance them, assemble a PDF.
//
// Plan reference: MASTER-PLAN.md §12.3.
//
// ## What is here and what is not — stated plainly
//
// §12.3's plan is: platform capture SDKs on mobile (ML Kit Document Scanner,
// VisionKit), an OpenCV pipeline on desktop, then enhance and assemble.
//
// **Live camera capture is not here.** It needs the Android and iOS toolchains
// (neither installed) and, on desktop, a camera plugin. **Perspective
// correction is not here either** — it needs quadrilateral detection, which is
// the part OpenCV genuinely earns its place for, and OpenCV is not vendored.
//
// What *is* here is the rest of the pipeline, working end to end: import one
// or many images, run the real enhancement modes from the Rust core, detect a
// blurry page, auto-crop to content, reorder, and write a correctly-sized
// multi-page PDF. That covers "photo of a document to clean PDF", which is
// most of what a scanner app is for.

import 'dart:async';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:file_selector/file_selector.dart';
import 'package:flutter/material.dart';

import '../../bridge/core.dart';
import '../../bridge/core_types.dart';

class ScannerPage extends StatefulWidget {
  const ScannerPage({super.key, required this.core});

  final OneDocCore core;

  @override
  State<ScannerPage> createState() => _ScannerPageState();
}

class _ScannerPageState extends State<ScannerPage> {
  final List<ScanDraft> _pages = [];
  EnhanceMode _mode = EnhanceMode.auto;
  double _dpi = 300;
  bool _busy = false;

  static const _imageGroup = XTypeGroup(
    label: 'Images',
    extensions: ['jpg', 'jpeg', 'png', 'bmp', 'gif', 'webp'],
  );

  Future<void> _import() async {
    final files = await openFiles(acceptedTypeGroups: const [_imageGroup]);
    if (files.isEmpty) return;

    setState(() => _busy = true);
    try {
      for (final f in files) {
        final bytes = await f.readAsBytes();
        // Flutter's own codecs decode to RGBA; the core does the pixel work.
        final codec = await ui.instantiateImageCodec(bytes);
        final frame = await codec.getNextFrame();
        final rgba = await frame.image.toByteData(
          format: ui.ImageByteFormat.rawRgba,
        );
        if (rgba == null) continue;

        final page = ScanDraft(
          name: f.name,
          width: frame.image.width,
          height: frame.image.height,
          original: rgba.buffer.asUint8List(),
        );
        page.sharpness = widget.core.imageSharpness(
          page.original,
          page.width,
          page.height,
        );
        frame.image.dispose();

        _applyMode(page);
        _pages.add(page);
      }
      setState(() {});
    } on Object catch (e) {
      _say('Could not import: $e');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  void _applyMode(ScanDraft page) {
    try {
      // Always enhance from the ORIGINAL, never from the last result, so
      // switching modes cannot compound losses.
      page.processed = _mode == EnhanceMode.none
          ? page.original
          : widget.core.enhanceImage(page.original, page.width, page.height, _mode);
      page.preview = null;
    } on OpError catch (e) {
      _say('Enhancement failed: ${e.message}');
    }
  }

  Future<void> _changeMode(EnhanceMode mode) async {
    setState(() {
      _mode = mode;
      _busy = true;
    });
    for (final p in _pages) {
      _applyMode(p);
    }
    if (mounted) setState(() => _busy = false);
  }

  Future<void> _save() async {
    if (_pages.isEmpty) return;
    final location = await getSaveLocation(
      suggestedName: 'scan.pdf',
      acceptedTypeGroups: const [XTypeGroup(label: 'PDF', extensions: ['pdf'])],
    );
    if (location == null) return;

    setState(() => _busy = true);
    try {
      final n = widget.core.scanToPdf(
        _pages.map((p) => p.toScanPage()).toList(),
        _dpi,
        location.path,
      );
      _say('Wrote $n page${n == 1 ? '' : 's'} to ${location.path}');
    } on OpError catch (e) {
      _say('Could not write the PDF — ${e.message}');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  void _say(String m) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(m)));
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final blurry = _pages.where((p) => p.isBlurry).length;

    return Scaffold(
      appBar: AppBar(
        title: const Text('Scan'),
        actions: [
          if (_pages.isNotEmpty)
            IconButton(
              tooltip: 'Remove all',
              onPressed: _busy ? null : () => setState(_pages.clear),
              icon: const Icon(Icons.delete_sweep_outlined),
            ),
        ],
      ),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 900),
          child: Column(
            children: [
              _controls(theme),
              if (blurry > 0)
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 16),
                  child: Card(
                    color: theme.colorScheme.tertiaryContainer,
                    child: Padding(
                      padding: const EdgeInsets.all(12),
                      child: Row(
                        children: [
                          const Icon(Icons.blur_on, size: 20),
                          const SizedBox(width: 8),
                          Expanded(
                            child: Text(
                              '$blurry page${blurry == 1 ? ' looks' : 's look'} blurry. '
                              'Retake before OCR if you can.',
                              style: theme.textTheme.bodySmall,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              if (_busy) const LinearProgressIndicator(),
              Expanded(child: _pageList(theme)),
            ],
          ),
        ),
      ),
      floatingActionButton: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.end,
        children: [
          if (_pages.isNotEmpty)
            FloatingActionButton.extended(
              heroTag: 'save',
              onPressed: _busy ? null : _save,
              icon: const Icon(Icons.picture_as_pdf),
              label: Text('Save PDF (${_pages.length})'),
            ),
          const SizedBox(height: 12),
          FloatingActionButton.extended(
            heroTag: 'add',
            onPressed: _busy ? null : _import,
            icon: const Icon(Icons.add_photo_alternate_outlined),
            label: const Text('Add images'),
          ),
        ],
      ),
    );
  }

  Widget _controls(ThemeData theme) => Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text('Enhancement', style: theme.textTheme.labelLarge),
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              children: [
                for (final m in EnhanceMode.values)
                  ChoiceChip(
                    label: Text(m.label),
                    selected: _mode == m,
                    onSelected: _busy ? null : (_) => _changeMode(m),
                  ),
              ],
            ),
            const SizedBox(height: 16),
            Row(
              children: [
                Text('Output resolution', style: theme.textTheme.labelLarge),
                const SizedBox(width: 16),
                Expanded(
                  child: Slider(
                    value: _dpi,
                    min: 72,
                    max: 600,
                    divisions: 11,
                    label: '${_dpi.round()} dpi',
                    onChanged: _busy ? null : (v) => setState(() => _dpi = v),
                  ),
                ),
                Text('${_dpi.round()} dpi'),
              ],
            ),
            Text(
              'Resolution sets the printed page size, not the image quality: '
              'at ${_dpi.round()} dpi an A4 scan needs '
              '${(8.27 * _dpi).round()} x ${(11.69 * _dpi).round()} pixels. '
              'Getting this wrong is why some apps produce PDFs that print at '
              'the wrong scale.',
              style: theme.textTheme.bodySmall,
            ),
          ],
        ),
      );

  Widget _pageList(ThemeData theme) {
    if (_pages.isEmpty) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(Icons.document_scanner_outlined,
                  size: 56, color: theme.colorScheme.outline),
              const SizedBox(height: 16),
              Text('Add photos of documents', style: theme.textTheme.titleMedium),
              const SizedBox(height: 8),
              Text(
                'Live camera capture and perspective correction are not built '
                'yet — camera needs the mobile toolchains, and dewarping needs '
                'OpenCV (plan section 12.3). Importing photos works now.',
                textAlign: TextAlign.center,
                style: theme.textTheme.bodySmall,
              ),
            ],
          ),
        ),
      );
    }

    return ReorderableListView.builder(
      padding: const EdgeInsets.fromLTRB(16, 0, 16, 160),
      itemCount: _pages.length,
      onReorderItem: (from, to) => setState(() {
        _pages.insert(to, _pages.removeAt(from));
      }),
      itemBuilder: (context, i) {
        final p = _pages[i];
        return Card(
          key: ValueKey(p),
          child: ListTile(
            leading: SizedBox(
              width: 48,
              height: 64,
              child: FutureBuilder<ui.Image>(
                future: p.previewImage(),
                builder: (context, snap) => snap.hasData
                    ? RawImage(image: snap.data, fit: BoxFit.cover)
                    : const ColoredBox(color: Color(0x22000000)),
              ),
            ),
            title: Text('${i + 1}. ${p.name}', overflow: TextOverflow.ellipsis),
            subtitle: Text(
              '${p.width} x ${p.height} px'
              '${p.isBlurry ? "  ·  blurry" : ""}',
            ),
            trailing: IconButton(
              icon: const Icon(Icons.close),
              onPressed: _busy ? null : () => setState(() => _pages.removeAt(i)),
            ),
          ),
        );
      },
    );
  }
}

/// A page in the scanning session, with its decoded preview cached.
///
/// Distinct from the bridge's `ScanPage` model: this keeps UI-only state
/// (name, cached preview) alongside the pixels.
class ScanDraft {
  ScanDraft({
    required this.name,
    required this.width,
    required this.height,
    required this.original,
  }) : processed = original;

  final String name;
  final int width;
  final int height;

  /// Untouched pixels. Enhancement always runs from here.
  final Uint8List original;
  Uint8List processed;
  double sharpness = -1;
  ui.Image? preview;

  bool get isBlurry => sharpness >= 0 && sharpness < 100.0;

  ScanPage toScanPage() {
    final p = ScanPage(
      width: width,
      height: height,
      original: original,
      sharpness: sharpness,
    );
    p.processed = processed;
    return p;
  }

  /// Decode a thumbnail of the *processed* pixels, so the list reflects the
  /// selected enhancement.
  Future<ui.Image> previewImage() async {
    final cached = preview;
    if (cached != null) return cached;
    final completer = Completer<ui.Image>();
    ui.decodeImageFromPixels(
      processed,
      width,
      height,
      ui.PixelFormat.rgba8888,
      completer.complete,
    );
    final img = await completer.future;
    preview = img;
    return img;
  }
}
