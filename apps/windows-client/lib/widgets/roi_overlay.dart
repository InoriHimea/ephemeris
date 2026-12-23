import 'package:flutter/material.dart';

import '../models/ephemeris_models.dart';

/// Draws recognition boxes (canonical 1920x1080 coordinates) over a 16:9 frame,
/// plus an optional marker where the last tap landed.
class RoiOverlayPainter extends CustomPainter {
  final List<RoiBoxModel> boxes;
  final Offset? lastTap;

  RoiOverlayPainter(this.boxes, {this.lastTap});

  @override
  void paint(Canvas canvas, Size size) {
    final sx = size.width / 1920.0;
    final sy = size.height / 1080.0;

    for (final box in boxes) {
      if (box.width <= 0 || box.height <= 0) continue;
      final rect = Rect.fromLTWH(
          box.x * sx, box.y * sy, box.width * sx, box.height * sy);
      final paint = Paint()
        ..color = Color(box.colorArgb)
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2.0;
      canvas.drawRect(rect, paint);

      final tp = TextPainter(
        text: TextSpan(
          text: box.label,
          style: TextStyle(
            color: Color(box.colorArgb),
            fontSize: 10,
            fontWeight: FontWeight.bold,
            backgroundColor: Colors.black87,
          ),
        ),
        textDirection: TextDirection.ltr,
      )..layout(maxWidth: rect.width.clamp(60.0, 260.0));
      tp.paint(canvas, Offset(rect.left + 2, rect.top + 2));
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
      oldDelegate.boxes != boxes || oldDelegate.lastTap != lastTap;
}
