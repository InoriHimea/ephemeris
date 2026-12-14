import 'package:flutter/material.dart';
import '../models/ephemeris_models.dart';
import '../services/daemon_service.dart';

/// In-client Process Manager for `ephemeris_windows_client`, `ephemerisd`,
/// `ephemeris-cli stdio-bridge`, `adb`, orphan daemon processes, and active sessions.
class ProcessManagerPage extends StatefulWidget {
  final DaemonService daemon;
  const ProcessManagerPage({super.key, required this.daemon});

  @override
  State<ProcessManagerPage> createState() => _ProcessManagerPageState();
}

class _ProcessManagerPageState extends State<ProcessManagerPage> {
  @override
  void initState() {
    super.initState();
    widget.daemon.refreshProcesses();
  }

  @override
  Widget build(BuildContext context) {
    final daemon = widget.daemon;
    final procs = daemon.managedProcesses;
    final sessions = daemon.sessions;

    return Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Text('关联进程与后台服务管理', style: Theme.of(context).textTheme.headlineSmall),
              const Spacer(),
              OutlinedButton.icon(
                onPressed: daemon.busy ? null : daemon.refreshProcesses,
                icon: const Icon(Icons.refresh),
                label: const Text('刷新状态'),
              ),
              const SizedBox(width: 8),
              FilledButton.tonalIcon(
                onPressed: daemon.busy ? null : daemon.restartDaemon,
                icon: const Icon(Icons.restart_alt),
                label: const Text('重启守护进程'),
              ),
              const SizedBox(width: 8),
              FilledButton.icon(
                style: FilledButton.styleFrom(backgroundColor: Colors.red.shade700),
                onPressed: daemon.busy ? null : () => _confirmStopAllBackground(context),
                icon: const Icon(Icons.power_settings_new),
                label: const Text('停止全部后台进程'),
              ),
            ],
          ),
          const SizedBox(height: 12),

          // Summary chips
          Wrap(
            spacing: 10,
            runSpacing: 8,
            children: [
              Chip(
                avatar: Icon(
                  daemon.connected ? Icons.check_circle : Icons.cancel_outlined,
                  size: 16,
                  color: daemon.connected ? Colors.green.shade700 : Colors.red.shade700,
                ),
                label: Text(
                  daemon.connected
                      ? '守护进程运行中 (PID ${daemon.daemonPid})'
                      : '守护进程已停止',
                ),
              ),
              Chip(
                avatar: const Icon(Icons.play_circle_outline, size: 16),
                label: Text(
                  '活跃会话：${daemon.activeSessionsCount}（写操作：${daemon.activeWriteSessionsCount}）',
                ),
              ),
              Chip(
                avatar: Icon(
                  daemon.adbServerRunning ? Icons.usb : Icons.usb_off,
                  size: 16,
                  color: daemon.adbServerRunning ? Colors.teal : Colors.grey,
                ),
                label: Text(daemon.adbServerRunning ? 'ADB 服务运行中' : 'ADB 服务未运行'),
              ),
              Chip(
                avatar: const Icon(Icons.cable, size: 16),
                label: Text('IPC 连接数：${daemon.connectedIpcClients}'),
              ),
            ],
          ),
          const SizedBox(height: 14),

          // Process list + Active sessions split
          Expanded(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Expanded(
                  flex: 6,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text('关联系统进程 (${procs.length})',
                          style: Theme.of(context).textTheme.titleMedium),
                      const SizedBox(height: 8),
                      Expanded(
                        child: ListView.separated(
                          itemCount: procs.length,
                          separatorBuilder: (_, __) => const SizedBox(height: 8),
                          itemBuilder: (context, idx) => _buildProcessCard(context, procs[idx]),
                        ),
                      ),
                    ],
                  ),
                ),
                const SizedBox(width: 16),
                Expanded(
                  flex: 4,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        children: [
                          Text('守护进程内任务会话 (${sessions.length})',
                              style: Theme.of(context).textTheme.titleMedium),
                          const Spacer(),
                          if (daemon.activeSessionsCount > 0)
                            TextButton.icon(
                              onPressed: () =>
                                  daemon.triggerGlobalPanicStop('PROCESS_MANAGER_PANIC'),
                              icon: const Icon(Icons.emergency_share, color: Colors.red, size: 18),
                              label: const Text('全部急停', style: TextStyle(color: Colors.red)),
                            ),
                        ],
                      ),
                      const SizedBox(height: 8),
                      Expanded(
                        child: sessions.isEmpty
                            ? const Card(
                                child: Center(
                                  child: Padding(
                                    padding: EdgeInsets.all(20),
                                    child: Text(
                                      '当前没有运行中或历史会话。',
                                      style: TextStyle(color: Colors.blueGrey),
                                    ),
                                  ),
                                ),
                              )
                            : ListView.separated(
                                itemCount: sessions.length,
                                separatorBuilder: (_, __) => const SizedBox(height: 8),
                                itemBuilder: (context, i) {
                                  final s = sessions[i];
                                  final isRunning = s.state == 'RUNNING';
                                  final isPaused = s.state == 'PAUSED';
                                  return Card(
                                    child: Padding(
                                      padding: const EdgeInsets.all(12),
                                      child: Column(
                                        crossAxisAlignment: CrossAxisAlignment.start,
                                        children: [
                                          Row(
                                            children: [
                                              Expanded(
                                                child: Text(
                                                  '${s.deviceUri} · ${s.accountProfileId}',
                                                  style: const TextStyle(
                                                    fontWeight: FontWeight.w600,
                                                  ),
                                                ),
                                              ),
                                              Chip(
                                                label: Text(s.state,
                                                    style: const TextStyle(fontSize: 11)),
                                                visualDensity: VisualDensity.compact,
                                              ),
                                            ],
                                          ),
                                          const SizedBox(height: 4),
                                          Text(
                                            '${s.currentStep} (${s.progressPct}%)',
                                            style: const TextStyle(
                                                fontSize: 12, color: Colors.blueGrey),
                                          ),
                                          if (isRunning || isPaused) ...[
                                            const SizedBox(height: 8),
                                            Row(
                                              mainAxisAlignment: MainAxisAlignment.end,
                                              children: [
                                                if (isRunning)
                                                  OutlinedButton.icon(
                                                    onPressed: () =>
                                                        daemon.pauseSession(s.sessionId),
                                                    icon: const Icon(Icons.pause, size: 16),
                                                    label: const Text('暂停'),
                                                  ),
                                                if (isPaused)
                                                  FilledButton.tonalIcon(
                                                    onPressed: () =>
                                                        daemon.resumeSession(s.sessionId),
                                                    icon: const Icon(Icons.play_arrow, size: 16),
                                                    label: const Text('恢复'),
                                                  ),
                                                const SizedBox(width: 8),
                                                OutlinedButton.icon(
                                                  style: OutlinedButton.styleFrom(
                                                    foregroundColor: Colors.red.shade700,
                                                  ),
                                                  onPressed: () => daemon.stopSession(s.sessionId),
                                                  icon: const Icon(Icons.stop, size: 16),
                                                  label: const Text('终止'),
                                                ),
                                              ],
                                            ),
                                          ],
                                        ],
                                      ),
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
          ),
        ],
      ),
    );
  }

  Widget _buildProcessCard(BuildContext context, ManagedProcessModel proc) {
    final daemon = widget.daemon;
    final isRunning = proc.status == 'RUNNING';
    final isOrphan = proc.kind == 'orphan';

    IconData icon;
    switch (proc.kind) {
      case 'client':
        icon = Icons.desktop_windows;
        break;
      case 'bridge':
        icon = Icons.cable;
        break;
      case 'adb_server':
        icon = Icons.android;
        break;
      case 'orphan':
        icon = Icons.warning_amber;
        break;
      default:
        icon = Icons.memory;
    }

    final uptimeText = proc.uptimeMs != null ? ' · 运行 ${_formatDuration(proc.uptimeMs!)}' : '';
    final pidText = proc.pid != null ? 'PID ${proc.pid}' : 'PID -';

    return Card(
      color: isOrphan ? Colors.amber.shade50 : null,
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(
                  icon,
                  color: isOrphan
                      ? Colors.orange.shade800
                      : (isRunning ? Colors.green.shade700 : Colors.grey),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    proc.name,
                    style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 15),
                  ),
                ),
                Chip(
                  backgroundColor: isOrphan
                      ? Colors.orange.shade100
                      : (isRunning ? Colors.green.shade50 : Colors.grey.shade200),
                  label: Text(
                    isOrphan ? '残留进程' : (isRunning ? '运行中' : '已停止'),
                    style: TextStyle(
                      fontSize: 11,
                      color: isOrphan
                          ? Colors.orange.shade900
                          : (isRunning ? Colors.green.shade800 : Colors.black54),
                    ),
                  ),
                  visualDensity: VisualDensity.compact,
                ),
              ],
            ),
            const SizedBox(height: 6),
            Text(
              '$pidText$uptimeText',
              style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w500),
            ),
            const SizedBox(height: 2),
            Text(proc.detail, style: const TextStyle(fontSize: 12, color: Colors.blueGrey)),
            if (proc.executablePath != null && proc.executablePath!.isNotEmpty) ...[
              const SizedBox(height: 2),
              Text(
                proc.executablePath!,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(fontSize: 11, color: Colors.grey),
              ),
            ],
            if (proc.canStart || proc.canStop || proc.canRestart) ...[
              const SizedBox(height: 10),
              Wrap(
                spacing: 8,
                runSpacing: 6,
                children: [
                  if (proc.canStart)
                    FilledButton.tonalIcon(
                      onPressed: daemon.busy ? null : () => _handleStart(proc),
                      icon: const Icon(Icons.play_arrow, size: 16),
                      label: const Text('启动'),
                    ),
                  if (proc.canRestart)
                    OutlinedButton.icon(
                      onPressed: daemon.busy ? null : () => _handleRestart(proc),
                      icon: const Icon(Icons.restart_alt, size: 16),
                      label: const Text('重启'),
                    ),
                  if (proc.canStop)
                    OutlinedButton.icon(
                      style: OutlinedButton.styleFrom(foregroundColor: Colors.red.shade700),
                      onPressed: daemon.busy ? null : () => _handleStop(proc),
                      icon: const Icon(Icons.stop_circle_outlined, size: 16),
                      label: Text(isOrphan ? '强制终止' : '停止'),
                    ),
                ],
              ),
            ],
          ],
        ),
      ),
    );
  }

  Future<void> _handleStart(ManagedProcessModel proc) async {
    if (proc.id == 'ephemerisd') {
      await widget.daemon.startDaemon();
    } else if (proc.id == 'adb-server') {
      await widget.daemon.startAdbServer();
    } else if (proc.id == 'ephemeris-bridge') {
      await widget.daemon.restartBridge();
    }
  }

  Future<void> _handleRestart(ManagedProcessModel proc) async {
    if (proc.id == 'ephemerisd') {
      await widget.daemon.restartDaemon();
    } else if (proc.id == 'adb-server') {
      await widget.daemon.restartAdbServer();
    } else if (proc.id == 'ephemeris-bridge') {
      await widget.daemon.restartBridge();
    }
  }

  Future<void> _handleStop(ManagedProcessModel proc) async {
    if (proc.id == 'ephemerisd') {
      await widget.daemon.stopDaemon(force: true);
    } else if (proc.id == 'adb-server') {
      await widget.daemon.stopAdbServer();
    } else if (proc.id == 'ephemeris-bridge') {
      await widget.daemon.detachGuiKeepDaemonRunning();
      await widget.daemon.refreshProcesses();
    } else if (proc.kind == 'orphan' && proc.pid != null) {
      await widget.daemon.killProcessByPid(proc.pid!, label: proc.name);
    }
  }

  Future<void> _confirmStopAllBackground(BuildContext context) async {
    var stopDaemon = true;
    var stopAdb = widget.daemon.adbServerRunning;

    await showDialog<void>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDialogState) => AlertDialog(
          title: const Text('停止全部后台关联进程'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const Text('请选择要停止的后台进程（当前桌面控制台窗口将保持打开）：'),
              const SizedBox(height: 10),
              CheckboxListTile(
                contentPadding: EdgeInsets.zero,
                title: const Text('停止 ephemerisd 后台守护进程及全部活跃会话'),
                value: stopDaemon,
                onChanged: (v) => setDialogState(() => stopDaemon = v ?? true),
              ),
              CheckboxListTile(
                contentPadding: EdgeInsets.zero,
                title: const Text('同时停止 ADB 调试桥服务 (adb kill-server)'),
                value: stopAdb,
                onChanged: (v) => setDialogState(() => stopAdb = v ?? false),
              ),
            ],
          ),
          actions: [
            TextButton(onPressed: () => Navigator.pop(ctx), child: const Text('取消')),
            FilledButton(
              style: FilledButton.styleFrom(backgroundColor: Colors.red.shade700),
              onPressed: (!stopDaemon && !stopAdb)
                  ? null
                  : () async {
                      Navigator.pop(ctx);
                      await widget.daemon.stopSelectedProcesses(
                        stopDaemon: stopDaemon,
                        stopAdb: stopAdb,
                        force: true,
                        reason: 'process_manager_stop_all',
                      );
                    },
              child: const Text('确认停止所选进程'),
            ),
          ],
        ),
      ),
    );
  }

  String _formatDuration(int ms) {
    final secs = ms ~/ 1000;
    final h = secs ~/ 3600;
    final m = (secs % 3600) ~/ 60;
    final s = secs % 60;
    if (h > 0) return '${h}h ${m}m ${s}s';
    if (m > 0) return '${m}m ${s}s';
    return '${s}s';
  }
}
