import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:flutter/foundation.dart';
import '../models/ephemeris_models.dart';

/// Live RPC bridge connecting the Flutter Desktop console to local `ephemerisd`
/// over OS-scoped Named Pipe / Unix Domain Socket via `ephemeris-cli stdio-bridge`
/// (zero open TCP ports, zero firewall prompts, auto-spawns `ephemerisd` on demand).
class DaemonService extends ChangeNotifier {
  static const String defaultAccountId = 'acc-main';
  static const String defaultGameId = 'game-fgo-cn';

  bool connected = false;
  bool connecting = false;
  bool busy = false;
  bool devUnsignedPluginLoaded = false;
  bool panicActive = false;

  String daemonVersion = '-';
  int daemonPid = 0;
  int daemonUptimeMs = 0;
  String? packVersion;
  int totalCatalogCount = 0;
  int ownedUniqueCount = 0;
  int totalInventoryScanned = 0;
  int totalSecondArchiveScanned = 0;
  String statusMessage = '正在连接本地 ephemerisd 守护进程...';
  String? lastError;

  List<DeviceModel> devices = [];
  String? selectedDeviceUri;
  List<SessionModel> sessions = [];
  InspectSummaryModel? lastInspect;
  List<AssetGalleryItem> gallery = [];
  List<PendingHighTierActionModel> pendingActions = [];
  List<AuditLogModel> auditLogs = [];
  List<CronScheduleModel> cronSchedules = [];

  Process? _bridgeProcess;
  StreamSubscription<String>? _stdoutSub;
  final Map<int, Completer<dynamic>> _pending = {};
  int _nextRpcId = 1;
  Timer? _pollTimer;
  String? _lastTempPreviewFile;

  DaemonService() {
    unawaited(connectAndSync());
  }

  String _siblingBinaryPath(String baseName) {
    final exeDir = File(Platform.resolvedExecutable).parent;
    final name = Platform.isWindows ? '$baseName.exe' : baseName;
    final direct = File('${exeDir.path}${Platform.pathSeparator}$name');
    if (direct.existsSync()) {
      return direct.path;
    }
    return name;
  }

  /// Connects to an existing `ephemerisd`, auto-spawning one in detached background mode if absent.
  Future<void> connectAndSync() async {
    if (connecting) return;
    connecting = true;
    lastError = null;
    statusMessage = '正在连接本地 ephemerisd 守护进程...';
    notifyListeners();

    try {
      var ok = await _openBridgeAndPing();
      if (!ok) {
        statusMessage = '未检测到后台守护进程，正在自动拉起 ephemerisd...';
        notifyListeners();
        await _spawnDaemonDetached();
        for (var i = 0; i < 12 && !ok; i++) {
          await Future<void>.delayed(const Duration(milliseconds: 250));
          ok = await _openBridgeAndPing();
        }
      }

      if (ok) {
        connected = true;
        statusMessage = '已连接 ephemerisd v$daemonVersion (PID $daemonPid)';
        _startPollTimer();
        await refreshAll();
      } else {
        connected = false;
        lastError = '无法连接 ephemerisd，请确认 ephemerisd.exe 与 ephemeris-cli.exe 位于同目录。';
        statusMessage = '未连接守护进程（点击右上角重连）';
      }
    } catch (e) {
      connected = false;
      lastError = '连接守护进程失败：$e';
      statusMessage = '连接失败';
    } finally {
      connecting = false;
      notifyListeners();
    }
  }

  Future<void> _spawnDaemonDetached() async {
    final daemonExe = _siblingBinaryPath('ephemerisd');
    await Process.start(
      daemonExe,
      const ['--managed', '--dev-mode'],
      mode: ProcessStartMode.detached,
    );
  }

  Future<bool> _openBridgeAndPing() async {
    await _closeBridge();
    final cliExe = _siblingBinaryPath('ephemeris-cli');
    try {
      final proc = await Process.start(cliExe, const ['stdio-bridge']);
      _bridgeProcess = proc;
      _stdoutSub = proc.stdout
          .transform(utf8.decoder)
          .transform(const LineSplitter())
          .listen(
            _handleBridgeLine,
            onDone: _handleBridgeClosed,
            onError: (_) => _handleBridgeClosed(),
          );
      unawaited(proc.stderr.drain<void>());

      final ping = await _call(
        'daemon.ping',
        const {},
        timeout: const Duration(seconds: 3),
      ) as Map<String, dynamic>;
      daemonVersion = (ping['version'] as String?) ?? '1.0.0';
      daemonPid = (ping['pid'] as num?)?.toInt() ?? 0;
      daemonUptimeMs = (ping['uptime_ms'] as num?)?.toInt() ?? 0;
      devUnsignedPluginLoaded = (ping['dev_mode'] as bool?) ?? false;
      return true;
    } catch (_) {
      await _closeBridge();
      return false;
    }
  }

  void _handleBridgeLine(String line) {
    final trimmed = line.trim();
    if (trimmed.isEmpty) return;
    try {
      final decoded = jsonDecode(trimmed);
      if (decoded is! Map<String, dynamic>) return;

      if (decoded.containsKey('id') && decoded['id'] != null) {
        final id = (decoded['id'] as num?)?.toInt();
        final completer = id != null ? _pending.remove(id) : null;
        if (completer != null && !completer.isCompleted) {
          if (decoded['error'] != null) {
            final err = decoded['error'] as Map<String, dynamic>;
            completer.completeError(
              Exception('RPC(${err['code']}): ${err['message']}'),
            );
          } else {
            completer.complete(decoded['result']);
          }
        }
        return;
      }

      final method = decoded['method'] as String?;
      final params = decoded['params'];
      if (method == 'event.session_state_changed' && params is Map<String, dynamic>) {
        final updated = SessionModel.fromJson(params);
        final idx = sessions.indexWhere((s) => s.sessionId == updated.sessionId);
        if (idx >= 0) {
          sessions[idx] = updated;
        } else {
          sessions.add(updated);
        }
        if (updated.progressPct >= 100) {
          unawaited(refreshGalleryAndAudit());
        }
        notifyListeners();
      } else if (method == 'event.panic_stop') {
        panicActive = true;
        statusMessage = '已收到全局急停广播！所有活跃会话已冻结。';
        unawaited(refreshSessions());
        notifyListeners();
      }
    } catch (_) {
      // Ignore malformed wire lines
    }
  }

  void _handleBridgeClosed() {
    for (final c in _pending.values) {
      if (!c.isCompleted) {
        c.completeError(Exception('ephemerisd IPC 连接已断开'));
      }
    }
    _pending.clear();
    if (connected) {
      connected = false;
      statusMessage = '与 ephemerisd 断开连接（点击重连恢复）';
      notifyListeners();
    }
  }

  Future<void> _closeBridge() async {
    await _stdoutSub?.cancel();
    _stdoutSub = null;
    _bridgeProcess?.kill();
    _bridgeProcess = null;
    for (final c in _pending.values) {
      if (!c.isCompleted) {
        c.completeError(Exception('IPC bridge closed'));
      }
    }
    _pending.clear();
  }

  void _startPollTimer() {
    _pollTimer?.cancel();
    _pollTimer = Timer.periodic(const Duration(seconds: 5), (_) {
      if (connected && !busy) {
        unawaited(_heartbeat());
      }
    });
  }

  Future<void> _heartbeat() async {
    try {
      final ping = await _call('daemon.ping', const {}) as Map<String, dynamic>;
      daemonUptimeMs = (ping['uptime_ms'] as num?)?.toInt() ?? daemonUptimeMs;
      await refreshSessions();
    } catch (_) {
      // Handled by bridge close callback
    }
  }

  Future<dynamic> _call(
    String method,
    Map<String, dynamic> params, {
    Duration timeout = const Duration(seconds: 15),
  }) async {
    final proc = _bridgeProcess;
    if (proc == null) {
      throw Exception('未连接到 ephemerisd');
    }
    final id = _nextRpcId++;
    final completer = Completer<dynamic>();
    _pending[id] = completer;

    final payload = jsonEncode({
      'jsonrpc': '2.0',
      'id': id,
      'method': method,
      'params': params,
    });
    proc.stdin.writeln(payload);
    await proc.stdin.flush();

    return completer.future.timeout(timeout, onTimeout: () {
      _pending.remove(id);
      throw TimeoutException('RPC $method 超时');
    });
  }

  /// Refreshes devices, sessions, gallery, pending actions, audit logs, and Cron schedules.
  Future<void> refreshAll() async {
    if (!connected) return;
    await Future.wait([
      discoverDevices(),
      refreshSessions(),
      refreshGalleryAndAudit(),
      refreshPendingActions(),
      refreshCronSchedules(),
    ]);
  }

  Future<void> discoverDevices() async {
    if (!connected) return;
    try {
      final raw = await _call('device.discover', const {}) as List<dynamic>;
      devices = raw
          .whereType<Map<String, dynamic>>()
          .map(DeviceModel.fromJson)
          .toList();
      if (selectedDeviceUri == null ||
          !devices.any((d) => d.deviceUri == selectedDeviceUri)) {
        final running = devices.where((d) => d.isRunning).toList();
        selectedDeviceUri = running.isNotEmpty
            ? running.first.deviceUri
            : (devices.isNotEmpty ? devices.first.deviceUri : null);
      }
      notifyListeners();
    } catch (e) {
      lastError = '设备枚举失败：$e';
      notifyListeners();
    }
  }

  void selectDevice(String uri) {
    selectedDeviceUri = uri;
    notifyListeners();
  }

  Future<void> refreshSessions() async {
    if (!connected) return;
    try {
      final raw = await _call('session.list', const {}) as List<dynamic>;
      sessions = raw
          .whereType<Map<String, dynamic>>()
          .map(SessionModel.fromJson)
          .toList();
      notifyListeners();
    } catch (_) {}
  }

  Future<void> refreshGalleryAndAudit() async {
    if (!connected) return;
    try {
      final gal = await _call('ledger.gallery', const {
        'account_profile_id': defaultAccountId,
        'game_id': defaultGameId,
        'owned_only': false,
      }) as Map<String, dynamic>;
      packVersion = gal['pack_version'] as String?;
      totalCatalogCount = (gal['total_catalog'] as num?)?.toInt() ?? 0;
      ownedUniqueCount = (gal['owned_unique'] as num?)?.toInt() ?? 0;
      totalInventoryScanned = (gal['total_inventory_scanned'] as num?)?.toInt() ?? 0;
      totalSecondArchiveScanned =
          (gal['total_second_archive_scanned'] as num?)?.toInt() ?? 0;
      final itemsRaw = gal['items'] as List<dynamic>? ?? const [];
      gallery = itemsRaw
          .whereType<Map<String, dynamic>>()
          .map(AssetGalleryItem.fromJson)
          .toList();
    } catch (_) {}

    try {
      final logsRaw = await _call('ledger.list_audit_logs', const {
        'account_profile_id': defaultAccountId,
        'limit': 120,
      }) as List<dynamic>;
      auditLogs = logsRaw
          .whereType<Map<String, dynamic>>()
          .map(AuditLogModel.fromJson)
          .toList();
    } catch (_) {}
    notifyListeners();
  }

  Future<void> refreshPendingActions() async {
    if (!connected) return;
    try {
      final raw = await _call('ledger.list_pending_actions', const {
        'account_profile_id': defaultAccountId,
      }) as List<dynamic>;
      pendingActions = raw
          .whereType<Map<String, dynamic>>()
          .map(PendingHighTierActionModel.fromJson)
          .toList();
      notifyListeners();
    } catch (_) {}
  }

  Future<void> refreshCronSchedules() async {
    if (!connected) return;
    try {
      final raw = await _call('cron.list_all', const {}) as List<dynamic>;
      cronSchedules = raw
          .whereType<Map<String, dynamic>>()
          .map(CronScheduleModel.fromJson)
          .toList();
      notifyListeners();
    } catch (_) {}
  }

  /// Captures a live frame from `deviceUri`, runs `core-vision` grid segmentation + `.ephpack`
  /// matching, and updates the Dashboard's live image canvas & interactive ROI boxes.
  Future<void> inspectLiveDevice(String deviceUri) async {
    if (!connected) return;
    busy = true;
    lastError = null;
    statusMessage = '正在对 $deviceUri 执行实机截屏与网格识别...';
    notifyListeners();

    try {
      final ts = DateTime.now().millisecondsSinceEpoch;
      final previewPath =
          '${Directory.systemTemp.path}${Platform.pathSeparator}ephemeris_preview_$ts.png';
      final rawPath =
          '${Directory.systemTemp.path}${Platform.pathSeparator}ephemeris_raw_$ts.png';

      // Capture clean normalized 1920x1080 raw frame for crisp UI display (CustomPaint draws ROI)
      await _call(
        'device.capture',
        {
          'device_uri': deviceUri,
          'output_path': rawPath,
          'normalize_1080p': true,
        },
        timeout: const Duration(seconds: 25),
      );

      final res = await _call(
        'vision.inspect',
        {
          'image_path': rawPath,
          'overlay_output_path': previewPath,
        },
        timeout: const Duration(seconds: 25),
      ) as Map<String, dynamic>;

      final cellsRaw = res['cells'] as List<dynamic>? ?? const [];
      final boxes = <RoiBoxModel>[];
      for (final c in cellsRaw.whereType<Map<String, dynamic>>()) {
        final isUnknown = (c['is_unknown'] as bool?) ?? true;
        final isLocked = (c['is_locked'] as bool?) ?? false;
        final conf = (c['confidence'] as num?)?.toDouble() ?? 0.0;
        final margin = (c['margin'] as num?)?.toDouble() ?? 0.0;
        final assetId = (c['asset_id'] as String?) ?? '__unknown__';
        final name = (c['display_name'] as String?) ?? assetId;
        final colorArgb = isUnknown
            ? 0xFFEF4444
            : (isLocked ? 0xFFF59E0B : 0xFF22C55E);
        boxes.add(
          RoiBoxModel(
            x: (c['bounds_x'] as num?)?.toDouble() ?? 0.0,
            y: (c['bounds_y'] as num?)?.toDouble() ?? 0.0,
            width: (c['bounds_width'] as num?)?.toDouble() ?? 0.0,
            height: (c['bounds_height'] as num?)?.toDouble() ?? 0.0,
            assetId: assetId,
            label: isUnknown
                ? '__unknown__ FAIL-CLOSED'
                : '$name ${(conf * 100).toStringAsFixed(1)}%${isLocked ? ' 🔒' : ''}',
            colorArgb: colorArgb,
            confidence: conf,
            margin: margin,
            isLocked: isLocked,
            isUnknown: isUnknown,
          ),
        );
      }

      // Clean up older temporary preview PNG
      final oldFile = _lastTempPreviewFile;
      if (oldFile != null && oldFile != rawPath) {
        try {
          File(oldFile).deleteSync();
        } catch (_) {}
      }
      _lastTempPreviewFile = rawPath;

      lastInspect = InspectSummaryModel(
        source: deviceUri,
        transport: (res['transport'] as String?) ?? 'live',
        width: (res['width'] as num?)?.toInt() ?? 1920,
        height: (res['height'] as num?)?.toInt() ?? 1080,
        layout: (res['layout'] as String?) ?? '16:9',
        captureMs: (res['capture_ms'] as num?)?.toInt() ?? 0,
        visionMs: (res['vision_ms'] as num?)?.toInt() ?? 0,
        cols: (res['cols'] as num?)?.toInt() ?? 0,
        rows: (res['rows'] as num?)?.toInt() ?? 0,
        matchedCount: (res['matched_count'] as num?)?.toInt() ?? 0,
        unknownCount: (res['unknown_count'] as num?)?.toInt() ?? 0,
        lockedCount: (res['locked_count'] as num?)?.toInt() ?? 0,
        packLoaded: res['pack_loaded'] as String?,
        previewImagePath: rawPath,
        boxes: boxes,
      );
      statusMessage =
          '实机识别完成：命中 ${lastInspect!.matchedCount} / 未知 ${lastInspect!.unknownCount} / 锁定 ${lastInspect!.lockedCount}（耗时 ${lastInspect!.visionMs}ms）';
    } catch (e) {
      lastError = '实机识别失败：$e';
      statusMessage = '实机识别失败';
    } finally {
      busy = false;
      notifyListeners();
    }
  }

  /// Starts a read-only Box inventory scan session (`scroll = false` single page, `scroll = true` auto-scroll).
  Future<void> startInventoryScanSession(
    String deviceUri, {
    required bool scroll,
    String containerId = 'inventory',
    String assetCategory = 'servant',
    int maxPages = 40,
  }) async {
    if (!connected) return;
    lastError = null;
    panicActive = false;
    statusMessage = scroll
        ? '已启动自动翻页全仓盘点（只读安全模式，$deviceUri）...'
        : '已启动单页 Dry-Run 盘点（$deviceUri）...';
    notifyListeners();

    try {
      await _call('session.start', {
        'account_profile_id': defaultAccountId,
        'game_id': defaultGameId,
        'device_uri': deviceUri,
        'is_write_session': false,
        'task_chain': [
          {
            'plugin_id': 'fgo-inventory-scanner',
            'dry_run': !scroll,
            'config_override': {
              'scroll': scroll,
              'container_id': containerId,
              'asset_category': assetCategory,
              'max_pages': maxPages,
            },
          },
        ],
      });
      await refreshSessions();
    } catch (e) {
      lastError = '启动盘点会话失败：$e';
      statusMessage = '启动会话失败';
      notifyListeners();
    }
  }

  Future<void> stopSession(String sessionId) async {
    if (!connected) return;
    try {
      await _call('session.stop', {'session_id': sessionId});
      statusMessage = '已停止会话 $sessionId';
      await refreshSessions();
    } catch (e) {
      lastError = '停止会话失败：$e';
      notifyListeners();
    }
  }

  /// Sends `session.panic_stop_all` (wired to both UI red button and global F12 shortcut).
  Future<void> triggerGlobalPanicStop(String reason) async {
    panicActive = true;
    statusMessage = '正在广播全局急停 ($reason)...';
    notifyListeners();
    if (!connected) return;
    try {
      final res = await _call('session.panic_stop_all', {'reason': reason})
          as Map<String, dynamic>;
      final stopped = (res['stopped_sessions'] as List<dynamic>? ?? const []).length;
      statusMessage = '全局急停已生效（$reason），立即中止 $stopped 个会话并撤销未用配额。';
      await refreshSessions();
      await refreshGalleryAndAudit();
    } catch (e) {
      lastError = '急停广播失败：$e';
      notifyListeners();
    }
  }

  /// Exports latest scanned inventory to JSON + UTF-8 BOM CSV in `<data_dir>/exports/`.
  Future<String?> exportInventory() async {
    if (!connected) return null;
    try {
      final res = await _call('inventory.export', const {
        'account_profile_id': defaultAccountId,
        'game_id': defaultGameId,
      }) as Map<String, dynamic>;
      final total = (res['total_records'] as num?)?.toInt() ?? 0;
      final csv = res['output_csv_path'] as String?;
      final jsonPath = res['output_json_path'] as String?;
      statusMessage = '已导出 $total 条资产记录 -> ${csv ?? jsonPath ?? 'exports/'}';
      notifyListeners();
      return csv ?? jsonPath;
    } catch (e) {
      lastError = '导出失败：$e';
      notifyListeners();
      return null;
    }
  }

  // ---- Wireless ADB helpers for GUI ----

  Future<List<AdbMdnsServiceModel>> scanWirelessAdbMdns() async {
    if (!connected) return const [];
    final raw = await _call('device.adb_mdns', const {}) as List<dynamic>;
    return raw
        .whereType<Map<String, dynamic>>()
        .map(AdbMdnsServiceModel.fromJson)
        .toList();
  }

  Future<String> pairWirelessAdb(String address, String code) async {
    final res = await _call('device.adb_pair', {
      'address': address.trim(),
      'code': code.trim(),
    }) as Map<String, dynamic>;
    await discoverDevices();
    return (res['message'] as String?) ?? '配对完成';
  }

  Future<String> connectWirelessAdb(String address) async {
    final res = await _call('device.adb_connect', {
      'address': address.trim(),
    }) as Map<String, dynamic>;
    await discoverDevices();
    return (res['message'] as String?) ?? '连接完成';
  }

  Future<String> enableAdbTcpip() async {
    final res = await _call('device.adb_tcpip', const {'port': 5555})
        as Map<String, dynamic>;
    await discoverDevices();
    return (res['message'] as String?) ?? '已切换至 Wi-Fi TCP/IP 模式';
  }

  // ---- Tier-2 Review, Retention & Cron ----

  Future<void> approvePendingAction(String actionId) async {
    if (!connected) return;
    try {
      await _call('ledger.approve_action', {'action_id': actionId});
      statusMessage = '已二次确认高阶待办 $actionId 并签发 15 分钟 Quota Token';
      await refreshPendingActions();
      await refreshGalleryAndAudit();
    } catch (e) {
      lastError = '审批失败：$e';
      notifyListeners();
    }
  }

  Future<void> rejectPendingAction(String actionId) async {
    if (!connected) return;
    try {
      await _call('ledger.reject_action', {'action_id': actionId});
      statusMessage = '已拒绝待办 $actionId';
      await refreshPendingActions();
    } catch (e) {
      lastError = '拒绝操作失败：$e';
      notifyListeners();
    }
  }

  Future<void> toggleFiveStarCeWhitelist(String assetId, bool allowed) async {
    final idx = gallery.indexWhere((g) => g.assetId == assetId);
    if (idx >= 0) {
      gallery[idx].whitelistedForHighStarBurn = allowed;
      notifyListeners();
    }
    if (!connected) return;
    try {
      await _call('ledger.update_retention', {
        'account_profile_id': defaultAccountId,
        'game_id': defaultGameId,
        'asset_id': assetId,
        'whitelisted_for_high_star_burn': allowed,
      });
      statusMessage = allowed
          ? '已将 $assetId 加入 5★ 礼装溢出白名单（持久化至 SQLite）'
          : '已恢复 $assetId 为默认只读保护';
      notifyListeners();
    } catch (e) {
      lastError = '保存白名单失败：$e';
      notifyListeners();
    }
  }

  Future<void> upsertCronSchedule(CronScheduleModel schedule) async {
    if (!connected) return;
    try {
      await _call('cron.upsert', schedule.toJson());
      statusMessage = '已保存定时巡检计划 ${schedule.scheduleId}';
      await refreshCronSchedules();
    } catch (e) {
      lastError = '保存定时计划失败：$e';
      notifyListeners();
    }
  }

  /// Detaches GUI while leaving `ephemerisd` running in background (`preview.unsubscribe_all`).
  Future<void> detachGuiKeepDaemonRunning() async {
    try {
      if (connected) {
        await _call('preview.unsubscribe_all', const {});
      }
    } catch (_) {}
    _pollTimer?.cancel();
    await _closeBridge();
    connected = false;
    notifyListeners();
  }

  @override
  void dispose() {
    _pollTimer?.cancel();
    unawaited(_closeBridge());
    super.dispose();
  }
}
