import 'package:flutter/material.dart';

import '../models/ephemeris_models.dart';

/// Draws recognition boxes (canonical 1920x1080 coordinates) over a 16:9 frame,
/// plus an optional marker where the last tap landed.
class RoiOverlayPainter extends CustomPainter {
  final List<RoiBoxModel> boxes;
  final Offset? lastTap;

  /// Hub-page previews carry long explanatory labels. Compact mode keeps one
  /// short line inside its own box and shows forbidden zones as a plain tint.
  final bool compact;

  RoiOverlayPainter(this.boxes, {this.lastTap, this.compact = false});

  static const String _zonePrefix = '[禁區]';

  /// `[紅點] 底欄・公會（說明）` -> `公會`.
  static String shortLabel(String label) {
    var text = label.replaceFirst('[紅點] ', '');
    final separator = text.indexOf('・');
    if (separator >= 0) text = text.substring(separator + 1);
    final note = text.indexOf('（');
    if (note > 0) text = text.substring(0, note);
    return text;
  }

  @override
  void paint(Canvas canvas, Size size) {
    final sx = size.width / 1920.0;
    final sy = size.height / 1080.0;

    for (final box in boxes) {
      if (box.width <= 0 || box.height <= 0) continue;
      final rect = Rect.fromLTWH(
          box.x * sx, box.y * sy, box.width * sx, box.height * sy);
      final zone = compact && box.label.startsWith(_zonePrefix);
      if (zone) {
        canvas.drawRect(
          rect,
          Paint()..color = Color(box.colorArgb).withAlpha(0x40),
        );
      }
      final paint = Paint()
        ..color = Color(box.colorArgb)
        ..style = PaintingStyle.stroke
        ..strokeWidth = zone ? 1.0 : (compact ? 1.5 : 2.0);
      canvas.drawRect(rect, paint);
      if (zone) continue;

      final tp = TextPainter(
        text: TextSpan(
          text: compact ? shortLabel(box.label) : box.label,
          style: TextStyle(
            color: Color(box.colorArgb),
            fontSize: 10,
            fontWeight: FontWeight.bold,
            backgroundColor: Colors.black87,
          ),
        ),
        textDirection: TextDirection.ltr,
        maxLines: compact ? 1 : null,
        ellipsis: compact ? '…' : null,
      )..layout(
          maxWidth: compact
              ? (rect.width - 2).clamp(0.0, 260.0)
              : rect.width.clamp(60.0, 260.0));
      final inset = compact ? 1.0 : 2.0;
      tp.paint(canvas, Offset(rect.left + inset, rect.top + inset));
    }

    final tap = lastTap;
    if (tap != null) {
      final centre = Offset(tap.dx * sx, tap.dy * sy);
      canvas.drawCircle(
        centre,
        11,
        Paint()
          ..color = Colors.black87
          ..style = PaintingStyle.stroke
          ..strokeWidth = 5,
      );
      canvas.drawCircle(
        centre,
        11,
        Paint()
          ..color = Colors.yellowAccent
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2.5,
      );
      canvas.drawCircle(centre, 3, Paint()..color = Colors.yellowAccent);
    }
  }

  @override
  bool shouldRepaint(covariant RoiOverlayPainter oldDelegate) =>
      oldDelegate.boxes != boxes ||
      oldDelegate.lastTap != lastTap ||
      oldDelegate.compact != compact;
}
