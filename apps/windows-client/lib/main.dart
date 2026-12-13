import 'dart:io';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'pages/asset_gallery_page.dart';
import 'pages/audit_and_cron_page.dart';
import 'pages/dashboard_page.dart';
import 'pages/high_tier_review_page.dart';
import 'pages/schema_form_page.dart';
import 'services/daemon_service.dart';

void main() {
  runApp(const EphemerisApp());
}

class EphemerisApp extends StatefulWidget {
  const EphemerisApp({super.key});

  @override
  State<EphemerisApp> createState() => _EphemerisAppState();
}

class _EphemerisAppState extends State<EphemerisApp> {
  final DaemonService _daemon = DaemonService();
  int _navIndex = 0;

  @override
  void dispose() {
    _daemon.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Ephemeris（星历）桌面控制台',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(
        colorScheme: ColorScheme.fromSeed(seedColor: const Color(0xFF1E3A8A)),
        useMaterial3: true,
      ),
      home: CallbackShortcuts(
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
                SchemaFormPage(daemon: _daemon),
                AuditAndCronPage(daemon: _daemon),
              ];

              final pendingCount = _daemon.pendingActions
                  .where((a) => a.status == 'PENDING_USER_REVIEW')
                  .length;

              return Scaffold(
                appBar: AppBar(
                  title: const Text('Ephemeris（星历）'),
                  actions: [
                    Padding(
                      padding: const EdgeInsets.only(right: 8),
                      child: Chip(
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
                      tooltip: '退出 GUI（后台守护进程继续驻留）',
                      icon: const Icon(Icons.exit_to_app),
                      onPressed: () => _showCloseOptionsDialog(context),
                    ),
                  ],
                ),
                body: Column(
                  children: [
                    Expanded(
                      child: Row(
                        children: [
                          NavigationRail(
                            selectedIndex: _navIndex,
                            onDestinationSelected: (i) => setState(() => _navIndex = i),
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
                                icon: Icon(Icons.tune),
                                label: Text('插件配置'),
                              ),
                              const NavigationRailDestination(
                                icon: Icon(Icons.history),
                                label: Text('审计/定时'),
                              ),
                            ],
                          ),
                          const VerticalDivider(thickness: 1, width: 1),
                          Expanded(child: pages[_navIndex]),
                        ],
                      ),
                    ),
                    // Live status footer bar
                    Container(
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
                          if (_daemon.packVersion != null)
                            Text(
                              '特征包: ${_daemon.packVersion} · 图鉴 ${_daemon.totalCatalogCount} 条',
                              style: const TextStyle(fontSize: 12),
                            ),
                        ],
                      ),
                    ),
                  ],
                ),
              );
            },
          ),
        ),
      ),
    );
  }

  Future<void> _showCloseOptionsDialog(BuildContext context) async {
    await showDialog<void>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('关闭控制台窗口'),
        content: const Text(
          'ephemerisd 后台守护进程采用前后台解耦架构。退出 GUI 后，后台挂机任务与 Cron 定时巡检将继续运行，并自动释放预览开销。',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: const Text('取消'),
          ),
          FilledButton(
            onPressed: () async {
              await _daemon.detachGuiKeepDaemonRunning();
              if (ctx.mounted) Navigator.pop(ctx);
              exit(0);
            },
            child: const Text('退出 GUI（守护进程继续后台驻留）'),
          ),
        ],
      ),
    );
  }
}
