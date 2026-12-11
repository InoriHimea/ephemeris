import 'package:flutter/material.dart';
import '../models/ephemeris_models.dart';
import '../services/daemon_service.dart';

/// Multi-instance concurrent live preview console + ROI overlay painter (`T1-14`).
class DashboardPage extends StatefulWidget {
  final DaemonService daemon;
  const DashboardPage({super.key, required this.daemon});

  @override
  State<DashboardPage> createState() => _DashboardPageState();
}

class _DashboardPageState extends State<DashboardPage> {
  int _selectedSessionIndex = 0;
  bool _showRoiOverlay = true;

  @override
  Widget build(BuildContext context) {
    final sessions = widget.daemon.sessions;
    final active = sessions.isNotEmpty
        ? sessions[_selectedSessionIndex.clamp(0, sessions.length - 1)]
        : null;

    return Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Text('多开并发实时监控台', style: Theme.of(context).textTheme.headlineSmall),
              const Spacer(),
              FilterChip(
                label: const Text('ROI 调试框叠加'),
                selected: _showRoiOverlay,
                onSelected: (v) => setState(() => _showRoiOverlay = v),
              ),
              const SizedBox(width: 12),
              FilledButton.icon(
                style: FilledButton.styleFrom(backgroundColor: Colors.red.shade700),
                onPressed: () => widget.daemon.triggerGlobalPanicStop('UI_F12_PANIC_BUTTON'),
                icon: const Icon(Icons.emergency_share),
                label: const Text('全局急停 (F12)'),
              ),
            ],
          ),
          const SizedBox(height: 12),
          // Multi-session concurrent tab bar
          Wrap(
            spacing: 8,
            children: [
              for (var i = 0; i < sessions.length; i++)
                ChoiceChip(
                  label: Text(
                    '${sessions[i].accountProfileId} · ${sessions[i].deviceUri} [${sessions[i].state}]',
                  ),
                  selected: _selectedSessionIndex == i,
                  onSelected: (_) => setState(() => _selectedSessionIndex = i),
                ),
            ],
          ),
          const SizedBox(height: 16),
          if (active != null)
            Expanded(
              child: Card(
                clipBehavior: Clip.antiAlias,
                child: Column(
                  children: [
                    ListTile(
                      leading: const Icon(Icons.videocam_outlined),
                      title: Text('${active.deviceUri} (${active.gameId})'),
                      subtitle: Text(
                        '步骤：${active.currentStep} · 进度：${active.progressPct}% · Dry-Run: ${active.dryRun}',
                      ),
                      trailing: Chip(label: Text(active.state)),
                    ),
                    Expanded(
                      child: Container(
                        color: const Color(0xFF0F172A),
                        width: double.infinity,
                        child: AspectRatio(
                          aspectRatio: 16 / 9,
                          child: Stack(
                            fit: StackFit.expand,
                            children: [
                              const Center(
                                child: Text(
                                  'EPHRGBA1 共享内存零编码 GPU 纹理预览画布 (1920×1080)',
                                  style: TextStyle(color: Colors.white70),
                                ),
                              ),
                              if (_showRoiOverlay)
                                CustomPaint(
                                  painter: _RoiOverlayPainter(widget.daemon.previewRoiBoxes),
                                ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class _RoiOverlayPainter extends CustomPainter {
  final List<RoiBoxModel> boxes;
  _RoiOverlayPainter(this.boxes);

  @override
  void paint(Canvas canvas, Size size) {
    final sx = size.width / 1920.0;
    final sy = size.height / 1080.0;

    for (final box in boxes) {
      final rect = Rect.fromLTWH(box.x * sx, box.y * sy, box.width * sx, box.height * sy);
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
            fontSize: 11,
            fontWeight: FontWeight.bold,
            backgroundColor: Colors.black87,
          ),
        ),
        textDirection: TextDirection.ltr,
      )..layout();
      tp.paint(canvas, Offset(rect.left + 2, rect.top + 2));
    }
  }

  @override
  bool shouldRepaint(covariant _RoiOverlayPainter oldDelegate) => oldDelegate.boxes != boxes;
}
