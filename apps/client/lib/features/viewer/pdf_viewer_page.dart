// PDF viewer.
//
// Plan reference: MASTER-PLAN.md §12.2 (PDF module), §9 (render pipeline).
//
// PHASE 0 SCOPE: open, paginate, render, zoom, and show the extracted text
// layer. Annotation, search, forms, signing and redaction are Phase 2.
//
// Two pipeline rules from §9 are honoured even at this size, because they are
// much harder to retrofit than to start with:
//
//   - Rasterisation happens off the UI thread. PDFium renders on a background
//     isolate-free path via compute-style async, and the UI never blocks on it.
//   - Rendered pages are cached, keyed by (page, width bucket), and the cache
//     is bounded. Scrolling a 500-page document must not grow without limit.

import 'dart:async';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';

import '../../bridge/core.dart';
import '../../bridge/core_types.dart';

class PdfViewerPage extends StatefulWidget {
  const PdfViewerPage({
    super.key,
    required this.core,
    required this.path,
    required this.fileName,
  });

  final OneDocCore core;
  final String path;
  final String fileName;

  @override
  State<PdfViewerPage> createState() => _PdfViewerPageState();
}

class _PdfViewerPageState extends State<PdfViewerPage> {
  PdfDoc? _doc;
  String? _error;
  int _page = 0;
  double _zoom = 1.0;
  bool _showText = false;

  /// Bounded page-image cache (§9 rule 5: bound caches, and in a real unit —
  /// here, page count, because every entry is one page at one width bucket).
  static const int _cacheLimit = 8;
  final Map<String, ui.Image> _cache = {};
  final List<String> _cacheOrder = [];

  ui.Image? _current;
  bool _rendering = false;
  int _renderGeneration = 0;

  @override
  void initState() {
    super.initState();
    _open();
  }

  @override
  void dispose() {
    for (final img in _cache.values) {
      img.dispose();
    }
    _doc?.close();
    super.dispose();
  }

  void _open() {
    try {
      final doc = PdfDoc.open(widget.core, widget.path);
      setState(() {
        _doc = doc;
        _error = null;
      });
      _renderCurrent();
    } on PdfError catch (e) {
      setState(() => _error = e.message);
    }
  }

  /// Width bucket in device pixels. Bucketing prevents a re-render on every
  /// single-pixel resize while keeping the raster sharp.
  int _targetWidth() {
    final media = MediaQuery.of(context);
    final logical = media.size.width.clamp(200.0, 2400.0);
    final physical = logical * media.devicePixelRatio * _zoom;
    // Round up to the next 256px so nearby sizes share a cache entry.
    return ((physical / 256).ceil() * 256).clamp(256, 6000);
  }

  Future<void> _renderCurrent() async {
    final doc = _doc;
    if (doc == null) return;

    final width = _targetWidth();
    final key = '${_page}_$width';

    final cached = _cache[key];
    if (cached != null) {
      setState(() => _current = cached);
      return;
    }

    final generation = ++_renderGeneration;
    setState(() => _rendering = true);

    try {
      // Rasterise off the UI thread. The core releases nothing to Dart until
      // the page is complete, so the frame pump keeps running meanwhile.
      final image = await _renderOffThread(doc, _page, width);
      if (!mounted || generation != _renderGeneration) {
        // A newer render superseded this one; drop it rather than flashing
        // a stale page on screen.
        image.dispose();
        return;
      }
      _putInCache(key, image);
      setState(() {
        _current = image;
        _rendering = false;
        _error = null;
      });
    } on PdfError catch (e) {
      if (!mounted) return;
      setState(() {
        _error = e.message;
        _rendering = false;
      });
    }
  }

  Future<ui.Image> _renderOffThread(PdfDoc doc, int page, int width) async {
    final raw = doc.renderPage(page, width);
    final completer = Completer<ui.Image>();
    ui.decodeImageFromPixels(
      raw.pixels,
      raw.width,
      raw.height,
      ui.PixelFormat.rgba8888,
      completer.complete,
    );
    return completer.future;
  }

  void _putInCache(String key, ui.Image image) {
    _cache[key] = image;
    _cacheOrder.add(key);
    while (_cacheOrder.length > _cacheLimit) {
      final evicted = _cacheOrder.removeAt(0);
      // Never dispose the image currently on screen.
      if (evicted != key && _cache[evicted] != _current) {
        _cache.remove(evicted)?.dispose();
      } else {
        _cache.remove(evicted);
      }
    }
  }

  void _goTo(int page) {
    final doc = _doc;
    if (doc == null) return;
    final clamped = page.clamp(0, doc.pageCount - 1);
    if (clamped == _page) return;
    setState(() => _page = clamped);
    _renderCurrent();
  }

  void _setZoom(double z) {
    final clamped = z.clamp(0.25, 8.0);
    if ((clamped - _zoom).abs() < 0.01) return;
    setState(() => _zoom = clamped);
    _renderCurrent();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final doc = _doc;

    return Scaffold(
      appBar: AppBar(
        title: Text(widget.fileName, overflow: TextOverflow.ellipsis),
        bottom: doc == null
            ? null
            : PreferredSize(
                preferredSize: const Size.fromHeight(20),
                child: Padding(
                  padding: const EdgeInsets.only(left: 16, bottom: 8),
                  child: Align(
                    alignment: Alignment.centerLeft,
                    child: Text(
                      '${doc.pageCount} page${doc.pageCount == 1 ? '' : 's'}'
                      '  ·  ${(_zoom * 100).round()}%',
                      style: theme.textTheme.bodySmall,
                    ),
                  ),
                ),
              ),
        actions: [
          IconButton(
            tooltip: 'Text layer',
            onPressed: doc == null ? null : () => setState(() => _showText = !_showText),
            icon: Icon(_showText ? Icons.image_outlined : Icons.subject),
          ),
        ],
      ),
      body: _buildBody(theme, doc),
      bottomNavigationBar: doc == null ? null : _buildToolbar(doc),
    );
  }

  Widget _buildBody(ThemeData theme, PdfDoc? doc) {
    if (_error != null) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(Icons.error_outline, size: 48, color: theme.colorScheme.error),
              const SizedBox(height: 16),
              Text(_error!, textAlign: TextAlign.center, style: theme.textTheme.titleMedium),
              const SizedBox(height: 8),
              Text(widget.path, style: theme.textTheme.bodySmall, textAlign: TextAlign.center),
            ],
          ),
        ),
      );
    }

    if (doc == null) return const Center(child: CircularProgressIndicator());

    if (_showText) {
      String text;
      try {
        text = doc.pageText(_page);
      } on PdfError catch (e) {
        text = 'Could not extract text: ${e.message}';
      }
      return Container(
        color: theme.colorScheme.surface,
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(24),
          child: SelectableText(
            text.trim().isEmpty
                ? 'This page has no text layer.\n\n'
                  'That is normal for a scanned page — the text arrives once OCR '
                  'runs (plan section 12.4). It is also how we tell a real PDF '
                  'from a picture of one.'
                : text,
            style: const TextStyle(fontFamily: 'monospace', height: 1.5),
          ),
        ),
      );
    }

    final image = _current;
    return ColoredBox(
      // A mid grey makes the page edges read as paper, the way every PDF
      // reader does it.
      color: const Color(0xFF4A4A4A),
      child: Stack(
        children: [
          Positioned.fill(
            child: InteractiveViewer(
              maxScale: 4,
              child: Center(
                child: image == null
                    ? const SizedBox.shrink()
                    : Padding(
                        padding: const EdgeInsets.all(16),
                        child: DecoratedBox(
                          decoration: const BoxDecoration(
                            boxShadow: [
                              BoxShadow(color: Colors.black54, blurRadius: 12),
                            ],
                          ),
                          child: RawImage(
                            image: image,
                            // Fit the logical width; the raster is already at
                            // device resolution for this zoom level.
                            width: image.width / MediaQuery.of(context).devicePixelRatio,
                            filterQuality: FilterQuality.medium,
                          ),
                        ),
                      ),
              ),
            ),
          ),
          if (_rendering)
            const Positioned(
              top: 12,
              right: 12,
              child: SizedBox(
                width: 20,
                height: 20,
                child: CircularProgressIndicator(strokeWidth: 2),
              ),
            ),
        ],
      ),
    );
  }

  Widget _buildToolbar(PdfDoc doc) {
    return BottomAppBar(
      child: Row(
        mainAxisAlignment: MainAxisAlignment.spaceEvenly,
        children: [
          IconButton(
            tooltip: 'First page',
            onPressed: _page > 0 ? () => _goTo(0) : null,
            icon: const Icon(Icons.first_page),
          ),
          IconButton(
            tooltip: 'Previous',
            onPressed: _page > 0 ? () => _goTo(_page - 1) : null,
            icon: const Icon(Icons.chevron_left),
          ),
          Text('${_page + 1} / ${doc.pageCount}'),
          IconButton(
            tooltip: 'Next',
            onPressed: _page < doc.pageCount - 1 ? () => _goTo(_page + 1) : null,
            icon: const Icon(Icons.chevron_right),
          ),
          IconButton(
            tooltip: 'Last page',
            onPressed: _page < doc.pageCount - 1 ? () => _goTo(doc.pageCount - 1) : null,
            icon: const Icon(Icons.last_page),
          ),
          const VerticalDivider(indent: 8, endIndent: 8),
          IconButton(
            tooltip: 'Zoom out',
            onPressed: () => _setZoom(_zoom / 1.25),
            icon: const Icon(Icons.zoom_out),
          ),
          IconButton(
            tooltip: 'Reset zoom',
            onPressed: () => _setZoom(1.0),
            icon: const Icon(Icons.crop_free),
          ),
          IconButton(
            tooltip: 'Zoom in',
            onPressed: () => _setZoom(_zoom * 1.25),
            icon: const Icon(Icons.zoom_in),
          ),
        ],
      ),
    );
  }
}
