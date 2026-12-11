import 'package:flutter/material.dart';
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
      home: AnimatedBuilder(
        animation: _daemon,
        builder: (context, _) {
          final pages = [
            DashboardPage(daemon: _daemon),
            AssetGalleryPage(daemon: _daemon),
            HighTierReviewPage(daemon: _daemon),
            SchemaFormPage(daemon: _daemon),
            AuditAndCronPage(daemon: _daemon),
          ];

          return Scaffold(
            appBar: AppBar(
              title: const Text('Ephemeris（星历）'),
              actions: [
                if (_daemon.devUnsignedPluginLoaded)
                  Container(
                    padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
                    margin: const EdgeInsets.only(right: 12),
                    decoration: BoxDecoration(
                      color: Colors.amber.shade300,
                      borderRadius: BorderRadius.circular(6),
                    ),
                    child: const Text(
                      'DEV UNSIGNED PLUGIN',
                      style: TextStyle(fontWeight: FontWeight.bold, color: Colors.black),
                    ),
                  ),
                IconButton(
                  tooltip: '关闭窗口选项（最小化托盘 / 退出 GUI 后台驻留）',
                  icon: const Icon(Icons.exit_to_app),
                  onPressed: () => _showCloseOptionsDialog(context),
                ),
              ],
            ),
            body: Row(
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
                        label: Text(
                          '${_daemon.pendingActions.where((a) => a.status == 'PENDING_USER_REVIEW').length}',
                        ),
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
          );
        },
      ),
    );
  }

  Future<void> _showCloseOptionsDialog(BuildContext context) async {
    await showDialog<void>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('关闭控制台窗口'),
        content: const Text(
          'ephemerisd 后台守护进程采用前后台解耦架构。退出 GUI 后，后台挂机任务与 Cron 定时巡检将继续运行，并自动停止共享内存画面拷贝（0 预览开销）。',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: const Text('最小化到系统托盘'),
          ),
          FilledButton(
            onPressed: () async {
              await _daemon.detachGuiKeepDaemonRunning();
              if (ctx.mounted) Navigator.pop(ctx);
            },
            child: const Text('退出 GUI（守护进程继续后台驻留）'),
          ),
        ],
      ),
    );
  }
}
