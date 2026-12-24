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
  final TextEditingController _localSingboxCtrl = TextEditingController();
  String _proxyMode = 'adb_reverse';
  String _hostProcessProto = 'auto';
  String _vpnAppScope = 'mm_and_gms';
  bool _vpnAppAutoConnect = true;
  String _rootTproxyScope = 'mm_and_gms';
  String _rootTproxyProto = 'auto';
  bool _rootTproxyHijackDns = true;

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
    _localSingboxCtrl.dispose();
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
                            Chip(
                              avatar: Icon(
                                env.rootAvailable
                                    ? Icons.admin_panel_settings
                                    : Icons.lock_outline,
                                size: 16,
                                color: env.rootAvailable
                                    ? Colors.teal.shade700
                                    : Colors.black45,
                              ),
                              backgroundColor: env.rootAvailable
                                  ? Colors.teal.shade50
                                  : Colors.grey.shade100,
                              label: Text(
                                'Root：${env.rootAvailable ? "已開啟" : "未開啟"}${env.rootTproxyActive ? " · 透明代理運行中" : ""}',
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

          // Non-TUN Alternative One-Click Proxy Solutions (3 Options)
          _buildNonTunAlternativesCard(
            context,
            d,
            activeDevice,
            env,
            installedPkgMap,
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

  Widget _buildNonTunAlternativesCard(
    BuildContext context,
    DaemonService d,
    String activeDevice,
    ToolkitEnvStatusModel? env,
    Map<String, ToolkitAppStatusModel> installedPkgMap,
  ) {
    final socksDroidInstalled =
        installedPkgMap['net.typeblog.socks']?.installed == true;
    final superProxyInstalled =
        installedPkgMap['com.scheler.superproxy']?.installed == true;
    final hostRes = d.lastHostProcessProxy;
    final vpnRes = d.lastVpnAppProxy;
    final rootRes = d.lastRootTproxy;
    final rootAvailable = env?.rootAvailable ?? rootRes?.rootAvailable ?? false;
    final rootActive = env?.rootTproxyActive ?? rootRes?.active ?? false;

    return Card(
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text(
              '免宿主機 TUN · 三種替代一鍵代理方案（解決 Windows 全局 TUN 斷流 / 網路不穩）',
              style: TextStyle(fontWeight: FontWeight.w600, fontSize: 14.5),
            ),
            const SizedBox(height: 4),
            const Text(
              '宿主機維持普通「系統代理」（不開全局 TUN 虛擬網卡），以下三種方式皆可讓 MuMu 內的 MementoMori（Unity/gRPC 原生連線）穩定走代理，請依習慣任選嘗試：',
              style: TextStyle(fontSize: 12, color: Colors.black54),
            ),
            const SizedBox(height: 12),
            Wrap(
              spacing: 12,
              runSpacing: 12,
              children: [
                // Solution 1: Host Process-Level Proxy (Proxifier / Netch)
                SizedBox(
                  width: 370,
                  child: Container(
                    padding: const EdgeInsets.all(12),
                    decoration: BoxDecoration(
                      color: Colors.indigo.shade50.withValues(alpha: 0.45),
                      borderRadius: BorderRadius.circular(10),
                      border: Border.all(color: Colors.indigo.shade200),
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            Icon(Icons.desktop_windows_outlined,
                                size: 18, color: Colors.indigo.shade700),
                            const SizedBox(width: 6),
                            const Expanded(
                              child: Text(
                                '方案一：宿主機進程代理（Proxifier / Netch）',
                                style: TextStyle(
                                    fontWeight: FontWeight.w600, fontSize: 13),
                              ),
                            ),
                          ],
                        ),
                        const SizedBox(height: 6),
                        const Text(
                          '最推薦 · 對模擬器零侵入。不建立全局 TUN，僅劫持 MuMu/雷電進程走本機代理，其餘 Windows 軟體全部直連。',
                          style: TextStyle(fontSize: 11.5, color: Colors.black87),
                        ),
                        const SizedBox(height: 8),
                        Wrap(
                          spacing: 6,
                          runSpacing: 6,
                          children: [
                            ChoiceChip(
                              label: const Text('協議自動',
                                  style: TextStyle(fontSize: 11)),
                              selected: _hostProcessProto == 'auto',
                              onSelected: (v) {
                                if (v) setState(() => _hostProcessProto = 'auto');
                              },
                            ),
                            ChoiceChip(
                              label: const Text('SOCKS5',
                                  style: TextStyle(fontSize: 11)),
                              selected: _hostProcessProto == 'socks5',
                              onSelected: (v) {
                                if (v) {
                                  setState(() => _hostProcessProto = 'socks5');
                                }
                              },
                            ),
                            ChoiceChip(
                              label: const Text('HTTP',
                                  style: TextStyle(fontSize: 11)),
                              selected: _hostProcessProto == 'http',
                              onSelected: (v) {
                                if (v) setState(() => _hostProcessProto = 'http');
                              },
                            ),
                          ],
                        ),
                        const SizedBox(height: 8),
                        Wrap(
                          spacing: 8,
                          runSpacing: 8,
                          children: [
                            FilledButton.icon(
                              onPressed: (!d.connected || d.toolkitBusy)
                                  ? null
                                  : () => d.setupHostProcessProxy(
                                        tool: 'proxifier',
                                        proxyHostPort: _emuProxyCtrl.text,
                                        proxyProtocol: _hostProcessProto,
                                      ),
                              icon: const Icon(Icons.tune, size: 16),
                              label: const Text('生成 Proxifier (.ppx)'),
                            ),
                            FilledButton.tonalIcon(
                              onPressed: (!d.connected || d.toolkitBusy)
                                  ? null
                                  : () => d.setupHostProcessProxy(
                                        tool: 'netch',
                                        proxyHostPort: _emuProxyCtrl.text,
                                        proxyProtocol: _hostProcessProto,
                                      ),
                              icon: const Icon(Icons.rule, size: 16),
                              label: const Text('生成 Netch 規則'),
                            ),
                          ],
                        ),
                        if (hostRes != null) ...[
                          const SizedBox(height: 8),
                          Container(
                            width: double.infinity,
                            padding: const EdgeInsets.all(8),
                            decoration: BoxDecoration(
                              color: Colors.white,
                              borderRadius: BorderRadius.circular(6),
                              border: Border.all(color: Colors.indigo.shade100),
                            ),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(
                                  hostRes.message,
                                  style: const TextStyle(fontSize: 11.5),
                                ),
                                const SizedBox(height: 4),
                                Wrap(
                                  spacing: 6,
                                  children: [
                                    TextButton.icon(
                                      style: TextButton.styleFrom(
                                        visualDensity: VisualDensity.compact,
                                        padding: const EdgeInsets.symmetric(
                                            horizontal: 6),
                                      ),
                                      onPressed: () {
                                        Clipboard.setData(ClipboardData(
                                            text: hostRes.profilePath));
                                        ScaffoldMessenger.of(context)
                                            .showSnackBar(SnackBar(
                                          content: Text(
                                              '已複製設定檔路徑：${hostRes.profilePath}'),
                                        ));
                                      },
                                      icon: const Icon(Icons.copy, size: 13),
                                      label: const Text('複製配置路徑',
                                          style: TextStyle(fontSize: 11)),
                                    ),
                                    TextButton.icon(
                                      style: TextButton.styleFrom(
                                        visualDensity: VisualDensity.compact,
                                        padding: const EdgeInsets.symmetric(
                                            horizontal: 6),
                                      ),
                                      onPressed: () {
                                        Clipboard.setData(ClipboardData(
                                            text: hostRes.officialDownloadUrl));
                                        ScaffoldMessenger.of(context)
                                            .showSnackBar(SnackBar(
                                          content: Text(
                                              '已複製下載連結：${hostRes.officialDownloadUrl}'),
                                        ));
                                      },
                                      icon: const Icon(Icons.link, size: 13),
                                      label: const Text('複製官方下載頁',
                                          style: TextStyle(fontSize: 11)),
                                    ),
                                  ],
                                ),
                              ],
                            ),
                          ),
                        ],
                      ],
                    ),
                  ),
                ),

                // Solution 2: ADB Reverse + Lightweight In-Emulator Proxy App (No Root)
                SizedBox(
                  width: 370,
                  child: Container(
                    padding: const EdgeInsets.all(12),
                    decoration: BoxDecoration(
                      color: Colors.teal.shade50.withValues(alpha: 0.45),
                      borderRadius: BorderRadius.circular(10),
                      border: Border.all(color: Colors.teal.shade200),
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            Icon(Icons.phonelink_lock,
                                size: 18, color: Colors.teal.shade700),
                            const SizedBox(width: 6),
                            const Expanded(
                              child: Text(
                                '方案二：ADB 隧道 + 輕量代理 App（免 Root）',
                                style: TextStyle(
                                    fontWeight: FontWeight.w600, fontSize: 13),
                              ),
                            ),
                          ],
                        ),
                        const SizedBox(height: 6),
                        const Text(
                          '完全不改宿主機網路，免開 Allow LAN。自動建立 ADB 反向隧道、安裝 SocksDroid，並自動寫入 127.0.0.1:<端口> + DNS 8.8.8.8 + 分應用包名與開機自連（有 Root 秒寫配置，免 Root 自動填表），最後自動撥開 VPN 開關。',
                          style: TextStyle(fontSize: 11.5, color: Colors.black87),
                        ),
                        const SizedBox(height: 8),
                        Wrap(
                          spacing: 6,
                          runSpacing: 6,
                          crossAxisAlignment: WrapCrossAlignment.center,
                          children: [
                            Chip(
                              visualDensity: VisualDensity.compact,
                              backgroundColor:
                                  (socksDroidInstalled || superProxyInstalled)
                                      ? Colors.green.shade50
                                      : Colors.orange.shade50,
                              label: Text(
                                socksDroidInstalled
                                    ? 'SocksDroid：已安裝'
                                    : superProxyInstalled
                                        ? 'SuperProxy：已安裝'
                                        : 'SocksDroid：點擊自動安裝',
                                style: const TextStyle(fontSize: 11),
                              ),
                            ),
                            ChoiceChip(
                              label: const Text('僅 MM + Google',
                                  style: TextStyle(fontSize: 11)),
                              selected: _vpnAppScope == 'mm_and_gms',
                              onSelected: (v) {
                                if (v) {
                                  setState(() => _vpnAppScope = 'mm_and_gms');
                                }
                              },
                            ),
                            ChoiceChip(
                              label: const Text('繞過 FGO 國服',
                                  style: TextStyle(fontSize: 11)),
                              selected: _vpnAppScope == 'bypass_cn',
                              onSelected: (v) {
                                if (v) {
                                  setState(() => _vpnAppScope = 'bypass_cn');
                                }
                              },
                            ),
                            ChoiceChip(
                              label: const Text('全模擬器',
                                  style: TextStyle(fontSize: 11)),
                              selected: _vpnAppScope == 'all',
                              onSelected: (v) {
                                if (v) setState(() => _vpnAppScope = 'all');
                              },
                            ),
                            FilterChip(
                              label: const Text('自動開啟開關',
                                  style: TextStyle(fontSize: 11)),
                              selected: _vpnAppAutoConnect,
                              onSelected: (v) =>
                                  setState(() => _vpnAppAutoConnect = v),
                            ),
                          ],
                        ),
                        const SizedBox(height: 8),
                        Wrap(
                          spacing: 8,
                          runSpacing: 8,
                          children: [
                            FilledButton.icon(
                              onPressed: (!d.connected || d.toolkitBusy)
                                  ? null
                                  : () => d.setupVpnAppProxy(
                                        deviceUri: activeDevice,
                                        proxyHostPort: _emuProxyCtrl.text,
                                        downloadProxyUrl:
                                            _downloadProxyCtrl.text,
                                        autoInstall: true,
                                        scope: _vpnAppScope,
                                        autoConfigure: true,
                                        autoConnect: _vpnAppAutoConnect,
                                      ),
                              icon: const Icon(Icons.rocket_launch_outlined,
                                  size: 16),
                              label: Text(
                                (socksDroidInstalled || superProxyInstalled)
                                    ? '一鍵自動配置並開啟 VPN'
                                    : '一鍵安裝 + 自動配置並開啟',
                              ),
                            ),
                          ],
                        ),
                        if (vpnRes != null) ...[
                          const SizedBox(height: 8),
                          Container(
                            width: double.infinity,
                            padding: const EdgeInsets.all(8),
                            decoration: BoxDecoration(
                              color: Colors.white,
                              borderRadius: BorderRadius.circular(6),
                              border: Border.all(color: Colors.teal.shade100),
                            ),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(
                                  vpnRes.message,
                                  style: const TextStyle(fontSize: 11.5),
                                ),
                                const SizedBox(height: 4),
                                TextButton.icon(
                                  style: TextButton.styleFrom(
                                    visualDensity: VisualDensity.compact,
                                    padding: const EdgeInsets.symmetric(
                                        horizontal: 6),
                                  ),
                                  onPressed: () {
                                    final addr =
                                        '${vpnRes.serverAddress}:${vpnRes.reversePort}';
                                    Clipboard.setData(
                                        ClipboardData(text: addr));
                                    ScaffoldMessenger.of(context).showSnackBar(
                                      SnackBar(
                                        content: Text('已複製隧道位址：$addr'),
                                      ),
                                    );
                                  },
                                  icon: const Icon(Icons.copy, size: 13),
                                  label: Text(
                                    '複製 ${vpnRes.serverAddress}:${vpnRes.reversePort}',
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

                // Solution 3: MuMu Root One-Click Transparent Proxy (sing-box + iptables)
                SizedBox(
                  width: 390,
                  child: Container(
                    padding: const EdgeInsets.all(12),
                    decoration: BoxDecoration(
                      color: Colors.deepPurple.shade50.withValues(alpha: 0.45),
                      borderRadius: BorderRadius.circular(10),
                      border: Border.all(color: Colors.deepPurple.shade200),
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            Icon(Icons.security_outlined,
                                size: 18, color: Colors.deepPurple.shade700),
                            const SizedBox(width: 6),
                            const Expanded(
                              child: Text(
                                '方案三：MuMu Root 一鍵透明代理（零 VPN 彈窗）',
                                style: TextStyle(
                                    fontWeight: FontWeight.w600, fontSize: 13),
                              ),
                            ),
                          ],
                        ),
                        const SizedBox(height: 6),
                        const Text(
                          '需先於 MuMu 12「設定 → 其他」開啟 Root。自動透過 ADB 反向隧道 + sing-box + 獨立 iptables 鏈透明轉發，免宿主機 TUN、無 VPN 彈窗，可一鍵徹底還原。',
                          style: TextStyle(fontSize: 11.5, color: Colors.black87),
                        ),
                        const SizedBox(height: 8),
                        Wrap(
                          spacing: 6,
                          runSpacing: 6,
                          crossAxisAlignment: WrapCrossAlignment.center,
                          children: [
                            Chip(
                              visualDensity: VisualDensity.compact,
                              backgroundColor: rootAvailable
                                  ? Colors.green.shade50
                                  : Colors.orange.shade50,
                              label: Text(
                                rootAvailable
                                    ? (rootActive ? '狀態：透明代理運行中' : 'Root 就緒 · 未啟用')
                                    : '未偵測到 Root（請先檢測環境）',
                                style: const TextStyle(fontSize: 11),
                              ),
                            ),
                            ChoiceChip(
                              label: const Text('僅 MM + Google',
                                  style: TextStyle(fontSize: 11)),
                              selected: _rootTproxyScope == 'mm_and_gms',
                              onSelected: (v) {
                                if (v) {
                                  setState(
                                      () => _rootTproxyScope = 'mm_and_gms');
                                }
                              },
                            ),
                            ChoiceChip(
                              label: const Text('全模擬器流量',
                                  style: TextStyle(fontSize: 11)),
                              selected: _rootTproxyScope == 'all',
                              onSelected: (v) {
                                if (v) setState(() => _rootTproxyScope = 'all');
                              },
                            ),
                            FilterChip(
                              label: const Text('DNS 防污染劫持',
                                  style: TextStyle(fontSize: 11)),
                              selected: _rootTproxyHijackDns,
                              onSelected: (v) =>
                                  setState(() => _rootTproxyHijackDns = v),
                            ),
                          ],
                        ),
                        const SizedBox(height: 6),
                        Wrap(
                          spacing: 6,
                          runSpacing: 6,
                          children: [
                            ChoiceChip(
                              label: const Text('上游自動',
                                  style: TextStyle(fontSize: 11)),
                              selected: _rootTproxyProto == 'auto',
                              onSelected: (v) {
                                if (v) setState(() => _rootTproxyProto = 'auto');
                              },
                            ),
                            ChoiceChip(
                              label: const Text('HTTP',
                                  style: TextStyle(fontSize: 11)),
                              selected: _rootTproxyProto == 'http',
                              onSelected: (v) {
                                if (v) setState(() => _rootTproxyProto = 'http');
                              },
                            ),
                            ChoiceChip(
                              label: const Text('SOCKS5',
                                  style: TextStyle(fontSize: 11)),
                              selected: _rootTproxyProto == 'socks',
                              onSelected: (v) {
                                if (v) {
                                  setState(() => _rootTproxyProto = 'socks');
                                }
                              },
                            ),
                          ],
                        ),
                        const SizedBox(height: 8),
                        TextField(
                          controller: _localSingboxCtrl,
                          style: const TextStyle(fontSize: 11.5),
                          decoration: const InputDecoration(
                            labelText: '本地 sing-box 核心路徑（留空則首次自動下載並快取）',
                            hintText: '可選：sing-box-android-amd64.tar.gz',
                            isDense: true,
                            border: OutlineInputBorder(),
                          ),
                        ),
                        const SizedBox(height: 8),
                        Wrap(
                          spacing: 8,
                          runSpacing: 8,
                          children: [
                            FilledButton.icon(
                              onPressed: (!d.connected || d.toolkitBusy)
                                  ? null
                                  : () => d.manageRootTproxy(
                                        action: 'enable',
                                        deviceUri: activeDevice,
                                        proxyHostPort: _emuProxyCtrl.text,
                                        proxyProtocol: _rootTproxyProto,
                                        scope: _rootTproxyScope,
                                        hijackDns: _rootTproxyHijackDns,
                                        downloadProxyUrl:
                                            _downloadProxyCtrl.text,
                                        localSingboxPath:
                                            _localSingboxCtrl.text,
                                      ),
                              icon: const Icon(Icons.bolt, size: 16),
                              label: const Text('一鍵啟用透明代理'),
                            ),
                            OutlinedButton.icon(
                              onPressed: (!d.connected || d.toolkitBusy)
                                  ? null
                                  : () => d.manageRootTproxy(
                                        action: 'disable',
                                        deviceUri: activeDevice,
                                      ),
                              icon: const Icon(Icons.power_settings_new,
                                  size: 16),
                              label: const Text('停用並還原'),
                            ),
                            TextButton(
                              onPressed: (!d.connected || d.toolkitBusy)
                                  ? null
                                  : () => d.manageRootTproxy(
                                        action: 'status',
                                        deviceUri: activeDevice,
                                      ),
                              child: const Text('檢查狀態'),
                            ),
                          ],
                        ),
                        if (env?.rootTproxyDetail != null || rootRes != null) ...[
                          const SizedBox(height: 8),
                          Container(
                            width: double.infinity,
                            padding: const EdgeInsets.all(8),
                            decoration: BoxDecoration(
                              color: Colors.white,
                              borderRadius: BorderRadius.circular(6),
                              border:
                                  Border.all(color: Colors.deepPurple.shade100),
                            ),
                            child: Text(
                              rootRes != null
                                  ? '${rootRes.message}${rootRes.matchedUids.isNotEmpty ? "\n已接管套件：${rootRes.matchedUids.join('、')}" : ""}'
                                  : env!.rootTproxyDetail!,
                              style: const TextStyle(fontSize: 11.5),
                            ),
                          ),
                        ],
                      ],
                    ),
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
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
