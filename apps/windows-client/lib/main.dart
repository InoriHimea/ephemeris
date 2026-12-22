import 'dart:io';
import 'dart:ui' show AppExitResponse;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'pages/ai_assistant_page.dart';
import 'pages/asset_gallery_page.dart';
import 'pages/audit_and_cron_page.dart';
import 'pages/dashboard_page.dart';
import 'pages/high_tier_review_page.dart';
import 'pages/mementomori_page.dart';
import 'pages/process_manager_page.dart';
import 'pages/runtime_logs_page.dart';
import 'pages/schema_form_page.dart';
import 'pages/script_editor_page.dart';
import 'pages/toolkit_page.dart';
import 'services/daemon_service.dart';

void main() {
  runApp(const EphemerisApp());
}

class EphemerisApp extends StatelessWidget {
  const EphemerisApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Ephemeris（星历）桌面控制台',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(
        colorScheme: ColorScheme.fromSeed(seedColor: const Color(0xFF1E3A8A)),
        useMaterial3: true,
      ),
      home: const EphemerisShell(),
    );
  }
}

class EphemerisShell extends StatefulWidget {
  const EphemerisShell({super.key});

  @override
  State<EphemerisShell> createState() => _EphemerisShellState();
}

class _EphemerisShellState extends State<EphemerisShell> {
  final DaemonService _daemon = DaemonService();
  late final AppLifecycleListener _lifecycleListener;
  int _navIndex = 0;
  bool _mmPageActive = false;
  bool _exitDialogOpen = false;

  @override
  void initState() {
    super.initState();
    // Intercept native Windows window close (X button / Alt+F4) to ask whether to also stop
    // related background processes (`ephemerisd`, `adb`, etc.).
    _lifecycleListener = AppLifecycleListener(
      onExitRequested: _handleNativeExitRequested,
    );
  }

  @override
  void dispose() {
    _mmPageActive = false;
    _daemon.stopMmAutoRefresh();
    _lifecycleListener.dispose();
    _daemon.dispose();
    super.dispose();
  }

  Future<AppExitResponse> _handleNativeExitRequested() async {
    if (!mounted) return AppExitResponse.exit;
    final shouldExit = await _showExitConfirmationDialog(context);
    return shouldExit ? AppExitResponse.exit : AppExitResponse.cancel;
  }

  void _selectNav(int i) {
    setState(() => _navIndex = i);
    _syncMmAutoRefresh();
  }

  /// The MM page screenshots the emulator on a timer only while it is the
  /// visible tab (index 8).
  void _syncMmAutoRefresh() {
    final active = _navIndex == 8;
    if (active == _mmPageActive) return;
    _mmPageActive = active;
    if (active) {
      _daemon.startMmAutoRefresh();
    } else {
      _daemon.stopMmAutoRefresh();
    }
  }

  @override
  Widget build(BuildContext context) {
    return CallbackShortcuts(
      bindings: <ShortcutActivator, VoidCallback>{
        const SingleActivator(LogicalKeyboardKey.f12): () {
          _daemon.triggerGlobalPanicStop('KEYBOARD_F12');
        },
      },
      child: Focus(
        autofocus: true,
        child: AnimatedBuilder(
          animation: _daemon,
          builder: (context, _) {
            final pages = [
              DashboardPage(daemon: _daemon),
              AssetGalleryPage(daemon: _daemon),
              HighTierReviewPage(daemon: _daemon),
              ScriptEditorPage(daemon: _daemon),
              SchemaFormPage(daemon: _daemon),
              AuditAndCronPage(daemon: _daemon),
              AiAssistantPage(daemon: _daemon),
              RuntimeLogsPage(daemon: _daemon),
              ProcessManagerPage(daemon: _daemon),
              MementoMoriPage(daemon: _daemon),
              ToolkitPage(daemon: _daemon),
            ];

            final pendingCount = _daemon.pendingActions
                .where((a) => a.status == 'PENDING_USER_REVIEW')
                .length;
            final runningBgCount = _daemon.managedProcesses
                .where((p) => p.kind != 'client' && p.status == 'RUNNING')
                .length;

            return Scaffold(
              appBar: AppBar(
                title: const Text('Ephemeris（星历）'),
                actions: [
                  if (_daemon.connected)
                    Padding(
                      padding: const EdgeInsets.only(right: 8),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          DropdownButton<String>(
                            value: _daemon.accountProfiles.any((a) =>
                                    a.accountProfileId ==
                                    _daemon.activeAccountId)
                                ? _daemon.activeAccountId
                                : null,
                            hint: Text(_daemon.activeAccountId),
                            underline: const SizedBox.shrink(),
                            items: _daemon.accountProfiles
                                .map((a) => DropdownMenuItem<String>(
                                      value: a.accountProfileId,
                                      child: Text(
                                        '账号: ${a.displayName} (${a.accountProfileId})',
                                        style: const TextStyle(fontSize: 12),
                                      ),
                                    ))
                                .toList(),
                            onChanged: (v) {
                              if (v != null) _daemon.selectAccount(v);
                            },
                          ),
                          IconButton(
                            tooltip: '管理多账号档案 (FEAT-CORE-03)',
                            icon: const Icon(Icons.manage_accounts_outlined,
                                size: 20),
                            onPressed: () =>
                                _showAccountManagerDialog(context),
                          ),
                        ],
                      ),
                    ),
                  Padding(
                    padding: const EdgeInsets.only(right: 8),
                    child: ActionChip(
                      tooltip: '点击打开进程管理',
                      avatar: Icon(
                        _daemon.connected ? Icons.check_circle : Icons.cloud_off,
                        size: 16,
                        color: _daemon.connected ? Colors.green.shade700 : Colors.red.shade700,
                      ),
                      label: Text(
                        _daemon.connected
                            ? 'ephemerisd v${_daemon.daemonVersion} · PID ${_daemon.daemonPid}'
                            : (_daemon.connecting ? '连接中...' : '未连接守护进程'),
                        style: const TextStyle(fontSize: 12),
                      ),
                      onPressed: () => _selectNav(8),
                    ),
                  ),
                  if (!_daemon.connected && !_daemon.connecting)
                    TextButton.icon(
                      onPressed: _daemon.connectAndSync,
                      icon: const Icon(Icons.link),
                      label: const Text('启动/重连'),
                    ),
                  if (_daemon.connected)
                    IconButton(
                      tooltip: '刷新全部状态',
                      icon: const Icon(Icons.refresh),
                      onPressed: _daemon.refreshAll,
                    ),
                  if (_daemon.devUnsignedPluginLoaded)
                    Container(
                      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
                      margin: const EdgeInsets.only(right: 8),
                      decoration: BoxDecoration(
                        color: Colors.amber.shade300,
                        borderRadius: BorderRadius.circular(6),
                      ),
                      child: const Text(
                        'DEV MODE',
                        style: TextStyle(fontWeight: FontWeight.bold, color: Colors.black),
                      ),
                    ),
                  IconButton(
                    tooltip: '退出客户端（选择是否连同后台进程一并终止）',
                    icon: const Icon(Icons.exit_to_app),
                    onPressed: () async {
                      final shouldExit = await _showExitConfirmationDialog(context);
                      if (shouldExit) {
                        exit(0);
                      }
                    },
                  ),
                ],
              ),
              body: Column(
                children: [
                  Expanded(
                    child: Row(
                      children: [
                        LayoutBuilder(
                          builder: (context, constraints) {
                            return SingleChildScrollView(
                              child: ConstrainedBox(
                                constraints: BoxConstraints(minHeight: constraints.maxHeight),
                                child: IntrinsicHeight(
                                  child: NavigationRail(
                                    selectedIndex: _navIndex,
                                    onDestinationSelected: _selectNav,
                                    labelType: NavigationRailLabelType.all,
                                    destinations: [
                                      const NavigationRailDestination(
                                        icon: Icon(Icons.monitor_heart_outlined),
                                        label: Text('多开监控'),
                                      ),
                                      const NavigationRailDestination(
                                        icon: Icon(Icons.grid_view),
                                        label: Text('资产图鉴'),
                                      ),
                                      NavigationRailDestination(
                                        icon: Badge(
                                          isLabelVisible: pendingCount > 0,
                                          label: Text('$pendingCount'),
                                          child: const Icon(Icons.verified_user_outlined),
                                        ),
                                        label: const Text('高阶审阅'),
                                      ),
                                      const NavigationRailDestination(
                                        icon: Icon(Icons.account_tree_outlined),
                                        label: Text('任务脚本'),
                                      ),
                                      const NavigationRailDestination(
                                        icon: Icon(Icons.tune),
                                        label: Text('插件配置'),
                                      ),
                                      const NavigationRailDestination(
                                        icon: Icon(Icons.history),
                                        label: Text('审计/定时'),
                                      ),
                                      const NavigationRailDestination(
                                        icon: Icon(Icons.auto_awesome_outlined),
                                        label: Text('AI 辅助'),
                                      ),
                                      NavigationRailDestination(
                                        icon: Badge(
                                          isLabelVisible: _daemon.unreadErrorLogCount > 0,
                                          label: Text('${_daemon.unreadErrorLogCount}'),
                                          child: const Icon(Icons.terminal_outlined),
                                        ),
                                        label: const Text('运行日志'),
                                      ),
                                      NavigationRailDestination(
                                        icon: Badge(
                                          isLabelVisible: runningBgCount > 0,
                                          label: Text('$runningBgCount'),
                                          child: const Icon(Icons.memory_outlined),
                                        ),
                                        label: const Text('进程管理'),
                                      ),
                                      const NavigationRailDestination(
                                        icon: Icon(Icons.auto_fix_high_outlined),
                                        label: Text('MM 收菜'),
                                      ),
                                      const NavigationRailDestination(
                                        icon: Icon(Icons.build_circle_outlined),
                                        label: Text('工具箱'),
                                      ),
                                    ],
                                  ),
                                ),
                              ),
                            );
                          },
                        ),
                        const VerticalDivider(thickness: 1, width: 1),
                        Expanded(child: pages[_navIndex]),
                      ],
                    ),
                  ),
                  // Live status footer bar (click to jump straight to Live Runtime Logs)
                  InkWell(
                    onTap: () => _selectNav(7),
                    child: Container(
                      width: double.infinity,
                      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 6),
                      color: _daemon.lastError != null
                          ? Colors.red.shade50
                          : Theme.of(context).colorScheme.surfaceContainerHighest,
                      child: Row(
                        children: [
                          Icon(
                            _daemon.lastError != null
                                ? Icons.error_outline
                                : Icons.info_outline,
                            size: 16,
                            color: _daemon.lastError != null
                                ? Colors.red.shade700
                                : Theme.of(context).colorScheme.primary,
                          ),
                          const SizedBox(width: 8),
                          Expanded(
                            child: Text(
                              _daemon.lastError ?? _daemon.statusMessage,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontSize: 12,
                                color: _daemon.lastError != null ? Colors.red.shade800 : null,
                              ),
                            ),
                          ),
                          const Padding(
                            padding: EdgeInsets.only(right: 12),
                            child: Text(
                              '点击查看运行日志',
                              style: TextStyle(fontSize: 11, color: Colors.blueGrey),
                            ),
                          ),
                          if (_daemon.packVersion != null)
                            Text(
                              '特征包: ${_daemon.packVersion} · 图鉴 ${_daemon.totalCatalogCount} 条',
                              style: const TextStyle(fontSize: 12),
                            ),
                        ],
                      ),
                    ),
                  ),
                ],
              ),
            );
          },
        ),
      ),
    );
  }

  /// Displays the exit confirmation dialog reminding the user of currently running related
  /// processes and letting them choose between keeping background processes alive vs stopping them.
  Future<bool> _showExitConfirmationDialog(BuildContext context) async {
    if (_exitDialogOpen) return false;
    _exitDialogOpen = true;
    try {
      await _daemon.refreshProcesses();
      if (!context.mounted) return false;

      var stopDaemon = _daemon.connected ||
          _daemon.managedProcesses.any((p) => p.kind == 'orphan');
      var stopAdb = false;
      var executing = false;

      final result = await showDialog<bool>(
        context: context,
        barrierDismissible: false,
        builder: (ctx) => StatefulBuilder(
          builder: (ctx, setDialogState) {
            final runningBg = _daemon.managedProcesses
                .where((p) => p.kind != 'client' && p.status == 'RUNNING')
                .toList();

            return AlertDialog(
              title: const Row(
                children: [
                  Icon(Icons.exit_to_app),
                  SizedBox(width: 8),
                  Text('退出 Ephemeris 桌面控制台'),
                ],
              ),
              content: SizedBox(
                width: 500,
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    if (runningBg.isEmpty)
                      const Text('当前未检测到运行中的后台关联进程，可直接退出客户端。')
                    else ...[
                      Text(
                        '检测到以下 ${runningBg.length} 个关联后台进程正在运行，退出客户端时是否连同它们一并终止？',
                        style: const TextStyle(fontWeight: FontWeight.w500),
                      ),
                      const SizedBox(height: 8),
                      Container(
                        width: double.infinity,
                        padding: const EdgeInsets.all(10),
                        decoration: BoxDecoration(
                          color: Theme.of(ctx).colorScheme.surfaceContainerHighest,
                          borderRadius: BorderRadius.circular(8),
                        ),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            for (final p in runningBg)
                              Padding(
                                padding: const EdgeInsets.symmetric(vertical: 2),
                                child: Text(
                                  '• ${p.name}${p.pid != null ? ' (PID ${p.pid})' : ''}',
                                  style: const TextStyle(fontSize: 12),
                                ),
                              ),
                          ],
                        ),
                      ),
                    ],
                    if (_daemon.activeSessionsCount > 0) ...[
                      const SizedBox(height: 10),
                      Container(
                        width: double.infinity,
                        padding: const EdgeInsets.all(8),
                        decoration: BoxDecoration(
                          color: Colors.amber.shade100,
                          borderRadius: BorderRadius.circular(6),
                        ),
                        child: Text(
                          '注意：当前有 ${_daemon.activeSessionsCount} 个活跃任务会话（写操作：${_daemon.activeWriteSessionsCount}）。若选择终止守护进程，将先安全急停这些会话。',
                          style: TextStyle(fontSize: 12, color: Colors.amber.shade900),
                        ),
                      ),
                    ],
                    if (runningBg.isNotEmpty) ...[
                      const SizedBox(height: 10),
                      CheckboxListTile(
                        dense: true,
                        contentPadding: EdgeInsets.zero,
                        title: const Text('同时终止后台守护进程 ephemerisd（含残留实例）'),
                        subtitle: const Text(
                          '取消勾选则仅退出界面，ephemerisd 与定时巡检继续在后台运行',
                          style: TextStyle(fontSize: 11),
                        ),
                        value: stopDaemon,
                        onChanged: executing
                            ? null
                            : (v) => setDialogState(() => stopDaemon = v ?? false),
                      ),
                      CheckboxListTile(
                        dense: true,
                        contentPadding: EdgeInsets.zero,
                        title: const Text('同时停止 ADB 调试桥服务 (adb kill-server)'),
                        subtitle: Text(
                          _daemon.adbServerRunning
                              ? 'ADB 服务当前运行中（若模拟器/手机正在复用 ADB，可保持不勾选）'
                              : 'ADB 服务当前未运行',
                          style: const TextStyle(fontSize: 11),
                        ),
                        value: stopAdb,
                        onChanged: executing
                            ? null
                            : (v) => setDialogState(() => stopAdb = v ?? false),
                      ),
                    ],
                    if (executing) ...[
                      const SizedBox(height: 12),
                      const LinearProgressIndicator(),
                      const SizedBox(height: 6),
                      const Text('正在清理并关闭所选进程...', style: TextStyle(fontSize: 12)),
                    ],
                  ],
                ),
              ),
              actions: [
                TextButton(
                  onPressed: executing ? null : () => Navigator.pop(ctx, false),
                  child: const Text('取消'),
                ),
                OutlinedButton(
                  onPressed: executing
                      ? null
                      : () async {
                          setDialogState(() => executing = true);
                          await _daemon.detachGuiKeepDaemonRunning();
                          if (ctx.mounted) Navigator.pop(ctx, true);
                        },
                  child: const Text('仅退出界面（后台继续驻留）'),
                ),
                FilledButton(
                  style: FilledButton.styleFrom(
                    backgroundColor: (stopDaemon || stopAdb) ? Colors.red.shade700 : null,
                  ),
                  onPressed: executing
                      ? null
                      : () async {
                          setDialogState(() => executing = true);
                          if (stopDaemon || stopAdb) {
                            await _daemon.stopSelectedProcesses(
                              stopDaemon: stopDaemon,
                              stopAdb: stopAdb,
                              force: true,
                              reason: 'gui_exit_stop_all',
                            );
                          } else {
                            await _daemon.detachGuiKeepDaemonRunning();
                          }
                          if (ctx.mounted) Navigator.pop(ctx, true);
                        },
                  child: Text(
                    (stopDaemon || stopAdb) ? '退出并终止所选进程' : '直接退出',
                  ),
                ),
              ],
            );
          },
        ),
      );
      return result ?? false;
    } finally {
      _exitDialogOpen = false;
    }
  }

  Future<void> _showAccountManagerDialog(BuildContext context) async {
    final idCtrl = TextEditingController();
    final nameCtrl = TextEditingController();
    final deviceCtrl = TextEditingController(
      text: _daemon.selectedDeviceUri ?? 'mumu12://0',
    );

    await showDialog<void>(
      context: context,
      builder: (ctx) => AnimatedBuilder(
        animation: _daemon,
        builder: (ctx, _) => AlertDialog(
          title: const Text('多账号与设备档案管理 (FEAT-CORE-03)'),
          content: SizedBox(
            width: 520,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                const Text(
                  '每个账号档案拥有完全物理隔离的 SQLite 仓库快照、插件策略、保留水位与审计日志。',
                  style: TextStyle(fontSize: 12, color: Colors.blueGrey),
                ),
                const SizedBox(height: 10),
                ConstrainedBox(
                  constraints: const BoxConstraints(maxHeight: 200),
                  child: ListView.separated(
                    shrinkWrap: true,
                    itemCount: _daemon.accountProfiles.length,
                    separatorBuilder: (_, __) => const Divider(height: 1),
                    itemBuilder: (_, idx) {
                      final acc = _daemon.accountProfiles[idx];
                      final active =
                          acc.accountProfileId == _daemon.activeAccountId;
                      return ListTile(
                        dense: true,
                        leading: Icon(
                          active
                              ? Icons.radio_button_checked
                              : Icons.radio_button_off,
                          color: active ? Colors.indigo : Colors.grey,
                        ),
                        title: Text(
                            '${acc.displayName} (${acc.accountProfileId})'),
                        subtitle:
                            Text('${acc.gameId} · ${acc.deviceUri}'),
                        trailing: acc.accountProfileId == 'acc-main'
                            ? const Chip(
                                label:
                                    Text('默认', style: TextStyle(fontSize: 10)),
                                visualDensity: VisualDensity.compact,
                              )
                            : IconButton(
                                tooltip: '删除该账号及隔离数据',
                                icon: const Icon(Icons.delete_outline,
                                    size: 18),
                                onPressed: () => _daemon
                                    .deleteAccount(acc.accountProfileId),
                              ),
                        onTap: () =>
                            _daemon.selectAccount(acc.accountProfileId),
                      );
                    },
                  ),
                ),
                const Divider(),
                const Text('新增 / 更新账号档案',
                    style: TextStyle(fontWeight: FontWeight.bold)),
                const SizedBox(height: 8),
                Row(
                  children: [
                    Expanded(
                      child: TextField(
                        controller: idCtrl,
                        decoration: const InputDecoration(
                          labelText: '账号 ID (如 acc-sub1)',
                          isDense: true,
                          border: OutlineInputBorder(),
                        ),
                      ),
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      child: TextField(
                        controller: nameCtrl,
                        decoration: const InputDecoration(
                          labelText: '显示名称 (如 B服小号)',
                          isDense: true,
                          border: OutlineInputBorder(),
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                TextField(
                  controller: deviceCtrl,
                  decoration: const InputDecoration(
                    labelText:
                        '默认绑定设备 URI (如 mumu12://1 或 adb://192.168.1.42:5555)',
                    isDense: true,
                    border: OutlineInputBorder(),
                  ),
                ),
              ],
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(ctx).pop(),
              child: const Text('关闭'),
            ),
            FilledButton.icon(
              onPressed: () async {
                final id = idCtrl.text.trim();
                if (id.isEmpty) return;
                await _daemon.upsertAccount(
                  id: id,
                  displayName: nameCtrl.text.trim().isEmpty
                      ? id
                      : nameCtrl.text.trim(),
                  deviceUri: deviceCtrl.text.trim(),
                );
                idCtrl.clear();
                nameCtrl.clear();
              },
              icon: const Icon(Icons.add),
              label: const Text('保存并切换'),
            ),
          ],
        ),
      ),
    );
    idCtrl.dispose();
    nameCtrl.dispose();
    deviceCtrl.dispose();
  }
}
