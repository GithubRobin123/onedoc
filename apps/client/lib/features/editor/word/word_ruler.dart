// The ruler: where the text starts, where it ends, and how to drag those.
//
// Plan reference: MASTER-PLAN.md §12.7.
//
// A ruler is not decoration. It is the only place in a word processor that
// shows, at a glance, the three numbers that decide where a line of text
// begins and ends:
//
//   - the page margins, drawn as the shaded zones at each end;
//   - the paragraph's left and right indents, as the square markers;
//   - its first-line indent, as the pointed marker on top.
//
// All three are draggable, and a drag snaps to an eighth of an inch — the
// same grid Word snaps to, which is why dragging feels precise rather than
// slippery. Holding the drag still reports the exact position in the tooltip
// above it, so a number can be hit exactly when it matters.

import 'package:flutter/material.dart';

import '../../../bridge/core_types.dart';
import 'word_layout.dart';

/// Which ruler marker is being dragged.
enum RulerHandle { firstLine, leftIndent, rightIndent, leftMargin, rightMargin }

/// Units shown along the ruler.
enum RulerUnits { inches, centimetres }

extension RulerUnitsLabel on RulerUnits {
  String get label => this == RulerUnits.inches ? 'in' : 'cm';

  /// Twips per whole unit.
  int get twipsPerUnit => this == RulerUnits.inches ? kTwipsPerInch : 567;

  /// How many minor ticks make up one unit.
  int get subdivisions => this == RulerUnits.inches ? 8 : 10;
}

/// The horizontal ruler above the page.
class WordRuler extends StatefulWidget {
  const WordRuler({
    super.key,
    required this.metrics,
    required this.page,
    required this.paragraph,
    required this.units,
    required this.onIndentChanged,
    required this.onMarginChanged,
    this.enabled = true,
  });

  final WordMetrics metrics;
  final WordPageSetup page;

  /// Formatting of the paragraph the caret is in, or null when none is
  /// selected — in which case the indent markers sit at the margins and are
  /// not draggable.
  final WordParaFormat? paragraph;

  final RulerUnits units;

  /// Reports new (left, firstLine, right) indents in twips.
  final void Function(int left, int firstLine, int right) onIndentChanged;

  /// Reports new (left, right) page margins in twips.
  final void Function(int left, int right) onMarginChanged;

  final bool enabled;

  static const double height = 26;

  @override
  State<WordRuler> createState() => _WordRulerState();
}

class _WordRulerState extends State<WordRuler> {
  RulerHandle? _dragging;
  double? _dragX;

  double get _pageWidthPx => widget.metrics.px(widget.page.width);

  /// X position, in pixels from the page's left edge, of each marker.
  double _xOf(RulerHandle handle) {
    final m = widget.metrics;
    final p = widget.paragraph;
    final left = m.px(widget.page.marginLeft);
    final right = _pageWidthPx - m.px(widget.page.marginRight);

    switch (handle) {
      case RulerHandle.leftMargin:
        return left;
      case RulerHandle.rightMargin:
        return right;
      case RulerHandle.leftIndent:
        return left + m.px(p?.indentLeft ?? 0);
      case RulerHandle.firstLine:
        return left + m.px((p?.indentLeft ?? 0) + (p?.indentFirstLine ?? 0));
      case RulerHandle.rightIndent:
        return right - m.px(p?.indentRight ?? 0);
    }
  }

  /// Snap a dragged position to the unit grid, unless it is nearly exact.
  int _snap(int twips) {
    final step = widget.units.twipsPerUnit ~/ widget.units.subdivisions;
    return ((twips / step).round() * step).clamp(-kTwipsPerInch * 4, kTwipsPerInch * 20);
  }

  void _onDrag(double localX) {
    final m = widget.metrics;
    final p = widget.paragraph ?? const WordParaFormat();
    final leftMargin = m.px(widget.page.marginLeft);
    final rightEdge = _pageWidthPx - m.px(widget.page.marginRight);

    setState(() => _dragX = localX);

    switch (_dragging) {
      case RulerHandle.leftIndent:
        final left = _snap(m.twips(localX - leftMargin)).clamp(0, 1 << 20);
        widget.onIndentChanged(left, p.indentFirstLine, p.indentRight);
        break;
      case RulerHandle.firstLine:
        final first = _snap(m.twips(localX - leftMargin) - p.indentLeft);
        widget.onIndentChanged(p.indentLeft, first, p.indentRight);
        break;
      case RulerHandle.rightIndent:
        final right = _snap(m.twips(rightEdge - localX)).clamp(0, 1 << 20);
        widget.onIndentChanged(p.indentLeft, p.indentFirstLine, right);
        break;
      case RulerHandle.leftMargin:
        final left = _snap(m.twips(localX)).clamp(0, widget.page.width ~/ 2);
        widget.onMarginChanged(left, widget.page.marginRight);
        break;
      case RulerHandle.rightMargin:
        final right =
            _snap(m.twips(_pageWidthPx - localX)).clamp(0, widget.page.width ~/ 2);
        widget.onMarginChanged(widget.page.marginLeft, right);
        break;
      case null:
        break;
    }
  }

  /// The marker nearest [x], if one is within grabbing distance.
  RulerHandle? _hitTest(double x) {
    const grab = 9.0;
    RulerHandle? best;
    var bestDistance = grab;

    // Indent markers first: they sit on top of the margin boundaries, and a
    // user reaching for an indent should not get a margin instead.
    final order = widget.paragraph == null
        ? [RulerHandle.leftMargin, RulerHandle.rightMargin]
        : [
            RulerHandle.firstLine,
            RulerHandle.leftIndent,
            RulerHandle.rightIndent,
            RulerHandle.leftMargin,
            RulerHandle.rightMargin,
          ];

    for (final handle in order) {
      final d = (x - _xOf(handle)).abs();
      if (d < bestDistance) {
        bestDistance = d;
        best = handle;
      }
    }
    return best;
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final width = _pageWidthPx;

    return SizedBox(
      width: width,
      height: WordRuler.height,
      child: MouseRegion(
        cursor: widget.enabled
            ? SystemMouseCursors.resizeLeftRight
            : MouseCursor.defer,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onHorizontalDragStart: !widget.enabled
              ? null
              : (details) {
                  final handle = _hitTest(details.localPosition.dx);
                  if (handle != null) {
                    setState(() {
                      _dragging = handle;
                      _dragX = details.localPosition.dx;
                    });
                  }
                },
          onHorizontalDragUpdate: !widget.enabled
              ? null
              : (details) {
                  if (_dragging != null) _onDrag(details.localPosition.dx);
                },
          onHorizontalDragEnd: (_) => setState(() {
            _dragging = null;
            _dragX = null;
          }),
          child: CustomPaint(
            painter: _RulerPainter(
              metrics: widget.metrics,
              page: widget.page,
              paragraph: widget.paragraph,
              units: widget.units,
              theme: theme,
              dragging: _dragging,
              dragX: _dragX,
            ),
          ),
        ),
      ),
    );
  }
}

class _RulerPainter extends CustomPainter {
  _RulerPainter({
    required this.metrics,
    required this.page,
    required this.paragraph,
    required this.units,
    required this.theme,
    required this.dragging,
    required this.dragX,
  });

  final WordMetrics metrics;
  final WordPageSetup page;
  final WordParaFormat? paragraph;
  final RulerUnits units;
  final ThemeData theme;
  final RulerHandle? dragging;
  final double? dragX;

  @override
  void paint(Canvas canvas, Size size) {
    final cs = theme.colorScheme;
    final inMargin = Paint()..color = cs.surfaceContainerHighest;
    final inBody = Paint()..color = cs.surface;
    final tick = Paint()
      ..color = cs.onSurfaceVariant.withValues(alpha: 0.65)
      ..strokeWidth = 1;

    final left = metrics.px(page.marginLeft);
    final right = size.width - metrics.px(page.marginRight);

    // The body of the ruler: light where text can go, shaded where it cannot.
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromLTWH(0, 4, size.width, size.height - 8),
        const Radius.circular(2),
      ),
      inMargin,
    );
    canvas.drawRect(Rect.fromLTRB(left, 4, right, size.height - 4), inBody);

    // Ticks, numbered every whole unit and counted outward from the left
    // margin — which is where the text actually starts, and is why a Word
    // ruler reads "0" at the margin rather than at the paper edge.
    final perUnit = metrics.px(units.twipsPerUnit);
    final minor = perUnit / units.subdivisions;
    if (minor >= 2) {
      for (var direction = -1; direction <= 1; direction += 2) {
        for (var step = direction < 0 ? 1 : 0;; step++) {
          final x = left + direction * step * minor;
          if (x < -1 || x > size.width + 1) break;
          final isUnit = step % units.subdivisions == 0;
          final isHalf = step % (units.subdivisions ~/ 2) == 0;

          if (isUnit && step != 0) {
            _paintNumber(canvas, x, size, step ~/ units.subdivisions);
          } else if (isUnit) {
            _paintNumber(canvas, x, size, 0);
          } else {
            final h = isHalf ? 5.0 : 3.0;
            canvas.drawLine(
              Offset(x, size.height / 2 - h / 2),
              Offset(x, size.height / 2 + h / 2),
              tick,
            );
          }
          if (step > 400) break; // a page is never this wide; a guard, not a limit
        }
      }
    }

    _paintMarkers(canvas, size, left, right);

    if (dragging != null && dragX != null) {
      final guide = Paint()
        ..color = cs.primary.withValues(alpha: 0.7)
        ..strokeWidth = 1;
      canvas.drawLine(Offset(dragX!, 0), Offset(dragX!, size.height), guide);
      _paintReadout(canvas, size, left);
    }
  }

  void _paintNumber(Canvas canvas, double x, Size size, int value) {
    final painter = TextPainter(
      text: TextSpan(
        text: value == 0 ? '0' : '${value.abs()}',
        style: TextStyle(
          fontSize: 9,
          color: theme.colorScheme.onSurfaceVariant,
          fontFeatures: const [FontFeature.tabularFigures()],
        ),
      ),
      textDirection: TextDirection.ltr,
    )..layout();
    painter.paint(
      canvas,
      Offset(x - painter.width / 2, size.height / 2 - painter.height / 2),
    );
  }

  /// The indent and margin markers.
  void _paintMarkers(Canvas canvas, Size size, double left, double right) {
    final cs = theme.colorScheme;
    final fill = Paint()..color = cs.primary;
    final edge = Paint()
      ..color = cs.surface
      ..style = PaintingStyle.stroke
      ..strokeWidth = 1;

    final p = paragraph;
    if (p == null) return;

    final leftIndent = left + metrics.px(p.indentLeft);
    final firstLine = left + metrics.px(p.indentLeft + p.indentFirstLine);
    final rightIndent = right - metrics.px(p.indentRight);

    // First line: a downward-pointing house, as every word processor draws it.
    final top = Path()
      ..moveTo(firstLine - 5, 2)
      ..lineTo(firstLine + 5, 2)
      ..lineTo(firstLine + 5, 7)
      ..lineTo(firstLine, 12)
      ..lineTo(firstLine - 5, 7)
      ..close();
    canvas.drawPath(top, fill);
    canvas.drawPath(top, edge);

    // Left and right indents: upward-pointing.
    for (final x in [leftIndent, rightIndent]) {
      final marker = Path()
        ..moveTo(x - 5, size.height - 2)
        ..lineTo(x + 5, size.height - 2)
        ..lineTo(x + 5, size.height - 7)
        ..lineTo(x, size.height - 12)
        ..lineTo(x - 5, size.height - 7)
        ..close();
      canvas.drawPath(marker, fill);
      canvas.drawPath(marker, edge);
    }
  }

  /// The exact position under the cursor while dragging.
  void _paintReadout(Canvas canvas, Size size, double left) {
    final twips = metrics.twips(dragX! - left);
    final value = twips / units.twipsPerUnit;
    final painter = TextPainter(
      text: TextSpan(
        text: '${value.toStringAsFixed(2)} ${units.label}',
        style: TextStyle(
          fontSize: 10,
          color: theme.colorScheme.onInverseSurface,
        ),
      ),
      textDirection: TextDirection.ltr,
    )..layout();

    final box = Rect.fromLTWH(
      (dragX! + 8).clamp(0, size.width - painter.width - 12),
      2,
      painter.width + 8,
      painter.height + 4,
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(box, const Radius.circular(3)),
      Paint()..color = theme.colorScheme.inverseSurface,
    );
    painter.paint(canvas, Offset(box.left + 4, box.top + 2));
  }

  @override
  bool shouldRepaint(_RulerPainter old) =>
      old.metrics.zoom != metrics.zoom ||
      old.page != page ||
      old.paragraph != paragraph ||
      old.units != units ||
      old.dragging != dragging ||
      old.dragX != dragX ||
      old.theme.brightness != theme.brightness;
}
