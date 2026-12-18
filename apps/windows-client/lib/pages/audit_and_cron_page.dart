import 'dart:io';
import 'package:flutter/material.dart';
import '../models/ephemeris_models.dart';
import '../services/daemon_service.dart';

/// Rolling 500-entry SQLite Audit Log + Screenshot Replay, Background Cron Scheduler (`FEAT-CORE-04`),
/// and Windows Toast / Webhook Notification Center (`FEAT-CORE-05`).
class AuditAndCronPage extends StatefulWidget {
  final DaemonService daemon;
  const AuditAndCronPage({super.key, required this.daemon});

  @override
  State<AuditAndCronPage> createState() => _AuditAndCronPageState();
}

class _AuditAndCronPageState extends State<AuditAndCronPage> {
  final TextEditingController _webhookUrlCtrl = TextEditingController();
  final TextEditingController _tgTokenCtrl = TextEditingController();
  final TextEditingController _tgChatCtrl = TextEditingController();
  bool _notifyHydrated = false;

  @override
  void dispose() {
    _webhookUrlCtrl.dispose();
    _tgTokenCtrl.dispose();
    _tgChatCtrl.dispose();
    super.dispose();
  }

  void _syncNotifyControllers(NotifyConfigModel cfg) {
    if (_notifyHydrated) return;
    _webhookUrlCtrl.text = cfg.webhookUrl;
    _tgTokenCtrl.text = cfg.telegramBotToken;
    _tgChatCtrl.text = cfg.telegramChatId;
    _notifyHydrated = true;
  }

  @override
  Widget build(BuildContext context) {
    final daemon = widget.daemon;
    final logs = daemon.auditLogs;
    final crons = daemon.cronSchedules;
    final notifyCfg = daemon.notifyConfig;
    if (notifyCfg != null) {
      _syncNotifyControllers(notifyCfg);
    }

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
                      onPressed: daemon.connected
                          ? daemon.refreshGalleryAndAudit
                          : null,
                    ),
                  ],
                ),
                const SizedBox(height: 12),
                Expanded(
                  child: logs.isEmpty
                      ? const Center(
                          child: Text(
                            '暂无审计记录。执行一次实机盘点或按需加锁后将自动写入 SQLite 并附带留证截图。',
                            style: TextStyle(color: Colors.blueGrey),
                          ),
                        )
                      : ListView.builder(
                          itemCount: logs.length,
                          itemBuilder: (context, i) {
                            final entry = logs[i];
                            final shotPath = entry.screenshotPath;
                            final hasShot = shotPath != null &&
                                File(shotPath).existsSync();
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
                                title: Text(
                                    '[${entry.eventType}] ${entry.summaryText}'),
                                subtitle: Text(
                                  '#${entry.auditId} · ${entry.pluginId} · ${entry.timestamp.toLocal()}',
                                ),
                                trailing: hasShot
                                    ? TextButton.icon(
                                        onPressed: () => _showScreenshotDialog(
                                            context, shotPath),
                                        icon: const Icon(Icons.image_outlined,
                                            size: 18),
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
          // Right: Cron schedules + Notification & Webhook Alert Center
          Expanded(
            flex: 2,
            child: ListView(
              children: [
                Row(
                  children: [
                    Text('后台定时巡检 (Cron)',
                        style: Theme.of(context).textTheme.titleLarge),
                    const Spacer(),
                    FilledButton.tonalIcon(
                      onPressed: daemon.connected
                          ? () => _showAddCronDialog(context)
                          : null,
                      icon: const Icon(Icons.add, size: 18),
                      label: const Text('新增'),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                if (crons.isEmpty)
                  const Card(
                    child: Padding(
                      padding: EdgeInsets.all(14),
                      child: Text(
                        '尚未配置定时巡检。点击「新增」创建每日只读盘点、维护计划或任务脚本计划（ephemerisd 后台每 30 秒自动调度触发）。',
                        style: TextStyle(color: Colors.blueGrey, fontSize: 12),
                      ),
                    ),
                  )
                else
                  for (final sched in crons)
                    Card(
                      margin: const EdgeInsets.only(bottom: 8),
                      child: Padding(
                        padding: const EdgeInsets.symmetric(
                            horizontal: 8, vertical: 4),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            SwitchListTile(
                              dense: true,
                              contentPadding: EdgeInsets.zero,
                              title: Text(
                                '${sched.accountProfileId} · ${sched.cronExpr}',
                                style: const TextStyle(
                                    fontWeight: FontWeight.w600),
                              ),
                              subtitle: Text(
                                '时区：${sched.timezone}\n任务链：${sched.pluginPipeline.join(' ➔ ')}',
                                style: const TextStyle(fontSize: 11.5),
                              ),
                              value: sched.enabled,
                              onChanged: (v) async {
                                sched.enabled = v;
                                await daemon.upsertCronSchedule(sched);
                              },
                            ),
                            Row(
                              mainAxisAlignment: MainAxisAlignment.end,
                              children: [
                                TextButton.icon(
                                  onPressed: (daemon.connected && !daemon.busy)
                                      ? () => daemon
                                          .triggerCronNow(sched.scheduleId)
                                      : null,
                                  icon: const Icon(Icons.play_arrow, size: 16),
                                  label: const Text('立即执行'),
                                ),
                                TextButton.icon(
                                  onPressed: daemon.connected
                                      ? () => daemon
                                          .deleteCronSchedule(sched.scheduleId)
                                      : null,
                                  icon: const Icon(Icons.delete_outline,
                                      size: 16),
                                  label: const Text('删除'),
                                ),
                              ],
                            ),
                          ],
                        ),
                      ),
                    ),
                const SizedBox(height: 16),
                // Notification & Webhook Center (`FEAT-CORE-05`)
                Text('桌面通知与 Webhook 告警',
                    style: Theme.of(context).textTheme.titleLarge),
                const SizedBox(height: 8),
                if (notifyCfg == null)
                  const Card(
                    child: Padding(
                      padding: EdgeInsets.all(14),
                      child: Text('连接守护进程后加载通知配置...'),
                    ),
                  )
                else
                  Card(
                    child: Padding(
                      padding: const EdgeInsets.all(12),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          SwitchListTile(
                            dense: true,
                            contentPadding: EdgeInsets.zero,
                            title: const Text('启用 Windows 原生桌面 Toast 通知'),
                            value: notifyCfg.enableToast,
                            onChanged: (v) =>
                                setState(() => notifyCfg.enableToast = v),
                          ),
                          SwitchListTile(
                            dense: true,
                            contentPadding: EdgeInsets.zero,
                            title: const Text('启用 Webhook 远程推送'),
                            value: notifyCfg.enableWebhook,
                            onChanged: (v) =>
                                setState(() => notifyCfg.enableWebhook = v),
                          ),
                          if (notifyCfg.enableWebhook) ...[
                            const SizedBox(height: 6),
                            DropdownButtonFormField<String>(
                              value: notifyCfg.webhookProvider,
                              decoration: const InputDecoration(
                                labelText: '推送通道',
                                isDense: true,
                                border: OutlineInputBorder(),
                              ),
                              items: const [
                                DropdownMenuItem(
                                    value: 'bark', child: Text('Bark')),
                                DropdownMenuItem(
                                    value: 'feishu', child: Text('飞书机器人')),
                                DropdownMenuItem(
                                    value: 'wecom', child: Text('企业微信机器人')),
                                DropdownMenuItem(
                                    value: 'telegram',
                                    child: Text('Telegram Bot')),
                                DropdownMenuItem(
                                    value: 'generic', child: Text('通用 JSON')),
                              ],
                              onChanged: (v) {
                                if (v != null) {
                                  setState(
                                      () => notifyCfg.webhookProvider = v);
                                }
                              },
                            ),
                            const SizedBox(height: 8),
                            if (notifyCfg.webhookProvider == 'telegram') ...[
                              TextField(
                                controller: _tgTokenCtrl,
                                decoration: const InputDecoration(
                                  labelText: 'Telegram Bot Token',
                                  isDense: true,
                                  border: OutlineInputBorder(),
                                ),
                              ),
                              const SizedBox(height: 8),
                              TextField(
                                controller: _tgChatCtrl,
                                decoration: const InputDecoration(
                                  labelText: 'Telegram Chat ID',
                                  isDense: true,
                                  border: OutlineInputBorder(),
                                ),
                              ),
                            ] else
                              TextField(
                                controller: _webhookUrlCtrl,
                                decoration: const InputDecoration(
                                  labelText: 'Webhook URL',
                                  isDense: true,
                                  border: OutlineInputBorder(),
                                ),
                              ),
                          ],
                          const SizedBox(height: 8),
                          Wrap(
                            spacing: 6,
                            runSpacing: 4,
                            children: [
                              FilterChip(
                                label: const Text('急停熔断',
                                    style: TextStyle(fontSize: 11)),
                                selected: notifyCfg.notifyOnPanicStop,
                                onSelected: (v) => setState(
                                    () => notifyCfg.notifyOnPanicStop = v),
                              ),
                              FilterChip(
                                label: const Text('高阶待办',
                                    style: TextStyle(fontSize: 11)),
                                selected: notifyCfg.notifyOnHighTierPending,
                                onSelected: (v) => setState(() =>
                                    notifyCfg.notifyOnHighTierPending = v),
                              ),
                              FilterChip(
                                label: const Text('定时完成',
                                    style: TextStyle(fontSize: 11)),
                                selected: notifyCfg.notifyOnCronCompleted,
                                onSelected: (v) => setState(
                                    () => notifyCfg.notifyOnCronCompleted = v),
                              ),
                            ],
                          ),
                          const SizedBox(height: 10),
                          Row(
                            mainAxisAlignment: MainAxisAlignment.end,
                            children: [
                              OutlinedButton.icon(
                                onPressed: daemon.connected
                                    ? () async {
                                        final msg =
                                            await daemon.sendTestNotification();
                                        if (context.mounted && msg != null) {
                                          ScaffoldMessenger.of(context)
                                              .showSnackBar(
                                            SnackBar(content: Text(msg)),
                                          );
                                        }
                                      }
                                    : null,
                                icon: const Icon(Icons.notifications_active,
                                    size: 16),
                                label: const Text('发送测试'),
                              ),
                              const SizedBox(width: 8),
                              FilledButton.icon(
                                onPressed: daemon.connected
                                    ? () async {
                                        notifyCfg.webhookUrl =
                                            _webhookUrlCtrl.text.trim();
                                        notifyCfg.telegramBotToken =
                                            _tgTokenCtrl.text.trim();
                                        notifyCfg.telegramChatId =
                                            _tgChatCtrl.text.trim();
                                        await daemon
                                            .saveNotifyConfig(notifyCfg);
                                      }
                                    : null,
                                icon: const Icon(Icons.save, size: 16),
                                label: const Text('保存通知配置'),
                              ),
                            ],
                          ),
                        ],
                      ),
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
              Text(path,
                  style: const TextStyle(fontSize: 11, color: Colors.blueGrey)),
              const SizedBox(height: 8),
              AspectRatio(
                aspectRatio: 16 / 9,
                child: Image.file(File(path), fit: BoxFit.contain),
              ),
            ],
          ),
        ),
        actions: [
          FilledButton(
              onPressed: () => Navigator.pop(ctx), child: const Text('关闭')),
        ],
      ),
    );
  }

  Future<void> _showAddCronDialog(BuildContext context) async {
    final exprCtrl = TextEditingController(text: '0 4,16 * * *');
    final options = <String>[
      'fgo-inventory-scanner',
      'fgo-maintenance-planner',
      'fgo-present-box',
      'fgo-fp-gacha',
      'fgo-lottery-farmer',
      'mm-daily-routine',
      for (final s in widget.daemon.taskScripts) 'script:${s.id}',
    ];
    String selectedTask = options.first;

    await showDialog<void>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDialogState) => AlertDialog(
          title: const Text('新增后台定时巡检计划'),
          content: SizedBox(
            width: 420,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                TextField(
                  controller: exprCtrl,
                  decoration: const InputDecoration(
                    labelText: 'Cron 表达式 (Asia/Shanghai)',
                    hintText: '0 4,16 * * *',
                    border: OutlineInputBorder(),
                  ),
                ),
                const SizedBox(height: 12),
                DropdownButtonFormField<String>(
                  value: selectedTask,
                  decoration: const InputDecoration(
                    labelText: '执行任务 / 脚本',
                    border: OutlineInputBorder(),
                  ),
                  items: options
                      .map((o) =>
                          DropdownMenuItem<String>(value: o, child: Text(o)))
                      .toList(),
                  onChanged: (v) {
                    if (v != null) setDialogState(() => selectedTask = v);
                  },
                ),
              ],
            ),
          ),
          actions: [
            TextButton(
                onPressed: () => Navigator.pop(ctx), child: const Text('取消')),
            FilledButton(
              onPressed: () async {
                final id = 'cron-${DateTime.now().millisecondsSinceEpoch}';
                await widget.daemon.upsertCronSchedule(
                  CronScheduleModel(
                    scheduleId: id,
                    accountProfileId: widget.daemon.activeAccountId,
                    cronExpr: exprCtrl.text.trim(),
                    timezone: 'Asia/Shanghai',
                    pluginPipeline: [selectedTask],
                    enabled: true,
                  ),
                );
                if (ctx.mounted) Navigator.pop(ctx);
              },
              child: const Text('保存计划'),
            ),
          ],
        ),
      ),
    );
    exprCtrl.dispose();
  }
}
