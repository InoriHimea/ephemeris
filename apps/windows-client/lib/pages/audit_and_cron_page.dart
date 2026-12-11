import 'package:flutter/material.dart';
import '../services/daemon_service.dart';

/// Rolling 500-entry Audit Log + Screenshot Replay & Cron Schedule Config (`T3-11`, `FEAT-UI-05`).
class AuditAndCronPage extends StatefulWidget {
  final DaemonService daemon;
  const AuditAndCronPage({super.key, required this.daemon});

  @override
  State<AuditAndCronPage> createState() => _AuditAndCronPageState();
}

class _AuditAndCronPageState extends State<AuditAndCronPage> {
  @override
  Widget build(BuildContext context) {
    final logs = widget.daemon.auditLogs;
    final crons = widget.daemon.cronSchedules;

    return Padding(
      padding: const EdgeInsets.all(16),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          // Left: 500-entry rolling audit log & confirmation screenshot replay
          Expanded(
            flex: 3,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text('滚动审计日志与确认框截图回放（单号上限 500 条）',
                    style: Theme.of(context).textTheme.titleLarge),
                const SizedBox(height: 12),
                Expanded(
                  child: ListView.builder(
                    itemCount: logs.length,
                    itemBuilder: (context, i) {
                      final entry = logs[i];
                      return Card(
                        margin: const EdgeInsets.only(bottom: 8),
                        child: ListTile(
                          leading: Icon(
                            entry.eventType.startsWith('PANIC')
                                ? Icons.error_outline
                                : Icons.fact_check_outlined,
                            color: entry.eventType.startsWith('PANIC')
                                ? Colors.red
                                : Colors.teal,
                          ),
                          title: Text('[${entry.eventType}] ${entry.summaryText}'),
                          subtitle: Text(
                            '#${entry.auditId} · ${entry.pluginId} · ${entry.timestamp.toIso8601String()}'
                            '${entry.screenshotPath != null ? '\n截图：${entry.screenshotPath}' : ''}',
                          ),
                        ),
                      );
                    },
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(width: 16),
          // Right: Cron schedules (Asia/Shanghai)
          Expanded(
            flex: 2,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text('后台定时巡检计划 (Cron)', style: Theme.of(context).textTheme.titleLarge),
                const SizedBox(height: 12),
                Expanded(
                  child: ListView.builder(
                    itemCount: crons.length,
                    itemBuilder: (context, i) {
                      final sched = crons[i];
                      return Card(
                        child: SwitchListTile(
                          title: Text('${sched.accountProfileId} · ${sched.cronExpr}'),
                          subtitle: Text(
                            '时区：${sched.timezone}\n任务链：${sched.pluginPipeline.join(' ➔ ')}',
                          ),
                          value: sched.enabled,
                          onChanged: (v) => setState(() => sched.enabled = v),
                        ),
                      );
                    },
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
