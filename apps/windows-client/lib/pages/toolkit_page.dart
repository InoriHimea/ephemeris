import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../models/ephemeris_models.dart';
import '../services/daemon_service.dart';

class ToolkitPage extends StatefulWidget {
  final DaemonService daemon;

  const ToolkitPage({super.key, required this.daemon});

  @override
  State<ToolkitPage> createState() => _ToolkitPageState();
}

class _ToolkitPageState extends State<ToolkitPage> {
  final TextEditingController _downloadProxyCtrl =
      TextEditingController(text: 'http://127.0.0.1:7890');
  final TextEditingController _emuProxyCtrl = TextEditingController();
  final TextEditingController _localPkgCtrl = TextEditingController();
  final TextEditingController _autoLaunchPkgCtrl = TextEditingController();
  String _proxyMode = 'adb_reverse';

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) async {
      if (!widget.daemon.connected) return;
      if (widget.daemon.toolkitPresets.isEmpty) {
        await widget.daemon.refreshToolkitPresets();
      }
      if (widget.daemon.toolkitEnv == null &&
          widget.daemon.devices.isNotEmpty) {
        final env = await widget.daemon.refreshToolkitEnv();
        if (mounted && env != null) {
          if (env.detectedHostProxies.isNotEmpty) {
            final first = env.detectedHostProxies.first;
            _downloadProxyCtrl.text = 'http://${first.hostPort}';
            if (_emuProxyCtrl.text.isEmpty) {
              _emuProxyCtrl.text = first.hostPort;
            }
          } else if (_emuProxyCtrl.text.isEmpty &&
              env.suggestedHostLanIp != null) {
            _emuProxyCtrl.text = '${env.suggestedHostLanIp}:7890';
          }
        }
      }
    });
  }

  @override
  void dispose() {
    _downloadProxyCtrl.dispose();
    _emuProxyCtrl.dispose();
    _localPkgCtrl.dispose();
    _autoLaunchPkgCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final d = widget.daemon;
    final devices = d.devices;
    final activeDevice = d.selectedDeviceUri ??
        (devices.isNotEmpty ? devices.first.deviceUri : 'mumu12://0');
    final env = d.toolkitEnv;
    final presets = d.toolkitPresets;
    final installedPkgMap = <String, ToolkitAppStatusModel>{
      if (env != null)
        for (final app in env.apps) app.packageName: app,
    };

    final prog = d.toolkitProgress;

    return Column(
      children: [
        if (prog != null)
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 12, 16, 0),
            child: _buildProgressCard(context, d, prog),
          ),
        Expanded(
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
          Wrap(
            spacing: 12,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Text(
                '模擬器與遊戲環境一鍵工具箱',
                style: Theme.of(context).textTheme.headlineSmall,
              ),
              SizedBox(
                width: 260,
                child: DropdownButtonFormField<String>(
                  value: devices.any((x) => x.deviceUri == activeDevice)
                      ? activeDevice
                      : null,
                  decoration: const InputDecoration(
                    labelText: '目標裝置',
                    isDense: true,
                    border: OutlineInputBorder(),
                  ),
                  hint: Text(activeDevice),
                  items: devices
                      .map((dev) => DropdownMenuItem<String>(
                            value: dev.deviceUri,
                            child: Text(
                              '${dev.displayName} (${dev.deviceUri})',
                              overflow: TextOverflow.ellipsis,
                            ),
                          ))
                      .toList(),
                  onChanged: (v) {
                    if (v != null) d.selectDevice(v);
                  },
                ),
              ),
              FilledButton.tonalIcon(
                onPressed: (!d.connected || d.toolkitBusy)
                    ? null
                    : () async {
                        final res =
                            await d.refreshToolkitEnv(deviceUri: activeDevice);
                        if (mounted &&
                            res != null &&
                            _emuProxyCtrl.text.isEmpty &&
                            res.suggestedHostLanIp != null) {
                          _emuProxyCtrl.text = '${res.suggestedHostLanIp}:7890';
                        }
                      },
                icon: const Icon(Icons.radar_outlined, size: 18),
                label: const Text('檢測環境狀態'),
              ),
              if (d.toolkitBusy)
                const SizedBox(
                  width: 20,
                  height: 20,
                  child: CircularProgressIndicator(strokeWidth: 2),
                ),
            ],
          ),
          const SizedBox(height: 12),

          // Live Environment Status Banner
          Card(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: env == null
                  ? const Text(
                      '點擊上方「檢測環境狀態」，自動檢查 MuMu 12 / 手機的 Google 框架（GSF/GMS/Play）、QooApp、APKPure、MementoMori、FGO、解析度、語系與網路代理。',
                      style: TextStyle(color: Colors.black54),
                    )
                  : Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Wrap(
                          spacing: 8,
                          runSpacing: 6,
                          children: [
                            _statusPill(
                              'Google 框架 (GSF+GMS)',
                              env.gmsReady,
                            ),
                            _statusPill(
                              'Google Play 商店',
                              env.playStoreInstalled,
                            ),
                            _statusPill(
                              'MementoMori',
                              env.mementomoriInstalled,
                            ),
                            _statusPill(
                              'FGO 國服',
                              env.fgoCnInstalled,
                            ),
                            Chip(
                              label: Text(
                                'Android ${env.androidVersion} · ${env.cpuAbi} · ${env.displaySize}',
                                style: const TextStyle(fontSize: 12),
                              ),
                            ),
                            Chip(
                              label: Text(
                                '語系: ${env.systemLocale} · 代理: ${env.currentHttpProxy}',
                                style: const TextStyle(fontSize: 12),
                              ),
                            ),
                          ],
                        ),
                        const SizedBox(height: 10),
                        Wrap(
                          spacing: 8,
                          runSpacing: 6,
                          children: [
                            ActionChip(
                              avatar: const Icon(Icons.translate, size: 16),
                              label: const Text('打開語言設定（切繁中）'),
                              onPressed: d.toolkitBusy
                                  ? null
                                  : () => d.runToolkitAction(
                                        'open_locale_settings',
                                        deviceUri: activeDevice,
                                      ),
                            ),
                            ActionChip(
                              avatar: const Icon(Icons.aspect_ratio, size: 16),
                              label: const Text('設為 1920x1080 橫屏'),
                              onPressed: d.toolkitBusy
                                  ? null
                                  : () => d.runToolkitAction(
                                        'set_resolution_1080p',
                                        deviceUri: activeDevice,
                                      ),
                            ),
                            ActionChip(
                              avatar: const Icon(Icons.play_arrow, size: 16),
                              label: const Text('啟動 MementoMori'),
                              onPressed: d.toolkitBusy
                                  ? null
                                  : () => d.runToolkitAction(
                                        'launch_mementomori',
                                        deviceUri: activeDevice,
                                      ),
                            ),
                            ActionChip(
                              avatar: const Icon(Icons.play_arrow, size: 16),
                              label: const Text('啟動 FGO 國服'),
                              onPressed: d.toolkitBusy
                                  ? null
                                  : () => d.runToolkitAction(
                                        'launch_fgo_cn',
                                        deviceUri: activeDevice,
                                      ),
                            ),
                            ActionChip(
                              avatar: const Icon(Icons.storefront, size: 16),
                              label: const Text('啟動 MuMu 遊戲中心'),
                              onPressed: d.toolkitBusy
                                  ? null
                                  : () => d.runToolkitAction(
                                        'launch_mumu_store',
                                        deviceUri: activeDevice,
                                      ),
                            ),
                            if (installedPkgMap['com.goplaycn.googleinstall']
                                    ?.installed ==
                                true)
                              ActionChip(
                                avatar: Icon(
                                  Icons.delete_sweep_outlined,
                                  size: 16,
                                  color: Colors.red.shade700,
                                ),
                                backgroundColor: Colors.red.shade50,
                                label: Text(
                                  '清理衝突的 Go 谷歌安裝器',
                                  style: TextStyle(color: Colors.red.shade900),
                                ),
                                onPressed: d.toolkitBusy
                                    ? null
                                    : () => d.runToolkitAction(
                                          'uninstall_go_google_installer',
                                          deviceUri: activeDevice,
                                        ),
                              ),
                          ],
                        ),
                      ],
                    ),
            ),
          ),
          const SizedBox(height: 12),

          // Proxy Configuration Card (Multi-Emulator Universal Proxy Engine)
          Card(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      const Expanded(
                        child: Text(
                          '多模擬器通用網路代理引擎（自動偵測宿主機代理 · 支援 MuMu / 雷電 / 藍疊 / 夜神 / 真機）',
                          style: TextStyle(fontWeight: FontWeight.w600),
                        ),
                      ),
                      if (env != null && env.emulatorLabel.isNotEmpty)
                        Chip(
                          visualDensity: VisualDensity.compact,
                          label: Text(
                            '${env.emulatorLabel}${env.deviceGatewayIp != null ? " · 網關 ${env.deviceGatewayIp}" : ""}',
                            style: const TextStyle(fontSize: 11),
                          ),
                        ),
                    ],
                  ),
                  const SizedBox(height: 8),
                  if (env != null && env.detectedHostProxies.isNotEmpty) ...[
                    Wrap(
                      spacing: 6,
                      runSpacing: 6,
                      crossAxisAlignment: WrapCrossAlignment.center,
                      children: [
                        const Text(
                          '偵測到宿主機活躍代理（點擊一鍵填入）：',
                          style: TextStyle(fontSize: 12, color: Colors.black54),
                        ),
                        for (final cand in env.detectedHostProxies)
                          ActionChip(
                            avatar: const Icon(Icons.bolt,
                                size: 15, color: Colors.green),
                            label: Text(
                              '${cand.hostPort} (${cand.sourceLabel})',
                              style: const TextStyle(fontSize: 11),
                            ),
                            onPressed: () {
                              setState(() {
                                _downloadProxyCtrl.text =
                                    'http://${cand.hostPort}';
                                _emuProxyCtrl.text = cand.hostPort;
                              });
                            },
                          ),
                      ],
                    ),
                    const SizedBox(height: 8),
                  ],
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: [
                      ChoiceChip(
                        label: const Text('ADB 反向隧道（推薦·全模擬器免開 Allow LAN）'),
                        selected: _proxyMode == 'adb_reverse',
                        onSelected: (v) {
                          if (v) setState(() => _proxyMode = 'adb_reverse');
                        },
                      ),
                      ChoiceChip(
                        label: const Text('網關 / 局域網直連（無線真機 / Allow LAN）'),
                        selected: _proxyMode == 'gateway_lan',
                        onSelected: (v) {
                          if (v) setState(() => _proxyMode = 'gateway_lan');
                        },
                      ),
                      if (env != null && env.activeAdbReverseRules.isNotEmpty)
                        Chip(
                          backgroundColor: Colors.green.shade50,
                          label: Text(
                            '活躍隧道：${env.activeAdbReverseRules.join(", ")}',
                            style: TextStyle(
                                fontSize: 11, color: Colors.green.shade900),
                          ),
                        ),
                    ],
                  ),
                  const SizedBox(height: 10),
                  Wrap(
                    spacing: 10,
                    runSpacing: 10,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: [
                      SizedBox(
                        width: 250,
                        child: TextField(
                          controller: _downloadProxyCtrl,
                          decoration: const InputDecoration(
                            labelText: '本機下載代理（給下方一鍵下載使用）',
                            hintText: 'http://127.0.0.1:7897',
                            isDense: true,
                            border: OutlineInputBorder(),
                          ),
                        ),
                      ),
                      SizedBox(
                        width: 260,
                        child: TextField(
                          controller: _emuProxyCtrl,
                          decoration: InputDecoration(
                            labelText: _proxyMode == 'adb_reverse'
                                ? '宿主機代理端口或位址（留空自動偵測）'
                                : '直連代理 (主機IP:端口 或端口自動解析網關)',
                            hintText: _proxyMode == 'adb_reverse'
                                ? '7897 或 127.0.0.1:7890'
                                : (env?.suggestedHostLanIp != null
                                    ? '${env!.suggestedHostLanIp}:7890'
                                    : '192.168.1.10:7890 或 10.0.2.2:7890'),
                            isDense: true,
                            border: const OutlineInputBorder(),
                          ),
                        ),
                      ),
                      FilledButton.icon(
                        onPressed: (!d.connected || d.toolkitBusy)
                            ? null
                            : () => d.setToolkitProxy(
                                  deviceUri: activeDevice,
                                  proxyHostPort: _emuProxyCtrl.text,
                                  mode: _proxyMode,
                                  applyToAll: false,
                                ),
                        icon: const Icon(Icons.vpn_lock_outlined, size: 18),
                        label: const Text('套用至當前裝置'),
                      ),
                      FilledButton.tonalIcon(
                        onPressed: (!d.connected || d.toolkitBusy)
                            ? null
                            : () => d.setToolkitProxy(
                                  deviceUri: activeDevice,
                                  proxyHostPort: _emuProxyCtrl.text,
                                  mode: _proxyMode,
                                  applyToAll: true,
                                ),
                        icon: const Icon(Icons.devices_other, size: 18),
                        label: const Text('套用至全部在線模擬器'),
                      ),
                      OutlinedButton.icon(
                        onPressed: (!d.connected || d.toolkitBusy)
                            ? null
                            : () => d.testToolkitProxy(deviceUri: activeDevice),
                        icon: const Icon(Icons.network_check, size: 18),
                        label: const Text('測試連通性'),
                      ),
                      OutlinedButton.icon(
                        onPressed: (!d.connected || d.toolkitBusy)
                            ? null
                            : () => d.setToolkitProxy(
                                  deviceUri: activeDevice,
                                  proxyHostPort: '',
                                  mode: 'clear',
                                  applyToAll: false,
                                ),
                        icon: const Icon(Icons.clear, size: 18),
                        label: const Text('清除代理'),
                      ),
                    ],
                  ),
                  const SizedBox(height: 10),
                  Container(
                    width: double.infinity,
                    padding: const EdgeInsets.all(10),
                    decoration: BoxDecoration(
                      color: Colors.blue.shade50,
                      borderRadius: BorderRadius.circular(8),
                      border: Border.all(color: Colors.blue.shade200),
                    ),
                    child: const Text(
                      'MementoMori（Unity / gRPC）登入連網說明：\n'
                      '1. 推薦使用「ADB 反向隧道」模式：自動將模擬器 127.0.0.1:<端口> 映射至宿主機代理，無需開啟 Allow LAN 也不受防火牆阻攔，MuMu 12 / 雷電 9 / 藍疊 / 夜神 / USB 真機全通用。\n'
                      '2. 若 Google Play / 瀏覽器已通但 MementoMori 登入仍提示連線失敗（因 Unity 部分原生連線不讀取系統 HTTP 代理），請在宿主機代理軟體（Clash Verge / Mihomo / v2rayN）開啟「TUN 模式（虛擬網卡）」即可透明接管全部模擬器遊戲流量；或在模擬器內 VPN 轉發工具填入 127.0.0.1:<端口>。',
                      style: TextStyle(fontSize: 12),
                    ),
                  ),
                  if (d.lastToolkitProxyTest != null) ...[
                    const SizedBox(height: 8),
                    Container(
                      width: double.infinity,
                      padding: const EdgeInsets.all(10),
                      decoration: BoxDecoration(
                        color: d.lastToolkitProxyTest!.ok
                            ? Colors.green.shade50
                            : Colors.orange.shade50,
                        borderRadius: BorderRadius.circular(8),
                        border: Border.all(
                          color: d.lastToolkitProxyTest!.ok
                              ? Colors.green.shade300
                              : Colors.orange.shade300,
                        ),
                      ),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            '連通性自檢（${d.lastToolkitProxyTest!.ok ? "通過" : "需檢查"}）：${d.lastToolkitProxyTest!.detail}',
                            style: TextStyle(
                              fontSize: 12,
                              fontWeight: FontWeight.w600,
                              color: d.lastToolkitProxyTest!.ok
                                  ? Colors.green.shade900
                                  : Colors.orange.shade900,
                            ),
                          ),
                          if (d.lastToolkitProxyTest!.unityTunHint.isNotEmpty)
                            Padding(
                              padding: const EdgeInsets.only(top: 4),
                              child: Text(
                                d.lastToolkitProxyTest!.unityTunHint,
                                style: const TextStyle(fontSize: 11),
                              ),
                            ),
                        ],
                      ),
                    ),
                  ],
                ],
              ),
            ),
          ),
          const SizedBox(height: 12),

          // One-Click Official Presets
          Text(
            '一鍵環境與應用預設（谷歌三件套 / 應用市場 / 遊戲）',
            style: Theme.of(context).textTheme.titleMedium,
          ),
          const SizedBox(height: 8),
          Wrap(
            spacing: 12,
            runSpacing: 12,
            children: presets.map((p) {
              final appStatus = installedPkgMap[p.packageName];
              final isInstalled = appStatus?.installed ?? false;
              return SizedBox(
                width: 360,
                child: Card(
                  child: Padding(
                    padding: const EdgeInsets.all(14),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            Expanded(
                              child: Text(
                                p.name,
                                style: const TextStyle(
                                  fontWeight: FontWeight.w600,
                                  fontSize: 14,
                                ),
                              ),
                            ),
                            if (isInstalled)
                              Container(
                                padding: const EdgeInsets.symmetric(
                                    horizontal: 8, vertical: 2),
                                decoration: BoxDecoration(
                                  color: Colors.green.shade50,
                                  borderRadius: BorderRadius.circular(12),
                                  border:
                                      Border.all(color: Colors.green.shade300),
                                ),
                                child: Text(
                                  '已安裝${appStatus?.versionName != null ? " ${appStatus!.versionName}" : ""}',
                                  style: TextStyle(
                                    fontSize: 11,
                                    color: Colors.green.shade800,
                                  ),
                                ),
                              ),
                          ],
                        ),
                        const SizedBox(height: 6),
                        Text(
                          p.description,
                          style: const TextStyle(
                              fontSize: 12, color: Colors.black87),
                        ),
                        const SizedBox(height: 10),
                        Row(
                          children: [
                            FilledButton.icon(
                              onPressed: (!d.connected || d.toolkitBusy)
                                  ? null
                                  : () => d.installToolkitPreset(
                                        p.id,
                                        deviceUri: activeDevice,
                                        proxyUrl: _downloadProxyCtrl.text,
                                      ),
                              icon: Icon(
                                p.actionKind == 'device_action'
                                    ? Icons.open_in_new
                                    : Icons.download_for_offline_outlined,
                                size: 16,
                              ),
                              label: Text(
                                p.actionKind == 'device_action'
                                    ? '一鍵喚起'
                                    : '一鍵安裝',
                              ),
                            ),
                            const SizedBox(width: 8),
                            if (p.officialPageUrl != null)
                              TextButton(
                                onPressed: () {
                                  Clipboard.setData(
                                      ClipboardData(text: p.officialPageUrl!));
                                  ScaffoldMessenger.of(context).showSnackBar(
                                    SnackBar(
                                      content: Text(
                                          '已複製官網連結：${p.officialPageUrl}'),
                                    ),
                                  );
                                },
                                child: const Text('複製官網頁'),
                              ),
                          ],
                        ),
                      ],
                    ),
                  ),
                ),
              );
            }).toList(),
          ),
          const SizedBox(height: 16),

          // Smart Local APK / XAPK / APKS / URL Installer
          Card(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  const Text(
                    '本地 .apk / .xapk / .apks / 直鏈智能安裝器（自動拆包 install-multiple + 推送 OBB）',
                    style: TextStyle(fontWeight: FontWeight.w600),
                  ),
                  const SizedBox(height: 6),
                  const Text(
                    '如果從瀏覽器下載了 MementoMori 的 .xapk 或其它安裝包，直接把檔案路徑（或 https:// 直鏈）貼在下方，點擊一鍵自動拆包裝進模擬器。',
                    style: TextStyle(fontSize: 12, color: Colors.black54),
                  ),
                  const SizedBox(height: 10),
                  Row(
                    children: [
                      Expanded(
                        flex: 3,
                        child: TextField(
                          controller: _localPkgCtrl,
                          onChanged: (_) => setState(() {}),
                          decoration: const InputDecoration(
                            labelText: '本地檔案路徑 (.apk / .xapk / .apks) 或 https:// 連結',
                            hintText:
                                r'C:\Users\你的用戶名\Downloads\MementoMori.xapk',
                            isDense: true,
                            border: OutlineInputBorder(),
                          ),
                        ),
                      ),
                      const SizedBox(width: 10),
                      Expanded(
                        flex: 1,
                        child: TextField(
                          controller: _autoLaunchPkgCtrl,
                          decoration: const InputDecoration(
                            labelText: '裝完自動啟動包名（可空）',
                            hintText: 'jp.boi.mementomori.android',
                            isDense: true,
                            border: OutlineInputBorder(),
                          ),
                        ),
                      ),
                      const SizedBox(width: 10),
                      FilledButton.icon(
                        onPressed: (!d.connected ||
                                d.toolkitBusy ||
                                _localPkgCtrl.text.trim().isEmpty)
                            ? null
                            : () => d.installToolkitPackage(
                                  _localPkgCtrl.text,
                                  deviceUri: activeDevice,
                                  proxyUrl: _downloadProxyCtrl.text,
                                  autoLaunchPackage: _autoLaunchPkgCtrl.text,
                                ),
                        icon: const Icon(Icons.install_mobile, size: 18),
                        label: const Text('開始安裝'),
                      ),
                    ],
                  ),
                  if (d.lastToolkitInstall != null) ...[
                    const SizedBox(height: 10),
                    Container(
                      width: double.infinity,
                      padding: const EdgeInsets.all(10),
                      decoration: BoxDecoration(
                        color: Colors.green.shade50,
                        borderRadius: BorderRadius.circular(6),
                      ),
                      child: Text(
                        '上次結果：${d.lastToolkitInstall!.message} (${d.lastToolkitInstall!.elapsedMs}ms)'
                        '${d.lastToolkitInstall!.sha256 != null ? "\nSHA-256: ${d.lastToolkitInstall!.sha256}" : ""}',
                        style: const TextStyle(fontSize: 12),
                      ),
                    ),
                  ],
                ],
              ),
            ),
          ),
        ],
      ),
    ),
        ),
      ],
    );
  }

  Widget _buildProgressCard(
    BuildContext context,
    DaemonService d,
    ToolkitProgressModel prog,
  ) {
    final pct = (prog.overallProgress * 100).clamp(0, 100).round();
    final Color accentColor = prog.isFailed
        ? Colors.red.shade700
        : prog.isDone
            ? Colors.green.shade700
            : Theme.of(context).colorScheme.primary;
    final Color bgTint = prog.isFailed
        ? Colors.red.shade50
        : prog.isDone
            ? Colors.green.shade50
            : Colors.indigo.shade50;

    String? transferLabel;
    if (prog.bytesDownloaded != null) {
      final dlMb = prog.bytesDownloaded! / (1024.0 * 1024.0);
      if (prog.bytesTotal != null && prog.bytesTotal! > 0) {
        final totalMb = prog.bytesTotal! / (1024.0 * 1024.0);
        final dlPct =
            ((prog.bytesDownloaded! * 100.0) / prog.bytesTotal!).clamp(0, 100);
        transferLabel =
            '${dlMb.toStringAsFixed(1)} / ${totalMb.toStringAsFixed(1)} MB (${dlPct.toStringAsFixed(0)}%)';
      } else {
        transferLabel = '已下載 ${dlMb.toStringAsFixed(1)} MB';
      }
    }

    return Card(
      elevation: 2,
      color: bgTint,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(10),
        side: BorderSide(color: accentColor.withValues(alpha: 0.35)),
      ),
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                if (prog.isRunning)
                  SizedBox(
                    width: 18,
                    height: 18,
                    child: CircularProgressIndicator(
                      strokeWidth: 2.2,
                      color: accentColor,
                    ),
                  )
                else
                  Icon(
                    prog.isDone ? Icons.check_circle : Icons.error,
                    size: 20,
                    color: accentColor,
                  ),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    '${prog.taskLabel}  ·  ${prog.stageTitle}',
                    style: TextStyle(
                      fontWeight: FontWeight.w600,
                      fontSize: 13.5,
                      color: accentColor,
                    ),
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                if (transferLabel != null) ...[
                  Container(
                    padding:
                        const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
                    decoration: BoxDecoration(
                      color: Colors.white.withValues(alpha: 0.8),
                      borderRadius: BorderRadius.circular(10),
                    ),
                    child: Text(
                      transferLabel,
                      style: const TextStyle(
                        fontSize: 11.5,
                        fontWeight: FontWeight.w500,
                      ),
                    ),
                  ),
                  const SizedBox(width: 8),
                ],
                Text(
                  '$pct%',
                  style: TextStyle(
                    fontWeight: FontWeight.bold,
                    fontSize: 13,
                    color: accentColor,
                  ),
                ),
                if (!prog.isRunning) ...[
                  const SizedBox(width: 6),
                  IconButton(
                    icon: const Icon(Icons.close, size: 16),
                    tooltip: '收起進度條',
                    visualDensity: VisualDensity.compact,
                    onPressed: d.clearToolkitProgress,
                  ),
                ],
              ],
            ),
            const SizedBox(height: 8),
            ClipRRect(
              borderRadius: BorderRadius.circular(4),
              child: LinearProgressIndicator(
                value: prog.overallProgress.clamp(0.0, 1.0),
                minHeight: 7,
                backgroundColor: Colors.white.withValues(alpha: 0.8),
                valueColor: AlwaysStoppedAnimation<Color>(accentColor),
              ),
            ),
            if (prog.steps.isNotEmpty) ...[
              const SizedBox(height: 8),
              Wrap(
                spacing: 6,
                runSpacing: 4,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  for (int i = 0; i < prog.steps.length; i++) ...[
                    _stepChip(i + 1, prog.steps[i], accentColor),
                    if (i < prog.steps.length - 1)
                      Icon(
                        Icons.chevron_right,
                        size: 14,
                        color: Colors.black38,
                      ),
                  ],
                ],
              ),
            ],
            const SizedBox(height: 8),
            Container(
              width: double.infinity,
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 7),
              decoration: BoxDecoration(
                color: Colors.white.withValues(alpha: 0.85),
                borderRadius: BorderRadius.circular(6),
              ),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Icon(
                    prog.isFailed
                        ? Icons.warning_amber_rounded
                        : prog.isDone
                            ? Icons.tips_and_updates_outlined
                            : Icons.info_outline,
                    size: 16,
                    color: accentColor,
                  ),
                  const SizedBox(width: 6),
                  Expanded(
                    child: Text(
                      prog.detail,
                      style: const TextStyle(fontSize: 12, height: 1.35),
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _stepChip(int numIdx, ToolkitStageStepModel step, Color accent) {
    final isDone = step.state == 'done';
    final isActive = step.state == 'active';
    final isFailed = step.state == 'failed';

    final Color bg = isFailed
        ? Colors.red.shade100
        : isDone
            ? Colors.green.shade100
            : isActive
                ? accent
                : Colors.white.withValues(alpha: 0.7);
    final Color fg = isFailed
        ? Colors.red.shade900
        : isDone
            ? Colors.green.shade900
            : isActive
                ? Colors.white
                : Colors.black54;

    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(12),
        border: Border.all(
          color: isActive
              ? accent
              : isDone
                  ? Colors.green.shade300
                  : isFailed
                      ? Colors.red.shade300
                      : Colors.black12,
        ),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (isDone)
            Icon(Icons.check, size: 12, color: fg)
          else if (isFailed)
            Icon(Icons.close, size: 12, color: fg)
          else
            Text(
              '$numIdx',
              style: TextStyle(
                fontSize: 10.5,
                fontWeight: FontWeight.bold,
                color: fg,
              ),
            ),
          const SizedBox(width: 4),
          Text(
            step.label,
            style: TextStyle(
              fontSize: 11,
              fontWeight: isActive ? FontWeight.w600 : FontWeight.w500,
              color: fg,
            ),
          ),
        ],
      ),
    );
  }

  Widget _statusPill(String label, bool ok) {
    return Chip(
      avatar: Icon(
        ok ? Icons.check_circle : Icons.error_outline,
        size: 16,
        color: ok ? Colors.green.shade700 : Colors.orange.shade800,
      ),
      backgroundColor: ok ? Colors.green.shade50 : Colors.orange.shade50,
      label: Text(
        '$label：${ok ? "已安裝" : "未安裝"}',
        style: const TextStyle(fontSize: 12),
      ),
    );
  }
}
