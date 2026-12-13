import 'dart:io';
import 'package:flutter/material.dart';
import '../models/ephemeris_models.dart';
import '../services/daemon_service.dart';

/// Rolling 500-entry SQLite Audit Log + Screenshot Replay & Cron Schedule Config (`T3-11`, `FEAT-UI-05`).
class AuditAndCronPage extends StatefulWidget {
  final DaemonService daemon;
  const AuditAndCronPage({super.key, required this.daemon});

  @override
  State<AuditAndCronPage> createState() => _AuditAndCronPageState();
}

class _AuditAndCronPageState extends State<AuditAndCronPage> {
  @override
  Widget build(BuildContext context) {
    final daemon = widget.daemon;
    final logs = daemon.auditLogs;
    final crons = daemon.cronSchedules;

    return Padding(
      padding: const EdgeInsets.all(16),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          // Left: 500-entry rolling audit log & screenshot replay
          Expanded(
            flex: 3,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Text(
                      '滚动审计日志与截图回放 (${logs.length})',
                      style: Theme.of(context).textTheme.titleLarge,
                    ),
                    const Spacer(),
                    IconButton(
                      tooltip: '刷新审计日志',
                      icon: const Icon(Icons.refresh),
                      onPressed: daemon.connected ? daemon.refreshGalleryAndAudit : null,
                    ),
                  ],
                ),
                const SizedBox(height: 12),
                Expanded(
                  child: logs.isEmpty
                      ? const Center(
                          child: Text(
                            '暂无审计记录。执行一次实机盘点后将自动写入 SQLite 并附带调试截图。',
                            style: TextStyle(color: Colors.blueGrey),
                          ),
                        )
                      : ListView.builder(
                          itemCount: logs.length,
                          itemBuilder: (context, i) {
                            final entry = logs[i];
                            final shotPath = entry.screenshotPath;
                            final hasShot = shotPath != null && File(shotPath).existsSync();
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
                                  '#${entry.auditId} · ${entry.pluginId} · ${entry.timestamp.toLocal()}',
                                ),
                                trailing: hasShot
                                    ? TextButton.icon(
                                        onPressed: () =>
                                            _showScreenshotDialog(context, shotPath),
                                        icon: const Icon(Icons.image_outlined, size: 18),
                                        label: const Text('查看截图'),
                                      )
                                    : null,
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
                Row(
                  children: [
                    Text('后台定时巡检计划 (Cron)', style: Theme.of(context).textTheme.titleLarge),
                    const Spacer(),
                    FilledButton.tonalIcon(
                      onPressed: daemon.connected ? () => _showAddCronDialog(context) : null,
                      icon: const Icon(Icons.add),
                      label: const Text('新增'),
                    ),
                  ],
                ),
                const SizedBox(height: 12),
                Expanded(
                  child: crons.isEmpty
                      ? const Center(
                          child: Text(
                            '尚未配置定时巡检。点击右上角「新增」创建每日只读盘点计划。',
                            style: TextStyle(color: Colors.blueGrey),
                          ),
                        )
                      : ListView.builder(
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
                                onChanged: (v) async {
                                  sched.enabled = v;
                                  await daemon.upsertCronSchedule(sched);
                                },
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

  Future<void> _showScreenshotDialog(BuildContext context, String path) async {
    await showDialog<void>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('审计快照回放'),
        content: SizedBox(
          width: 820,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(path, style: const TextStyle(fontSize: 11, color: Colors.blueGrey)),
              const SizedBox(height: 8),
              AspectRatio(
                aspectRatio: 16 / 9,
                child: Image.file(File(path), fit: BoxFit.contain),
              ),
            ],
          ),
        ),
        actions: [
          FilledButton(onPressed: () => Navigator.pop(ctx), child: const Text('关闭')),
        ],
      ),
    );
  }

  Future<void> _showAddCronDialog(BuildContext context) async {
    final exprCtrl = TextEditingController(text: '0 4,16 * * *');
    await showDialog<void>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('新增定时巡检计划'),
        content: SizedBox(
          width: 380,
          child: TextField(
            controller: exprCtrl,
            decoration: const InputDecoration(
              labelText: 'Cron 表达式 (Asia/Shanghai)',
              hintText: '0 4,16 * * *',
              border: OutlineInputBorder(),
            ),
          ),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx), child: const Text('取消')),
          FilledButton(
            onPressed: () async {
              final id = 'cron-${DateTime.now().millisecondsSinceEpoch}';
              await widget.daemon.upsertCronSchedule(
                CronScheduleModel(
                  scheduleId: id,
                  accountProfileId: DaemonService.defaultAccountId,
                  cronExpr: exprCtrl.text.trim(),
                  timezone: 'Asia/Shanghai',
                  pluginPipeline: ['fgo-inventory-scanner'],
                  enabled: true,
                ),
              );
              if (ctx.mounted) Navigator.pop(ctx);
            },
            child: const Text('保存计划'),
          ),
        ],
      ),
    );
    exprCtrl.dispose();
  }
}
