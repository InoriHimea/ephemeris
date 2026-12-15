import 'dart:io';
import 'package:flutter/material.dart';
import '../models/ephemeris_models.dart';
import '../services/daemon_service.dart';
import '../widgets/card_portrait_avatar.dart';

/// Multi-instance live device control, real-time capture/vision inspection with interactive ROI
/// overlay, read-only Box inventory scanning, and wireless ADB pairing (`T1-14`).
class DashboardPage extends StatefulWidget {
  final DaemonService daemon;
  const DashboardPage({super.key, required this.daemon});

  @override
  State<DashboardPage> createState() => _DashboardPageState();
}

class _DashboardPageState extends State<DashboardPage> {
  bool _showRoiOverlay = true;
  String _scanContainer = 'inventory';
  String _scanCategory = 'servant';
  bool _skipMaterials = true;
  bool _autoNavigate = true;
  bool _applyInGameFilter = false;

  @override
  Widget build(BuildContext context) {
    final daemon = widget.daemon;
    final devices = daemon.devices;
    final selectedUri = daemon.selectedDeviceUri;
    final sessions = daemon.sessions;
    final inspect = daemon.lastInspect;
    final previewBytes = inspect?.previewImageBytes;
    final previewPath = inspect?.previewImagePath;
    final hasPreviewFile = previewPath != null && File(previewPath).existsSync();

    return Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          // Top control header
          Row(
            children: [
              Text('多开并发实时监控台', style: Theme.of(context).textTheme.headlineSmall),
              const Spacer(),
              OutlinedButton.icon(
                onPressed: daemon.connected ? daemon.discoverDevices : null,
                icon: const Icon(Icons.devices),
                label: const Text('刷新设备'),
              ),
              const SizedBox(width: 8),
              OutlinedButton.icon(
                onPressed: daemon.connected ? () => _openWirelessAdbDialog(context) : null,
                icon: const Icon(Icons.wifi),
                label: const Text('Wi-Fi 无线调试'),
              ),
              const SizedBox(width: 8),
              FilterChip(
                label: const Text('ROI 调试框'),
                selected: _showRoiOverlay,
                onSelected: (v) => setState(() => _showRoiOverlay = v),
              ),
              const SizedBox(width: 10),
              FilledButton.icon(
                style: FilledButton.styleFrom(backgroundColor: Colors.red.shade700),
                onPressed: () => daemon.triggerGlobalPanicStop('UI_F12_PANIC_BUTTON'),
                icon: const Icon(Icons.emergency_share),
                label: const Text('全局急停 (F12)'),
              ),
            ],
          ),
          const SizedBox(height: 12),

          // Live discovered devices bar
          Card(
            child: Padding(
              padding: const EdgeInsets.all(12),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Wrap(
                    crossAxisAlignment: WrapCrossAlignment.center,
                    spacing: 8,
                    runSpacing: 6,
                    children: [
                      Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          const Icon(Icons.usb, size: 18),
                          const SizedBox(width: 6),
                          Text(
                            '已发现设备 (${devices.length})',
                            style: const TextStyle(fontWeight: FontWeight.w600),
                          ),
                        ],
                      ),
                      DropdownButton<String>(
                        value: _scanContainer,
                        isDense: true,
                        items: const [
                          DropdownMenuItem(value: 'inventory', child: Text('现行所持')),
                          DropdownMenuItem(value: 'second_archive', child: Text('灵基保管室')),
                          DropdownMenuItem(value: 'all', child: Text('全部仓库')),
                        ],
                        onChanged: (v) {
                          if (v != null) {
                            setState(() {
                              _scanContainer = v;
                              if (_scanContainer == 'second_archive' &&
                                  _scanCategory == 'command_code') {
                                _scanCategory = 'all';
                              }
                            });
                          }
                        },
                      ),
                      DropdownButton<String>(
                        value: _scanCategory,
                        isDense: true,
                        items: [
                          const DropdownMenuItem(value: 'all', child: Text('全部')),
                          const DropdownMenuItem(value: 'servant', child: Text('从者')),
                          const DropdownMenuItem(value: 'craft_essence', child: Text('概念礼装')),
                          if (_scanContainer != 'second_archive')
                            const DropdownMenuItem(value: 'command_code', child: Text('指令纹章')),
                        ],
                        onChanged: (v) {
                          if (v != null) setState(() => _scanCategory = v);
                        },
                      ),
                      Tooltip(
                        message: '盘点前自动在【编制 / 灵基一览 / 灵基保管室】间切换仓库并点击目标页签（选「全部」时将自动依次切换所有页签/仓库）',
                        child: FilterChip(
                          label: const Text('自动切仓/页签', style: TextStyle(fontSize: 12)),
                          selected: _autoNavigate,
                          visualDensity: VisualDensity.compact,
                          onSelected: (v) => setState(() => _autoNavigate = v),
                        ),
                      ),
                      if (_scanCategory == 'servant' || _scanCategory == 'all') ...[
                        Tooltip(
                          message: '盘点从者时自动过滤种火/芙芙并在进入底部素材区后自动提前停扫',
                          child: FilterChip(
                            label: const Text('跳过种火/芙芙', style: TextStyle(fontSize: 12)),
                            selected: _skipMaterials,
                            visualDensity: VisualDensity.compact,
                            onSelected: (v) => setState(() => _skipMaterials = v),
                          ),
                        ),
                        Tooltip(
                          message: '可选：在盘点前自动点开游戏内【筛选】，下滑勾选「种类：仅从者」并点击决定',
                          child: FilterChip(
                            label: const Text('游戏内筛选仅从者', style: TextStyle(fontSize: 12)),
                            selected: _applyInGameFilter,
                            visualDensity: VisualDensity.compact,
                            onSelected: (v) => setState(() => _applyInGameFilter = v),
                          ),
                        ),
                      ],
                      OutlinedButton.icon(
                        onPressed: () => _openCapacityConfigDialog(context),
                        icon: const Icon(Icons.tune, size: 16),
                        label: Text(
                          daemon.autoDetectCapacity
                              ? '容量: 自动识别'
                              : '容量: ${daemon.fallbackCapacityLimit}',
                          style: const TextStyle(fontSize: 12),
                        ),
                        style: OutlinedButton.styleFrom(
                          visualDensity: VisualDensity.compact,
                          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 8),
                  if (devices.isEmpty)
                    const Text(
                      '未检测到在线 MuMu 12 / 雷电 9 / Android 设备。请启动模拟器或通过 USB / Wi-Fi 无线调试连接手机后点击「刷新设备」。',
                      style: TextStyle(color: Colors.blueGrey),
                    )
                  else
                    Wrap(
                      spacing: 8,
                      runSpacing: 6,
                      children: [
                        for (final dev in devices)
                          ChoiceChip(
                            avatar: Icon(
                              dev.isRunning ? Icons.check_circle : Icons.pause_circle_outline,
                              size: 16,
                              color: dev.isRunning ? Colors.green : Colors.grey,
                            ),
                            label: Text('${dev.deviceUri} · ${dev.displayName}'),
                            selected: selectedUri == dev.deviceUri,
                            onSelected: (_) => daemon.selectDevice(dev.deviceUri),
                          ),
                      ],
                    ),
                  const SizedBox(height: 10),
                  Wrap(
                    spacing: 10,
                    runSpacing: 8,
                    children: [
                      FilledButton.icon(
                        onPressed: (daemon.connected && selectedUri != null && !daemon.busy)
                            ? () => daemon.inspectLiveDevice(selectedUri)
                            : null,
                        icon: daemon.busy
                            ? const SizedBox(
                                width: 16,
                                height: 16,
                                child: CircularProgressIndicator(strokeWidth: 2),
                              )
                            : const Icon(Icons.camera_alt_outlined),
                        label: const Text('实机截屏识别'),
                      ),
                      FilledButton.tonalIcon(
                        onPressed: (daemon.connected && selectedUri != null)
                            ? () => daemon.startInventoryScanSession(
                                  selectedUri,
                                  scroll: false,
                                  containerId: _scanContainer,
                                  assetCategory: _scanCategory,
                                  skipMaterials: _skipMaterials,
                                  autoNavigate: _autoNavigate,
                                  applyInGameFilter: _applyInGameFilter,
                                )
                            : null,
                        icon: const Icon(Icons.preview_outlined),
                        label: const Text('单页只读盘点 (Dry-Run)'),
                      ),
                      FilledButton.tonalIcon(
                        onPressed: (daemon.connected && selectedUri != null)
                            ? () => daemon.startInventoryScanSession(
                                  selectedUri,
                                  scroll: true,
                                  containerId: _scanContainer,
                                  assetCategory: _scanCategory,
                                  skipMaterials: _skipMaterials,
                                  autoNavigate: _autoNavigate,
                                  applyInGameFilter: _applyInGameFilter,
                                )
                            : null,
                        icon: const Icon(Icons.auto_mode),
                        label: const Text('自动翻页全仓盘点 (只读)'),
                      ),
                      OutlinedButton.icon(
                        onPressed: (daemon.connected && selectedUri != null && !daemon.busy)
                            ? () => daemon.scrollDeviceToTop(selectedUri)
                            : null,
                        icon: const Icon(Icons.vertical_align_top),
                        label: const Text('滚动回顶'),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
          const SizedBox(height: 10),

          // Active sessions strip
          if (sessions.isNotEmpty)
            SizedBox(
              height: 62,
              child: ListView.separated(
                scrollDirection: Axis.horizontal,
                itemCount: sessions.length,
                separatorBuilder: (_, __) => const SizedBox(width: 8),
                itemBuilder: (context, i) {
                  final s = sessions[i];
                  final active = s.state == 'RUNNING' || s.state == 'PAUSED';
                  final completed = s.state == 'COMPLETED';
                  final failed = s.state == 'FAILED';
                  return Card(
                    color: completed
                        ? Colors.green.shade50
                        : (failed ? Colors.red.shade50 : null),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Icon(
                            completed
                                ? Icons.check_circle
                                : (failed
                                    ? Icons.error_outline
                                    : (active ? Icons.sync : Icons.stop_circle_outlined)),
                            size: 18,
                            color: completed
                                ? Colors.green.shade700
                                : (failed
                                    ? Colors.red.shade700
                                    : (active ? Colors.blue.shade700 : Colors.grey)),
                          ),
                          const SizedBox(width: 8),
                          Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            mainAxisAlignment: MainAxisAlignment.center,
                            children: [
                              Text(
                                '${s.deviceUri} [${s.state}] ${s.progressPct}%',
                                style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 12),
                              ),
                              Text(
                                s.currentStep,
                                style: const TextStyle(fontSize: 11, color: Colors.blueGrey),
                              ),
                            ],
                          ),
                          if (active) ...[
                            const SizedBox(width: 8),
                            IconButton(
                              tooltip: '停止会话',
                              icon: const Icon(Icons.stop_circle_outlined, color: Colors.red),
                              onPressed: () => daemon.stopSession(s.sessionId),
                            ),
                          ],
                        ],
                      ),
                    ),
                  );
                },
              ),
            ),
          const SizedBox(height: 8),

          // Live preview canvas + recognized cells sidebar
          Expanded(
            child: Row(
              children: [
                Expanded(
                  flex: 7,
                  child: Card(
                    clipBehavior: Clip.antiAlias,
                    child: Column(
                      children: [
                        ListTile(
                          dense: true,
                          leading: const Icon(Icons.videocam_outlined),
                          title: Text(
                            inspect != null
                                ? '${inspect.source} (${inspect.width}×${inspect.height}, ${inspect.layout})'
                                : (selectedUri ?? '未选择设备'),
                          ),
                          subtitle: Text(
                            inspect != null
                                ? '${inspect.screenState != null ? '场景: ${inspect.screenState} · ' : ''}'
                                    '${(inspect.cols == 0 && inspect.rows == 0) ? 'UI 热区 ${inspect.boxes.length} 个' : '网格 ${inspect.cols}×${inspect.rows} · 命中 ${inspect.matchedCount} · 未知 ${inspect.unknownCount} · 锁定 ${inspect.lockedCount}'}'
                                    '${(inspect.headerCurrentCount != null && inspect.headerCapacityLimit != null) ? ' · 实时容量 ${inspect.headerCurrentCount}/${inspect.headerCapacityLimit}' : ''}'
                                    ' · 耗时 ${inspect.visionMs}ms · 更新 ${_formatClock(inspect.capturedAt)}'
                                : '开启自动刷新或点击「实机截屏识别」查看实时画面与 ROI 识别框',
                          ),
                          trailing: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              FilterChip(
                                label: Text(
                                  daemon.autoRefreshPreview
                                      ? '定时刷新 ${daemon.previewRefreshIntervalSec}s'
                                      : '定时刷新已关',
                                  style: const TextStyle(fontSize: 11),
                                ),
                                selected: daemon.autoRefreshPreview,
                                visualDensity: VisualDensity.compact,
                                onSelected: (v) => daemon.setAutoRefreshPreview(v),
                              ),
                              const SizedBox(width: 6),
                              DropdownButton<int>(
                                value: daemon.previewRefreshIntervalSec,
                                isDense: true,
                                underline: const SizedBox.shrink(),
                                items: const [
                                  DropdownMenuItem(value: 2, child: Text('2秒')),
                                  DropdownMenuItem(value: 3, child: Text('3秒')),
                                  DropdownMenuItem(value: 5, child: Text('5秒')),
                                  DropdownMenuItem(value: 10, child: Text('10秒')),
                                ],
                                onChanged: (sec) {
                                  if (sec != null) {
                                    daemon.setAutoRefreshPreview(true, intervalSec: sec);
                                  }
                                },
                              ),
                            ],
                          ),
                        ),
                        Expanded(
                          child: Container(
                            color: const Color(0xFF0F172A),
                            width: double.infinity,
                            child: Center(
                              child: AspectRatio(
                                aspectRatio: 16 / 9,
                                child: Stack(
                                  fit: StackFit.expand,
                                  children: [
                                    if (previewBytes != null)
                                      Image.memory(
                                        previewBytes,
                                        fit: BoxFit.fill,
                                        gaplessPlayback: true,
                                      )
                                    else if (hasPreviewFile)
                                      Image.file(
                                        File(previewPath),
                                        fit: BoxFit.fill,
                                        gaplessPlayback: true,
                                      )
                                    else
                                      const Center(
                                        child: Text(
                                          '等待实机画面采集 (1920×1080 规范化视口)',
                                          style: TextStyle(color: Colors.white70),
                                        ),
                                      ),
                                    if (_showRoiOverlay && inspect != null)
                                      CustomPaint(
                                        painter: _RoiOverlayPainter(inspect.boxes),
                                      ),
                                  ],
                                ),
                              ),
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
                const SizedBox(width: 12),
                Expanded(
                  flex: 3,
                  child: Card(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Padding(
                          padding: const EdgeInsets.all(12),
                          child: Text(
                            (inspect != null && inspect.cols == 0 && inspect.rows == 0)
                                ? '当前场景 UI 热区 (${inspect.boxes.length})'
                                : '当前页识别明细 (${inspect?.boxes.length ?? 0})',
                            style: const TextStyle(fontWeight: FontWeight.w600),
                          ),
                        ),
                        const Divider(height: 1),
                        Expanded(
                          child: inspect == null || inspect.boxes.isEmpty
                              ? const Center(
                                  child: Padding(
                                    padding: EdgeInsets.all(16),
                                    child: Text(
                                      '暂无识别结果。\n请先在模拟器中打开「灵基一览」并点击「实机截屏识别」。',
                                      textAlign: TextAlign.center,
                                      style: TextStyle(color: Colors.blueGrey),
                                    ),
                                  ),
                                )
                              : ListView.separated(
                                  itemCount: inspect.boxes.length,
                                  separatorBuilder: (_, __) => const Divider(height: 1),
                                  itemBuilder: (context, idx) {
                                    final b = inspect.boxes[idx];
                                    final isUi = b.assetId.startsWith('ui:');
                                    final cx = (b.x + b.width * 0.5).round();
                                    final cy = (b.y + b.height * 0.5).round();
                                    return ListTile(
                                      dense: true,
                                      leading: isUi
                                          ? CircleAvatar(
                                              radius: 18,
                                              backgroundColor:
                                                  Color(b.colorArgb).withValues(alpha: 0.16),
                                              child: Icon(
                                                Icons.my_location,
                                                size: 18,
                                                color: Color(b.colorArgb),
                                              ),
                                            )
                                          : CardPortraitAvatar(
                                              iconPath: b.iconPath,
                                              faceUrl: b.faceUrl,
                                              isUnknown: b.isUnknown,
                                              size: 36,
                                            ),
                                      trailing: Icon(
                                        isUi
                                            ? Icons.touch_app_outlined
                                            : (b.isUnknown
                                                ? Icons.warning_amber
                                                : (b.isLocked ? Icons.lock : Icons.check_circle)),
                                        size: 16,
                                        color: Color(b.colorArgb),
                                      ),
                                      title: Text(
                                        b.label,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: const TextStyle(fontSize: 12),
                                      ),
                                      subtitle: Text(
                                        isUi
                                            ? '点击中心 ($cx, $cy) · ${b.width.round()}×${b.height.round()}'
                                            : '${b.assetId} · margin=${b.margin.toStringAsFixed(3)}',
                                        style: const TextStyle(fontSize: 11),
                                      ),
                                    );
                                  },
                                ),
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

  Future<void> _openCapacityConfigDialog(BuildContext context) async {
    final daemon = widget.daemon;
    var autoDetect = daemon.autoDetectCapacity;
    final capCtrl = TextEditingController(text: daemon.fallbackCapacityLimit.toString());
    final overflowCtrl = TextEditingController(text: daemon.overflowAllowance.toString());
    final marginCtrl = TextEditingController(text: daemon.safetyMarginPages.toString());
    final overrideCtrl = TextEditingController(text: daemon.maxPagesOverride.toString());

    await showDialog<void>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDialogState) => AlertDialog(
          title: const Text('动态容量与扫描上限配置'),
          content: SizedBox(
            width: 440,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                SwitchListTile(
                  contentPadding: EdgeInsets.zero,
                  title: const Text('自动识别游戏内实时容量（推荐）'),
                  subtitle: const Text(
                    '盘点第 1 页时自动识别当前页签的「已持有 / 容量上限」（如 638/1000），自动适应周年庆扩容与绿方块扩容灵基保管室。',
                    style: TextStyle(fontSize: 12),
                  ),
                  value: autoDetect,
                  onChanged: (v) => setDialogState(() => autoDetect = v),
                ),
                const SizedBox(height: 8),
                TextField(
                  controller: capCtrl,
                  keyboardType: TextInputType.number,
                  decoration: const InputDecoration(
                    labelText: '兜底容量上限（无法识别实时计数时生效）',
                    helperText: '支持任意扩容后的上限（如 1000 / 1200 / 1500 / 2000）',
                    border: OutlineInputBorder(),
                    isDense: true,
                  ),
                ),
                const SizedBox(height: 10),
                Row(
                  children: [
                    Expanded(
                      child: TextField(
                        controller: overflowCtrl,
                        keyboardType: TextInputType.number,
                        decoration: const InputDecoration(
                          labelText: '允许超额数量',
                          helperText: '默认 +100',
                          border: OutlineInputBorder(),
                          isDense: true,
                        ),
                      ),
                    ),
                    const SizedBox(width: 10),
                    Expanded(
                      child: TextField(
                        controller: marginCtrl,
                        keyboardType: TextInputType.number,
                        decoration: const InputDecoration(
                          labelText: '额外安全余量页数',
                          helperText: '默认 +20 页',
                          border: OutlineInputBorder(),
                          isDense: true,
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: overrideCtrl,
                  keyboardType: TextInputType.number,
                  decoration: const InputDecoration(
                    labelText: '手动强制最大翻页数（0 = 自动动态计算）',
                    border: OutlineInputBorder(),
                    isDense: true,
                  ),
                ),
              ],
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(ctx).pop(),
              child: const Text('取消'),
            ),
            FilledButton(
              onPressed: () {
                daemon.updateScanCapacityConfig(
                  autoDetect: autoDetect,
                  fallbackCapacity: int.tryParse(capCtrl.text.trim()) ?? 1000,
                  overflow: int.tryParse(overflowCtrl.text.trim()) ?? 100,
                  safetyMargin: int.tryParse(marginCtrl.text.trim()) ?? 20,
                  maxPagesManual: int.tryParse(overrideCtrl.text.trim()) ?? 0,
                );
                Navigator.of(ctx).pop();
              },
              child: const Text('保存配置'),
            ),
          ],
        ),
      ),
    );
  }

  Future<void> _openWirelessAdbDialog(BuildContext context) async {
    final addrCtrl = TextEditingController();
    final codeCtrl = TextEditingController();
    List<AdbMdnsServiceModel> mdns = const [];
    String feedback = '可点击「扫描局域网」自动发现 Android 11+ 无线调试，或直接输入 IP:端口连接/配对。';

    await showDialog<void>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDialogState) => AlertDialog(
          title: const Text('Android Wi-Fi 无线调试管理'),
          content: SizedBox(
            width: 480,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: [
                    FilledButton.tonalIcon(
                      onPressed: () async {
                        try {
                          final list = await widget.daemon.scanWirelessAdbMdns();
                          setDialogState(() {
                            mdns = list;
                            feedback = list.isEmpty
                                ? '未发现 mDNS 无线调试广播（请确认手机与电脑同 Wi-Fi 且已开启无线调试）'
                                : '发现 ${list.length} 个局域网无线调试端点';
                          });
                        } catch (e) {
                          setDialogState(() => feedback = '扫描失败：$e');
                        }
                      },
                      icon: const Icon(Icons.radar),
                      label: const Text('扫描局域网 mDNS'),
                    ),
                    OutlinedButton.icon(
                      onPressed: () async {
                        try {
                          final msg = await widget.daemon.enableAdbTcpip();
                          setDialogState(() => feedback = msg);
                        } catch (e) {
                          setDialogState(() => feedback = '切换 TCP/IP 失败：$e');
                        }
                      },
                      icon: const Icon(Icons.usb),
                      label: const Text('USB 一键转 Wi-Fi (5555)'),
                    ),
                  ],
                ),
                const SizedBox(height: 12),
                if (mdns.isNotEmpty)
                  SizedBox(
                    height: 120,
                    child: ListView(
                      children: [
                        for (final svc in mdns)
                          ListTile(
                            dense: true,
                            leading: Chip(
                              label: Text(svc.isPairing ? 'PAIR' : 'CONNECT',
                                  style: const TextStyle(fontSize: 10)),
                            ),
                            title: Text(svc.address),
                            subtitle: Text(svc.instanceName),
                            trailing: svc.isPairing
                                ? TextButton(
                                    onPressed: () => addrCtrl.text = svc.address,
                                    child: const Text('填入配对'),
                                  )
                                : FilledButton.tonal(
                                    onPressed: () async {
                                      try {
                                        final msg =
                                            await widget.daemon.connectWirelessAdb(svc.address);
                                        setDialogState(() => feedback = msg);
                                      } catch (e) {
                                        setDialogState(() => feedback = '连接失败：$e');
                                      }
                                    },
                                    child: const Text('直连'),
                                  ),
                          ),
                      ],
                    ),
                  ),
                TextField(
                  controller: addrCtrl,
                  decoration: const InputDecoration(
                    labelText: '设备地址 (IP:端口)',
                    hintText: '例如 192.168.1.42:5555 或配对端口',
                    border: OutlineInputBorder(),
                    isDense: true,
                  ),
                ),
                const SizedBox(height: 8),
                TextField(
                  controller: codeCtrl,
                  decoration: const InputDecoration(
                    labelText: '6 位配对码（仅首次配对需要）',
                    hintText: '留空则直接连接',
                    border: OutlineInputBorder(),
                    isDense: true,
                  ),
                ),
                const SizedBox(height: 10),
                Text(feedback, style: const TextStyle(fontSize: 12, color: Colors.blueGrey)),
              ],
            ),
          ),
          actions: [
            TextButton(onPressed: () => Navigator.pop(ctx), child: const Text('关闭')),
            OutlinedButton(
              onPressed: () async {
                if (addrCtrl.text.trim().isEmpty || codeCtrl.text.trim().isEmpty) return;
                try {
                  final msg = await widget.daemon.pairWirelessAdb(addrCtrl.text, codeCtrl.text);
                  setDialogState(() => feedback = msg);
                } catch (e) {
                  setDialogState(() => feedback = '配对失败：$e');
                }
              },
              child: const Text('配对'),
            ),
            FilledButton(
              onPressed: () async {
                if (addrCtrl.text.trim().isEmpty) return;
                try {
                  final msg = await widget.daemon.connectWirelessAdb(addrCtrl.text);
                  setDialogState(() => feedback = msg);
                } catch (e) {
                  setDialogState(() => feedback = '连接失败：$e');
                }
              },
              child: const Text('连接'),
            ),
          ],
        ),
      ),
    );
    addrCtrl.dispose();
    codeCtrl.dispose();
  }

  String _formatClock(DateTime dt) {
    final l = dt.toLocal();
    final hh = l.hour.toString().padLeft(2, '0');
    final mm = l.minute.toString().padLeft(2, '0');
    final ss = l.second.toString().padLeft(2, '0');
    return '$hh:$mm:$ss';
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
      if (box.width <= 0 || box.height <= 0) continue;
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
            fontSize: 10,
            fontWeight: FontWeight.bold,
            backgroundColor: Colors.black87,
          ),
        ),
        textDirection: TextDirection.ltr,
      )..layout(maxWidth: rect.width.clamp(60.0, 260.0));
      tp.paint(canvas, Offset(rect.left + 2, rect.top + 2));
    }
  }

  @override
  bool shouldRepaint(covariant _RoiOverlayPainter oldDelegate) => oldDelegate.boxes != boxes;
}
