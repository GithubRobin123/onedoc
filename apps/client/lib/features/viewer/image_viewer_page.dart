// Image viewer.
//
// Plan reference: MASTER-PLAN.md §12.5 / §3.2 (images are v1.0 scope).
//
// Decoding is Flutter's, not ours: it has platform codecs for JPEG, PNG, GIF,
// BMP and WebP already, and adding a Rust decoder would mean auditing another
// image parser for no user-visible gain. HEIC and multipage TIFF are the
// exceptions that will need the core (§12.5) and are reported honestly here
// rather than shown broken.

import 'dart:io';

import 'package:flutter/material.dart';

class ImageViewerPage extends StatefulWidget {
  const ImageViewerPage({super.key, required this.path, required this.fileName});

  final String path;
  final String fileName;

  @override
  State<ImageViewerPage> createState() => _ImageViewerPageState();
}

class _ImageViewerPageState extends State<ImageViewerPage> {
  final _controller = TransformationController();

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final file = File(widget.path);

    return Scaffold(
      appBar: AppBar(
        title: Text(widget.fileName, overflow: TextOverflow.ellipsis),
        actions: [
          IconButton(
            tooltip: 'Reset zoom',
            onPressed: () => _controller.value = Matrix4.identity(),
            icon: const Icon(Icons.crop_free),
          ),
        ],
      ),
      body: ColoredBox(
        color: const Color(0xFF303030),
        child: Center(
          child: InteractiveViewer(
            transformationController: _controller,
            minScale: 0.1,
            maxScale: 12,
            child: Image.file(
              file,
              filterQuality: FilterQuality.medium,
              frameBuilder: (context, child, frame, wasSync) {
                if (frame == null && !wasSync) {
                  return const Padding(
                    padding: EdgeInsets.all(48),
                    child: CircularProgressIndicator(),
                  );
                }
                return child;
              },
              errorBuilder: (context, error, stack) => Padding(
                padding: const EdgeInsets.all(32),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    const Icon(Icons.broken_image_outlined,
                        size: 56, color: Colors.white70),
                    const SizedBox(height: 16),
                    Text(
                      'This image format is identified but not yet decodable '
                      'in-app.',
                      textAlign: TextAlign.center,
                      style: theme.textTheme.titleMedium
                          ?.copyWith(color: Colors.white),
                    ),
                    const SizedBox(height: 8),
                    Text(
                      'HEIC and multipage TIFF need the platform decoders wired '
                      'through the core (plan section 12.5).',
                      textAlign: TextAlign.center,
                      style: theme.textTheme.bodySmall
                          ?.copyWith(color: Colors.white60),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
      bottomNavigationBar: BottomAppBar(
        height: 48,
        padding: const EdgeInsets.symmetric(horizontal: 16),
        child: Row(
          children: [
            FutureBuilder<int>(
              future: file.exists().then((e) => e ? file.length() : 0),
              builder: (context, snap) => Text(
                snap.hasData ? _human(snap.data!) : '',
                style: theme.textTheme.bodySmall,
              ),
            ),
            const Spacer(),
            Text('pinch or scroll to zoom', style: theme.textTheme.bodySmall),
          ],
        ),
      ),
    );
  }

  static String _human(int b) {
    if (b >= 1024 * 1024) return '${(b / (1024 * 1024)).toStringAsFixed(1)} MB';
    if (b >= 1024) return '${(b / 1024).toStringAsFixed(1)} KB';
    return '$b B';
  }
}

\n