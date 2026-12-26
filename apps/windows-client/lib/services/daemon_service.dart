import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:flutter/foundation.dart';
import '../models/ephemeris_models.dart';

/// Live RPC bridge connecting the Flutter Desktop console to local `ephemerisd`
/// over OS-scoped Named Pipe / Unix Domain Socket via `ephemeris-cli stdio-bridge`
/// (zero open TCP ports, zero firewall prompts, auto-spawns `ephemerisd` on demand,
/// and provides full lifecycle management for `ephemerisd`, `stdio-bridge`, and `adb`).
class DaemonService extends ChangeNotifier {
  static const String defaultAccountId = 'acc-main';
  static const String defaultGameId = 'game-fgo-cn';

  /// Active selected account profile ID (`FEAT-CORE-03` multi-account isolation).
  String activeAccountId = defaultAccountId;
  List<AccountProfileModel> accountProfiles = [];
  NotifyConfigModel? notifyConfig;
  MaintenancePlanResultModel? lastMaintenancePlan;
  bool plannerBusy = false;
  List<InstalledPluginModel> installedPlugins = [];

  bool connected = false;
  bool connecting = false;
  bool busy = false;
  bool devUnsignedPluginLoaded = false;
  bool panicActive = false;

  String daemonVersion = '-';
  int daemonPid = 0;
  int daemonUptimeMs = 0;
  int connectedIpcClients = 0;
  int activeSessionsCount = 0;
  int activeWriteSessionsCount = 0;
  bool adbServerRunning = false;

  String? packVersion;
  int totalCatalogCount = 0;
  int offlineIconCount = 0;
  int ownedUniqueCount = 0;
  int totalInventoryScanned = 0;
  int totalSecondArchiveScanned = 0;
  String statusMessage = '正在连接本地 ephemerisd 守护进程...';
  String? lastError;

  List<DeviceModel> devices = [];
  String? selectedDeviceUri;
  List<SessionModel> sessions = [];
  List<ManagedProcessModel> managedProcesses = [];
  InspectSummaryModel? lastInspect;
  List<AssetGalleryItem> gallery = [];
  List<PendingHighTierActionModel> pendingActions = [];
  List<AuditLogModel> auditLogs = [];
  List<CronScheduleModel> cronSchedules = [];
  AiConfigModel? aiConfig;
  bool aiBusy = false;
  AiAnalyzeScreenResultModel? lastAiScreenResult;
  AiBoxAdvisorResultModel? lastAiBoxResult;
  List<RuntimeLogEntryModel> runtimeLogs = [];
  String? logDir;
  String? currentLogFile;
  int unreadErrorLogCount = 0;

  // FEAT-FGO-15 / FEAT-FGO-16 / FEAT-CORE-07 state
  DuplicateStatsReportModel? duplicateStats;
  AutoLockResultModel? lastAutoLockResult;
  bool autoLockBusy = false;
  String? scriptsDir;
  List<ScriptSummaryModel> taskScripts = [];
  List<ScriptElementAssetModel> scriptElements = [];
  List<ScriptRecentCaptureModel> scriptRecentCaptures = [];
  ScriptCaptureExtractResultModel? lastScriptCaptureExtract;
  ScriptValidateResultModel? lastScriptValidation;
  ScriptRunResultModel? lastScriptRunResult;
  bool scriptBusy = false;
  bool scriptCaptureBusy = false;

  bool autoRefreshPreview = true;
  int previewRefreshIntervalSec = 3;
  bool autoDetectCapacity = true;
  int fallbackCapacityLimit = 1000;
  int overflowAllowance = 100;
  int safetyMarginPages = 20;
  int maxPagesOverride = 0; // 0 = 自动根据实时容量计算
  bool _previewRefreshInFlight = false;
  Timer? _previewTimer;

  Process? _bridgeProcess;
  StreamSubscription<String>? _stdoutSub;
  final Map<int, Completer<dynamic>> _pending = {};
  int _nextRpcId = 1;
  Timer? _pollTimer;
  String? _lastTempPreviewFile;

  DaemonService() {
    unawaited(connectAndSync());
  }

  int? get bridgePid => _bridgeProcess?.pid;

  String _siblingBinaryPath(String baseName) {
    final exeDir = File(Platform.resolvedExecutable).parent;
    final name = Platform.isWindows ? '$baseName.exe' : baseName;
    final direct = File('${exeDir.path}${Platform.pathSeparator}$name');
    if (direct.existsSync()) {
      return direct.path;
    }
    return name;
  }

  String _bundledAdbPath() {
    final exeDir = File(Platform.resolvedExecutable).parent;
    final name = Platform.isWindows ? 'adb.exe' : 'adb';
    final sep = Platform.pathSeparator;
    final bundled = File('${exeDir.path}${sep}platform-tools$sep$name');
    if (bundled.existsSync()) return bundled.path;
    final direct = File('${exeDir.path}$sep$name');
    if (direct.existsSync()) return direct.path;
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
        _restartPreviewTimer();
        _syncMmAutoRefreshTimer();
      } else {
        connected = false;
        lastError = '无法连接 ephemerisd，请确认 ephemerisd.exe 与 ephemeris-cli.exe 位于同目录。';
        statusMessage = '未连接守护进程（可在「进程管理」或右上角启动/重连）';
        await refreshProcesses();
      }
    } catch (e) {
      connected = false;
      lastError = '连接守护进程失败：$e';
      statusMessage = '连接失败';
      await refreshProcesses();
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
        activeSessionsCount = sessions
            .where((s) => s.state == 'RUNNING' || s.state == 'PAUSED')
            .length;
        if (updated.state == 'COMPLETED') {
          statusMessage = '盘点任务已完成：${updated.currentStep}';
          unawaited(refreshGalleryAndAudit());
          unawaited(refreshProcesses());
        } else if (updated.state == 'FAILED') {
          lastError = '任务执行失败：${updated.currentStep}';
          statusMessage = '任务失败';
          unawaited(refreshProcesses());
        }
        notifyListeners();
      } else if (method == 'event.preview_updated' && params is Map<String, dynamic>) {
        unawaited(_applyPreviewPayload(params));
      } else if (method == 'event.harvest_frame' && params is Map<String, dynamic>) {
        unawaited(_applyHarvestFrame(params));
      } else if (method == 'event.log_entry' && params is Map<String, dynamic>) {
        final entry = RuntimeLogEntryModel.fromJson(params);
        if (runtimeLogs.isEmpty || runtimeLogs.last.id < entry.id) {
          runtimeLogs.add(entry);
          if (runtimeLogs.length > 2000) {
            runtimeLogs.removeRange(0, runtimeLogs.length - 2000);
          }
          if (entry.level == 'ERROR') {
            unreadErrorLogCount += 1;
          }
          notifyListeners();
        }
      } else if (method == 'event.toolkit_progress' &&
          params is Map<String, dynamic>) {
        toolkitProgress = ToolkitProgressModel.fromJson(params);
        statusMessage =
            '${toolkitProgress!.stageTitle} · ${toolkitProgress!.detail}';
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
    _bridgeProcess = null;
    if (connected) {
      connected = false;
      daemonPid = 0;
      statusMessage = '与 ephemerisd 断开连接（可在「进程管理」重新启动）';
      unawaited(refreshProcesses());
      notifyListeners();
    }
  }

  Future<void> _closeBridge() async {
    await _stdoutSub?.cancel();
    _stdoutSub = null;
    final proc = _bridgeProcess;
    _bridgeProcess = null;
    if (proc != null) {
      try {
        await proc.stdin.close();
      } catch (_) {}
      proc.kill();
    }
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
      if (connected && !busy && !toolkitBusy) {
        unawaited(_heartbeat());
      }
    });
  }

  Future<void> _heartbeat() async {
    try {
      final ping = await _call('daemon.ping', const {}) as Map<String, dynamic>;
      daemonUptimeMs = (ping['uptime_ms'] as num?)?.toInt() ?? daemonUptimeMs;
      await refreshSessions();
      await refreshProcesses();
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

  /// Refreshes devices, sessions, processes, gallery, pending actions, audit logs, and Cron schedules.
  Future<void> refreshAll() async {
    if (!connected) {
      await refreshProcesses();
      return;
    }
    await Future.wait([
      discoverDevices(),
      refreshSessions(),
      refreshProcesses(),
      refreshGalleryAndAudit(),
      refreshPendingActions(),
      refreshCronSchedules(),
      refreshAiConfig(),
      refreshRuntimeLogs(),
      refreshDuplicateStats(),
      refreshScripts(),
      refreshScriptElements(),
      refreshAccounts(),
      refreshNotifyConfig(),
      refreshInstalledPlugins(),
    ]);
  }

  // ============================================================================
  // Process Lifecycle & Management (GUI + stdio-bridge + ephemerisd + adb)
  // ============================================================================

  /// Refreshes the complete live list of related processes, working both when `ephemerisd`
  /// is running and when it is stopped.
  Future<void> refreshProcesses() async {
    final list = <ManagedProcessModel>[
      ManagedProcessModel(
        id: 'ephemeris-client',
        name: 'Ephemeris 桌面客户端 (GUI)',
        kind: 'client',
        pid: pid,
        status: 'RUNNING',
        executablePath: Platform.resolvedExecutable,
        detail: '当前图形控制台进程（支持关闭时选择后台驻留或一并终止关联进程）',
      ),
      ManagedProcessModel(
        id: 'ephemeris-bridge',
        name: 'IPC 桥接子进程 (ephemeris-cli stdio-bridge)',
        kind: 'bridge',
        pid: _bridgeProcess?.pid,
        status: _bridgeProcess != null ? 'RUNNING' : 'STOPPED',
        executablePath: _siblingBinaryPath('ephemeris-cli'),
        detail: _bridgeProcess != null
            ? '已连接本地 Named Pipe / UDS（无开放端口，随 GUI 退出自动回收）'
            : '未运行（连接守护进程时自动启动）',
        canStart: _bridgeProcess == null && connected,
        canStop: _bridgeProcess != null,
        canRestart: connected,
      ),
    ];

    int? activeDaemonPid;
    if (connected) {
      try {
        final raw = await _call('process.list', const {}) as Map<String, dynamic>;
        activeDaemonPid = (raw['daemon_pid'] as num?)?.toInt();
        daemonPid = activeDaemonPid ?? daemonPid;
        activeSessionsCount = (raw['active_sessions'] as num?)?.toInt() ?? 0;
        activeWriteSessionsCount = (raw['active_write_sessions'] as num?)?.toInt() ?? 0;
        connectedIpcClients = (raw['connected_ipc_clients'] as num?)?.toInt() ?? 0;

        final remoteProcs = (raw['processes'] as List<dynamic>? ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(ManagedProcessModel.fromJson)
            .toList();
        for (final p in remoteProcs) {
          if (p.id == 'adb-server') {
            adbServerRunning = p.status == 'RUNNING';
          }
          list.add(p);
        }
      } catch (_) {
        // Fall through to local offline probe below
      }
    }

    if (!list.any((p) => p.id == 'ephemerisd')) {
      activeSessionsCount = 0;
      activeWriteSessionsCount = 0;
      connectedIpcClients = 0;
      list.add(
        ManagedProcessModel(
          id: 'ephemerisd',
          name: 'ephemerisd 后台守护进程',
          kind: 'daemon',
          pid: null,
          status: 'STOPPED',
          executablePath: _siblingBinaryPath('ephemerisd'),
          detail: '未运行（点击「启动」拉起后台引擎与 SQLite 账本）',
          canStart: true,
          canStop: false,
          canRestart: false,
        ),
      );
    }

    if (!list.any((p) => p.id == 'adb-server')) {
      final adbUp = await _probeAdbPort5037();
      adbServerRunning = adbUp;
      final adbPath = _bundledAdbPath();
      list.add(
        ManagedProcessModel(
          id: 'adb-server',
          name: 'Android 调试桥服务 (adb)',
          kind: 'adb_server',
          pid: null,
          status: adbUp ? 'RUNNING' : 'STOPPED',
          executablePath: adbPath,
          detail: adbUp
              ? '监听 127.0.0.1:5037 · $adbPath'
              : '未启动（仅在连接手机或 ADB 模拟器时按需启用）',
          canStart: !adbUp,
          canStop: adbUp,
          canRestart: true,
        ),
      );
    }

    // Detect any extra/orphan ephemerisd.exe instances on Windows so users can clean them up in-app
    final osDaemonPids = await _findOsDaemonPids();
    for (final orphanPid in osDaemonPids) {
      if (activeDaemonPid != null && orphanPid == activeDaemonPid) continue;
      list.add(
        ManagedProcessModel(
          id: 'ephemerisd-orphan-$orphanPid',
          name: '残留 ephemerisd 进程 (PID $orphanPid)',
          kind: 'orphan',
          pid: orphanPid,
          status: 'RUNNING',
          detail: '检测到未受当前 GUI 管理的旧版或重复守护进程，可直接在此终止',
          canStop: true,
        ),
      );
    }

    managedProcesses = list;
    notifyListeners();
  }

  Future<bool> _probeAdbPort5037() async {
    try {
      final sock = await Socket.connect(
        '127.0.0.1',
        5037,
        timeout: const Duration(milliseconds: 180),
      );
      sock.destroy();
      return true;
    } catch (_) {
      return false;
    }
  }

  Future<List<int>> _findOsDaemonPids() async {
    if (!Platform.isWindows) return const [];
    try {
      final res = await Process.run(
        'tasklist',
        const ['/FI', 'IMAGENAME eq ephemerisd.exe', '/FO', 'CSV', '/NH'],
      );
      if (res.exitCode != 0) return const [];
      final out = res.stdout.toString();
      final pids = <int>[];
      for (final line in const LineSplitter().convert(out)) {
        final trimmed = line.trim();
        if (!trimmed.startsWith('"ephemerisd.exe"')) continue;
        final parts = trimmed.split('","');
        if (parts.length >= 2) {
          final parsed = int.tryParse(parts[1].replaceAll('"', '').trim());
          if (parsed != null && parsed > 0) {
            pids.add(parsed);
          }
        }
      }
      return pids;
    } catch (_) {
      return const [];
    }
  }

  Future<void> startDaemon() async {
    await connectAndSync();
  }

  Future<void> stopDaemon({bool force = true}) async {
    busy = true;
    lastError = null;
    statusMessage = '正在停止后台守护进程 ephemerisd...';
    notifyListeners();

    final knownPid = daemonPid;
    try {
      if (connected) {
        await _call('daemon.shutdown', {'force': force});
      }
    } catch (e) {
      lastError = '优雅关闭守护进程返回提示：$e';
    } finally {
      _pollTimer?.cancel();
      await _closeBridge();
      connected = false;
      daemonPid = 0;
      sessions = [];
      await Future<void>.delayed(const Duration(milliseconds: 350));
      if (knownPid > 0) {
        final stillAlive = (await _findOsDaemonPids()).contains(knownPid);
        if (stillAlive) {
          await killProcessByPid(knownPid, label: 'ephemerisd', refreshAfter: false);
        }
      }
      statusMessage = '已停止 ephemerisd 后台守护进程';
      busy = false;
      await refreshProcesses();
      notifyListeners();
    }
  }

  Future<void> restartDaemon() async {
    await stopDaemon(force: true);
    await Future<void>.delayed(const Duration(milliseconds: 250));
    await connectAndSync();
  }

  Future<void> restartBridge() async {
    if (!connected) {
      await connectAndSync();
      return;
    }
    statusMessage = '正在重建 IPC 桥接子进程...';
    notifyListeners();
    final ok = await _openBridgeAndPing();
    if (ok) {
      connected = true;
      statusMessage = 'IPC 桥接子进程已重建 (PID ${_bridgeProcess?.pid ?? '-'})';
      await refreshProcesses();
    } else {
      connected = false;
      statusMessage = '重建 IPC 桥接失败，请检查 ephemerisd 是否在线';
      await refreshProcesses();
    }
    notifyListeners();
  }

  Future<void> startAdbServer() async {
    busy = true;
    lastError = null;
    statusMessage = '正在启动 ADB 调试桥服务...';
    notifyListeners();
    try {
      if (connected) {
        final res = await _call('process.adb_start', const {}) as Map<String, dynamic>;
        statusMessage = (res['message'] as String?) ?? 'ADB 服务已启动';
      } else {
        final res = await Process.run(_bundledAdbPath(), const ['start-server']);
        if (res.exitCode != 0) {
          throw Exception(res.stderr.toString().trim());
        }
        statusMessage = 'ADB 服务已启动';
      }
    } catch (e) {
      lastError = '启动 ADB 服务失败：$e';
      statusMessage = '启动 ADB 服务失败';
    } finally {
      busy = false;
      await refreshProcesses();
      if (connected) await discoverDevices();
      notifyListeners();
    }
  }

  Future<void> stopAdbServer() async {
    busy = true;
    lastError = null;
    statusMessage = '正在停止 ADB 调试桥服务 (adb kill-server)...';
    notifyListeners();
    try {
      if (connected) {
        final res = await _call('process.adb_kill', const {}) as Map<String, dynamic>;
        statusMessage = (res['message'] as String?) ?? 'ADB 服务已停止';
      } else {
        await Process.run(_bundledAdbPath(), const ['kill-server']);
        statusMessage = 'ADB 服务已停止';
      }
    } catch (e) {
      lastError = '停止 ADB 服务失败：$e';
      statusMessage = '停止 ADB 服务失败';
    } finally {
      busy = false;
      await refreshProcesses();
      notifyListeners();
    }
  }

  Future<void> restartAdbServer() async {
    busy = true;
    lastError = null;
    statusMessage = '正在重启 ADB 调试桥服务...';
    notifyListeners();
    try {
      if (connected) {
        final res = await _call('process.adb_restart', const {}) as Map<String, dynamic>;
        statusMessage = (res['message'] as String?) ?? 'ADB 服务已重启';
      } else {
        await Process.run(_bundledAdbPath(), const ['kill-server']);
        await Process.run(_bundledAdbPath(), const ['start-server']);
        statusMessage = 'ADB 服务已重启';
      }
    } catch (e) {
      lastError = '重启 ADB 服务失败：$e';
      statusMessage = '重启 ADB 服务失败';
    } finally {
      busy = false;
      await refreshProcesses();
      if (connected) await discoverDevices();
      notifyListeners();
    }
  }

  Future<void> killProcessByPid(
    int targetPid, {
    String label = '进程',
    bool refreshAfter = true,
  }) async {
    try {
      if (Platform.isWindows) {
        await Process.run('taskkill', ['/PID', '$targetPid', '/F']);
      } else {
        Process.killPid(targetPid, ProcessSignal.sigterm);
      }
      statusMessage = '已终止 $label (PID $targetPid)';
    } catch (e) {
      lastError = '终止 $label (PID $targetPid) 失败：$e';
    }
    if (refreshAfter) {
      await Future<void>.delayed(const Duration(milliseconds: 200));
      await refreshProcesses();
    }
  }

  /// Stops selected background processes cleanly (used both by Process Manager and Exit Confirmation).
  Future<void> stopSelectedProcesses({
    required bool stopDaemon,
    required bool stopAdb,
    bool stopOrphans = true,
    bool force = true,
    String reason = 'user_requested_stop',
  }) async {
    busy = true;
    lastError = null;
    statusMessage = '正在终止所选关联进程...';
    notifyListeners();

    final knownDaemonPid = daemonPid;
    try {
      if (connected && (stopDaemon || stopAdb)) {
        try {
          await _call('process.stop_all', {
            'stop_daemon': stopDaemon,
            'stop_adb': stopAdb,
            'force': force,
            'reason': reason,
          });
        } catch (_) {
          // Fallback handled below
          if (stopAdb) {
            try {
              await Process.run(_bundledAdbPath(), const ['kill-server']);
            } catch (_) {}
          }
        }
      } else if (!connected && stopAdb) {
        try {
          await Process.run(_bundledAdbPath(), const ['kill-server']);
        } catch (_) {}
      }

      if (stopDaemon) {
        _pollTimer?.cancel();
        await _closeBridge();
        connected = false;
        daemonPid = 0;
        sessions = [];
        await Future<void>.delayed(const Duration(milliseconds: 350));
        if (knownDaemonPid > 0 && (await _findOsDaemonPids()).contains(knownDaemonPid)) {
          await killProcessByPid(knownDaemonPid, label: 'ephemerisd', refreshAfter: false);
        }
      }

      if (stopOrphans) {
        final leftovers = await _findOsDaemonPids();
        for (final opid in leftovers) {
          if (!stopDaemon && opid == knownDaemonPid) continue;
          await killProcessByPid(opid, label: '残留 ephemerisd', refreshAfter: false);
        }
      }

      statusMessage = '已终止所选关联进程';
    } finally {
      busy = false;
      await refreshProcesses();
      notifyListeners();
    }
  }

  // ============================================================================
  // Device Discovery, Live Inspect, Inventory Scan & Sessions
  // ============================================================================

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
      activeSessionsCount = sessions
          .where((s) => s.state == 'RUNNING' || s.state == 'PAUSED')
          .length;
      notifyListeners();
    } catch (_) {}
  }

  Future<void> pauseSession(String sessionId) async {
    if (!connected) return;
    try {
      await _call('session.pause', {'session_id': sessionId});
      statusMessage = '已暂停会话 $sessionId';
      await refreshSessions();
    } catch (e) {
      lastError = '暂停会话失败：$e';
      notifyListeners();
    }
  }

  Future<void> resumeSession(String sessionId) async {
    if (!connected) return;
    try {
      await _call('session.resume', {'session_id': sessionId});
      statusMessage = '已恢复会话 $sessionId';
      await refreshSessions();
    } catch (e) {
      lastError = '恢复会话失败：$e';
      notifyListeners();
    }
  }

  Future<void> refreshGalleryAndAudit() async {
    if (!connected) return;
    try {
      final gal = await _call('ledger.gallery', {
        'account_profile_id': activeAccountId,
        'game_id': defaultGameId,
        'owned_only': false,
      }) as Map<String, dynamic>;
      packVersion = gal['pack_version'] as String?;
      totalCatalogCount = (gal['total_catalog'] as num?)?.toInt() ?? 0;
      offlineIconCount = (gal['offline_icon_count'] as num?)?.toInt() ?? 0;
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
      final logsRaw = await _call('ledger.list_audit_logs', {
        'account_profile_id': activeAccountId,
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
      final raw = await _call('ledger.list_pending_actions', {
        'account_profile_id': activeAccountId,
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

  Future<void> scrollDeviceToTop(String deviceUri) async {
    if (!connected) return;
    busy = true;
    lastError = null;
    statusMessage = '正在将 $deviceUri 列表滚动条重置到顶部...';
    notifyListeners();
    try {
      final res = await _call(
        'device.scroll_to_top',
        {'device_uri': deviceUri},
        timeout: const Duration(seconds: 20),
      ) as Map<String, dynamic>;
      final alreadyTop = (res['already_at_top'] as bool?) ?? false;
      final actions = (res['actions_performed'] as num?)?.toInt() ?? 0;
      statusMessage = alreadyTop
          ? '滚动条已在顶部，无需复位'
          : '已将滚动条重置回顶部（执行 $actions 次复位操作）';
      await inspectLiveDevice(deviceUri, silent: true);
    } catch (e) {
      lastError = '滚动回顶失败：$e';
      statusMessage = '滚动回顶失败';
    } finally {
      busy = false;
      notifyListeners();
    }
  }

  void updateScanCapacityConfig({
    required bool autoDetect,
    required int fallbackCapacity,
    required int overflow,
    required int safetyMargin,
    required int maxPagesManual,
  }) {
    autoDetectCapacity = autoDetect;
    fallbackCapacityLimit = fallbackCapacity.clamp(100, 50000);
    overflowAllowance = overflow.clamp(0, 5000);
    safetyMarginPages = safetyMargin.clamp(5, 200);
    maxPagesOverride = maxPagesManual.clamp(0, 2000);
    statusMessage = autoDetectCapacity
        ? '已更新容量策略：优先自动识别游戏内实时容量，兜底上限 $fallbackCapacityLimit (+$overflowAllowance)'
        : '已更新容量策略：兜底上限 $fallbackCapacityLimit (+$overflowAllowance)，手动上限 ${maxPagesOverride == 0 ? "自动" : "$maxPagesOverride 页"}';
    notifyListeners();
  }

  void setAutoRefreshPreview(bool enabled, {int? intervalSec}) {
    autoRefreshPreview = enabled;
    if (intervalSec != null && intervalSec > 0) {
      previewRefreshIntervalSec = intervalSec;
    }
    _restartPreviewTimer();
    notifyListeners();
  }

  void _restartPreviewTimer() {
    _previewTimer?.cancel();
    _previewTimer = null;
    if (!autoRefreshPreview || !connected) return;
    _previewTimer = Timer.periodic(
      Duration(seconds: previewRefreshIntervalSec.clamp(1, 30)),
      (_) {
        if (!connected || busy || _previewRefreshInFlight || activeSessionsCount > 0) {
          return;
        }
        final uri = selectedDeviceUri;
        if (uri == null) return;
        final isRunning = devices.any((d) => d.deviceUri == uri && d.isRunning);
        if (!isRunning) return;
        unawaited(inspectLiveDevice(uri, silent: true));
      },
    );
  }

  Future<void> _applyPreviewPayload(Map<String, dynamic> res) async {
    final path = res['overlay_output_path'] as String?;
    Uint8List? bytes;
    if (path != null && path.isNotEmpty) {
      try {
        final f = File(path);
        if (await f.exists()) {
          bytes = await f.readAsBytes();
        }
      } catch (_) {}
    }
    lastInspect = _parseInspectSummary(
      res,
      sourceOverride: (res['source'] as String?) ?? selectedDeviceUri ?? '',
      previewPath: path,
      previewBytes: bytes,
    );
    notifyListeners();
  }

  InspectSummaryModel _parseInspectSummary(
    Map<String, dynamic> res, {
    required String sourceOverride,
    String? previewPath,
    Uint8List? previewBytes,
  }) {
    final cellsRaw = res['cells'] as List<dynamic>? ?? const [];
    final boxes = <RoiBoxModel>[];
    for (final c in cellsRaw.whereType<Map<String, dynamic>>()) {
      final isUnknown = (c['is_unknown'] as bool?) ?? true;
      final isLocked = (c['is_locked'] as bool?) ?? false;
      final isSelected = (c['is_selected'] as bool?) ?? false;
      final category = c['asset_category'] as String?;
      final isUiAnchor = category == 'ui_anchor';
      final conf = (c['confidence'] as num?)?.toDouble() ?? 0.0;
      final margin = (c['margin'] as num?)?.toDouble() ?? 0.0;
      final assetId = (c['asset_id'] as String?) ?? '__unknown__';
      final name = (c['display_name'] as String?) ?? assetId;
      final colorArgb = isUiAnchor
          ? (isSelected ? 0xFF10B981 : 0xFF06B6D4)
          : (isUnknown ? 0xFFEF4444 : (isLocked ? 0xFFF59E0B : 0xFF22C55E));
      boxes.add(
        RoiBoxModel(
          x: (c['bounds_x'] as num?)?.toDouble() ?? 0.0,
          y: (c['bounds_y'] as num?)?.toDouble() ?? 0.0,
          width: (c['bounds_width'] as num?)?.toDouble() ?? 0.0,
          height: (c['bounds_height'] as num?)?.toDouble() ?? 0.0,
          assetId: assetId,
          label: isUiAnchor
              ? name
              : (isUnknown
                  ? '__unknown__ FAIL-CLOSED'
                  : '$name ${(conf * 100).toStringAsFixed(1)}%${isLocked ? ' 🔒' : ''}'),
          colorArgb: colorArgb,
          confidence: conf,
          margin: margin,
          isLocked: isLocked,
          isUnknown: isUnknown,
          iconPath: c['icon_path'] as String?,
          faceUrl: c['face_url'] as String?,
        ),
      );
    }
    return InspectSummaryModel(
      source: sourceOverride,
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
      screenState: res['screen_state'] as String?,
      headerCurrentCount: (res['header_current_count'] as num?)?.toInt(),
      headerCapacityLimit: (res['header_capacity_limit'] as num?)?.toInt(),
      packLoaded: res['pack_loaded'] as String?,
      previewImagePath: previewPath,
      previewImageBytes: previewBytes,
      capturedAt: DateTime.now(),
      boxes: boxes,
    );
  }

  /// Captures a live frame from `deviceUri`, runs `core-vision` grid segmentation + `.ephpack`
  /// matching, and updates the Dashboard's live image canvas & interactive ROI boxes.
  Future<void> inspectLiveDevice(String deviceUri, {bool silent = false}) async {
    if (!connected) return;
    if (_previewRefreshInFlight) return;
    _previewRefreshInFlight = true;
    if (!silent) {
      busy = true;
      lastError = null;
      statusMessage = '正在对 $deviceUri 执行实机截屏与网格识别...';
      notifyListeners();
    }

    try {
      final ts = DateTime.now().millisecondsSinceEpoch;
      final rawPath =
          '${Directory.systemTemp.path}${Platform.pathSeparator}ephemeris_raw_$ts.png';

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
        },
        timeout: const Duration(seconds: 25),
      ) as Map<String, dynamic>;

      Uint8List? bytes;
      try {
        bytes = await File(rawPath).readAsBytes();
      } catch (_) {}

      final oldFile = _lastTempPreviewFile;
      if (oldFile != null && oldFile != rawPath) {
        try {
          File(oldFile).deleteSync();
        } catch (_) {}
      }
      _lastTempPreviewFile = rawPath;

      lastInspect = _parseInspectSummary(
        res,
        sourceOverride: deviceUri,
        previewPath: rawPath,
        previewBytes: bytes,
      );
      if (!silent) {
        statusMessage =
            '实机识别完成：命中 ${lastInspect!.matchedCount} / 未知 ${lastInspect!.unknownCount} / 锁定 ${lastInspect!.lockedCount}（耗时 ${lastInspect!.visionMs}ms）';
      }
    } catch (e) {
      if (!silent) {
        lastError = '实机识别失败：$e';
        statusMessage = '实机识别失败';
      }
    } finally {
      _previewRefreshInFlight = false;
      if (!silent) {
        busy = false;
      }
      notifyListeners();
    }
  }

  /// Starts a read-only Box inventory scan session (`scroll = false` single page, `scroll = true` auto-scroll).
  Future<void> startInventoryScanSession(
    String deviceUri, {
    required bool scroll,
    String containerId = 'inventory',
    String assetCategory = 'servant',
    bool skipMaterials = true,
    bool autoNavigate = true,
    bool applyInGameFilter = false,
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
        'account_profile_id': activeAccountId,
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
              'skip_materials': skipMaterials,
              'auto_navigate': autoNavigate,
              'apply_in_game_filter': applyInGameFilter,
              'auto_detect_capacity': autoDetectCapacity,
              'fallback_capacity_limit': fallbackCapacityLimit,
              'overflow_allowance': overflowAllowance,
              'safety_margin_pages': safetyMarginPages,
              'max_pages': maxPagesOverride,
            },
          },
        ],
      });
      await refreshSessions();
      await refreshProcesses();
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
      await refreshProcesses();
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
      await refreshProcesses();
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
      final res = await _call('inventory.export', {
        'account_profile_id': activeAccountId,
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
        'account_profile_id': activeAccountId,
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

  // ============================================================================
  // Optional Multimodal AI Assistant (Read-Only Advisory)
  // ============================================================================

  Future<void> refreshAiConfig() async {
    if (!connected) return;
    try {
      final raw = await _call('ai.get_config', const {}) as Map<String, dynamic>;
      aiConfig = AiConfigModel.fromJson(raw);
      notifyListeners();
    } catch (_) {}
  }

  Future<bool> saveAiConfig(AiConfigModel config) async {
    if (!connected) return false;
    aiBusy = true;
    lastError = null;
    statusMessage = '正在保存 AI 模型配置...';
    notifyListeners();
    try {
      final raw = await _call('ai.save_config', config.toJson()) as Map<String, dynamic>;
      aiConfig = AiConfigModel.fromJson(raw);
      statusMessage = '已保存 AI 配置：${aiConfig!.providerName} (${aiConfig!.model})';
      return true;
    } catch (e) {
      lastError = '保存 AI 配置失败：$e';
      return false;
    } finally {
      aiBusy = false;
      notifyListeners();
    }
  }

  Future<void> analyzeLiveScreenWithAi(String deviceUri, String prompt) async {
    if (!connected || aiBusy) return;
    aiBusy = true;
    lastError = null;
    statusMessage = '正在截取 $deviceUri 画面并调用多模态大模型分析...';
    notifyListeners();
    try {
      final raw = await _call(
        'ai.analyze_screen',
        {
          'device_uri': deviceUri,
          'prompt': prompt,
        },
        timeout: const Duration(seconds: 95),
      ) as Map<String, dynamic>;
      lastAiScreenResult = AiAnalyzeScreenResultModel.fromJson(raw);
      statusMessage =
          'AI 识屏完成（${lastAiScreenResult!.model} · ${lastAiScreenResult!.elapsedMs}ms · 建议坐标 ${lastAiScreenResult!.suggestedPoints.length} 个）';
    } catch (e) {
      lastError = 'AI 识屏分析失败：$e';
      statusMessage = 'AI 识屏分析失败';
    } finally {
      aiBusy = false;
      notifyListeners();
    }
  }

  Future<void> adviseBoxWithAi(String question) async {
    if (!connected || aiBusy) return;
    aiBusy = true;
    lastError = null;
    statusMessage = '正在汇总本地 SQLite 仓库快照并咨询大模型顾问...';
    notifyListeners();
    try {
      final raw = await _call(
        'ai.box_advisor',
        {
          'account_profile_id': activeAccountId,
          'question': question,
        },
        timeout: const Duration(seconds: 95),
      ) as Map<String, dynamic>;
      lastAiBoxResult = AiBoxAdvisorResultModel.fromJson(raw);
      statusMessage =
          'AI 仓库建议已生成（${lastAiBoxResult!.model} · ${lastAiBoxResult!.elapsedMs}ms）';
    } catch (e) {
      lastError = 'AI 仓库顾问调用失败：$e';
      statusMessage = 'AI 仓库顾问调用失败';
    } finally {
      aiBusy = false;
      notifyListeners();
    }
  }

  // ============================================================================
  // Live Runtime Logs (`logs.recent`, `logs.clear`, `logs.export`)
  // ============================================================================

  void clearUnreadErrorLogs() {
    if (unreadErrorLogCount != 0) {
      unreadErrorLogCount = 0;
      notifyListeners();
    }
  }

  Future<void> refreshRuntimeLogs({int limit = 1000}) async {
    if (!connected) return;
    try {
      final raw = await _call('logs.recent', {'limit': limit}) as Map<String, dynamic>;
      final list = (raw['entries'] as List<dynamic>? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(RuntimeLogEntryModel.fromJson)
          .toList();
      runtimeLogs = list;
      logDir = raw['log_dir'] as String?;
      currentLogFile = raw['current_log_file'] as String?;
      notifyListeners();
    } catch (_) {}
  }

  Future<void> clearRuntimeLogs() async {
    if (!connected) return;
    try {
      await _call('logs.clear', const {});
      unreadErrorLogCount = 0;
      await refreshRuntimeLogs();
      statusMessage = '已清空内存运行日志视图（磁盘每日日志保留）';
      notifyListeners();
    } catch (e) {
      lastError = '清空运行日志失败：$e';
      notifyListeners();
    }
  }

  Future<String?> exportRuntimeLogs({String? level, String? category}) async {
    if (!connected) return null;
    try {
      final raw = await _call('logs.export', {
        if (level != null && level != 'ALL') 'level': level,
        if (category != null && category != 'all') 'category': category,
      }) as Map<String, dynamic>;
      final path = raw['output_path'] as String?;
      final count = (raw['entry_count'] as num?)?.toInt() ?? 0;
      statusMessage = '已导出 $count 条运行日志 -> $path';
      notifyListeners();
      return path;
    } catch (e) {
      lastError = '导出运行日志失败：$e';
      notifyListeners();
      return null;
    }
  }

  Future<void> openLogDirectory() async {
    final dir = logDir;
    if (dir == null || dir.isEmpty) return;
    try {
      if (Platform.isWindows) {
        await Process.start('explorer.exe', [dir]);
      } else if (Platform.isMacOS) {
        await Process.start('open', [dir]);
      } else {
        await Process.start('xdg-open', [dir]);
      }
    } catch (e) {
      lastError = '打开日志目录失败：$e';
      notifyListeners();
    }
  }

  // ============================================================================
  // FEAT-FGO-15: Dual-Warehouse Duplicate Stats & Export
  // ============================================================================

  Future<DuplicateStatsReportModel?> refreshDuplicateStats({
    int servantKeep = 5,
    int ceKeep = 5,
    int ccKeep = 1,
    List<String> categories = const ['servant', 'craft_essence'],
  }) async {
    if (!connected) return null;
    try {
      final raw = await _call('ledger.duplicate_stats', {
        'account_profile_id': activeAccountId,
        'game_id': defaultGameId,
        'servant_keep_target': servantKeep,
        'ce_keep_target': ceKeep,
        'cc_keep_target': ccKeep,
        'categories': categories,
      }) as Map<String, dynamic>;
      duplicateStats = DuplicateStatsReportModel.fromJson(raw);
      notifyListeners();
      return duplicateStats;
    } catch (e) {
      lastError = '获取重复统计失败：$e';
      notifyListeners();
      return null;
    }
  }

  Future<String?> exportDuplicateStats({
    int servantKeep = 5,
    int ceKeep = 5,
    int ccKeep = 1,
    List<String> categories = const ['servant', 'craft_essence'],
  }) async {
    if (!connected) return null;
    try {
      final ts = DateTime.now().millisecondsSinceEpoch;
      final baseDir = logDir != null
          ? File(logDir!).parent.path
          : Directory.current.path;
      final sep = Platform.pathSeparator;
      final csvPath = '$baseDir${sep}exports${sep}duplicates_$ts.csv';
      final jsonPath = '$baseDir${sep}exports${sep}duplicates_$ts.json';
      final raw = await _call('ledger.duplicate_stats', {
        'account_profile_id': activeAccountId,
        'game_id': defaultGameId,
        'servant_keep_target': servantKeep,
        'ce_keep_target': ceKeep,
        'cc_keep_target': ccKeep,
        'categories': categories,
        'output_csv_path': csvPath,
        'output_json_path': jsonPath,
      }) as Map<String, dynamic>;
      duplicateStats = DuplicateStatsReportModel.fromJson(raw);
      statusMessage = '已导出重复统计 CSV/JSON -> $csvPath';
      notifyListeners();
      return csvPath;
    } catch (e) {
      lastError = '导出重复统计失败：$e';
      notifyListeners();
      return null;
    }
  }

  // ============================================================================
  // FEAT-FGO-16: Fail-Closed On-Demand Auto-Lock
  // ============================================================================

  Future<AutoLockResultModel?> runAutoLock({
    required String deviceUri,
    String containerId = 'inventory',
    String category = 'servant',
    bool dryRun = true,
    int servantKeep = 5,
    int ceKeep = 5,
    int maxLocks = 30,
    List<String> assetIdsFilter = const [],
  }) async {
    if (!connected || autoLockBusy) return null;
    autoLockBusy = true;
    lastError = null;
    statusMessage = dryRun
        ? '正在执行按需加锁 Dry-Run 演练（零写入触控）...'
        : '正在执行按需加锁实机写入（只加锁绝不解锁 · 0.995/0.015 护栏）...';
    notifyListeners();
    try {
      final raw = await _call(
        'inventory.auto_lock',
        {
          'account_profile_id': activeAccountId,
          'game_id': defaultGameId,
          'device_uri': deviceUri,
          'container_id': containerId,
          'asset_category': category,
          'servant_keep_target': servantKeep,
          'ce_keep_target': ceKeep,
          'dry_run': dryRun,
          'max_locks_per_run': maxLocks,
          'auto_navigate': true,
          'asset_ids_filter': assetIdsFilter,
        },
        timeout: const Duration(minutes: 5),
      ) as Map<String, dynamic>;
      lastAutoLockResult = AutoLockResultModel.fromJson(raw);
      final r = lastAutoLockResult!;
      statusMessage =
          '按需加锁(${r.dryRun ? "Dry-Run" : "实机"})完成：计划 ${r.plannedLockCount} · 执行 ${r.executedLockCount} · 跳过(已锁 ${r.skippedLockedCount}, 低置信 ${r.skippedLowConfidenceCount}, 无卡框 ${r.skippedNoCardFrameCount})';
      await refreshGalleryAndAudit();
      await refreshDuplicateStats(servantKeep: servantKeep, ceKeep: ceKeep);
      return r;
    } catch (e) {
      lastError = '按需加锁失败：$e';
      statusMessage = '按需加锁失败';
      return null;
    } finally {
      autoLockBusy = false;
      notifyListeners();
    }
  }

  // ============================================================================
  // Read-Only Return Shop Lock Audit (`inventory.lock_audit`)
  // ============================================================================

  InventoryLockAuditResultModel? lastLockAuditResult;
  bool lockAuditBusy = false;

  Future<InventoryLockAuditResultModel?> runInventoryLockAudit({
    required String deviceUri,
    required String assetCategory,
    String containerId = 'inventory',
    int maxSteps = 80,
  }) async {
    if (!connected || lockAuditBusy) return null;
    lockAuditBusy = true;
    lastError = null;
    final catLabel = assetCategory == 'servant'
        ? '从者'
        : (assetCategory == 'command_code' ? '指令纹章' : '概念礼装');
    statusMessage = '正在对「灵基变还 · $catLabel」执行只读锁定态比对（仅滚动不点卡）...';
    notifyListeners();
    try {
      final raw = await _call(
        'inventory.lock_audit',
        {
          'account_profile_id': activeAccountId,
          'game_id': defaultGameId,
          'device_uri': deviceUri,
          'container_id': containerId,
          'asset_category': assetCategory,
          'max_steps': maxSteps,
        },
        timeout: const Duration(minutes: 5),
      ) as Map<String, dynamic>;
      lastLockAuditResult = InventoryLockAuditResultModel.fromJson(raw);
      final r = lastLockAuditResult!;
      statusMessage = r.matches
          ? '锁定态比对通过（$catLabel）：变还页未锁 ${r.shopUnlockedTotal} = 账本未锁 ${r.ledgerUnlockedTotal}，零差异！'
          : '锁定态比对完成（$catLabel）：变还页未锁 ${r.shopUnlockedTotal} vs 账本未锁 ${r.ledgerUnlockedTotal}，差异项 ${r.items.length} 条';
      return r;
    } catch (e) {
      lastError = '锁定态比对失败：$e';
      statusMessage = '锁定态比对失败';
      return null;
    } finally {
      lockAuditBusy = false;
      notifyListeners();
    }
  }

  // ============================================================================
  // V2 FGO Extension Planners (`FEAT-V2-01/02`) & Portable Backup (`FEAT-V2-04`)
  // ============================================================================

  FgoV2PlanSummaryModel? lastV2PlanSummary;
  ConfigExportBundleModel? lastBundleExport;
  ConfigImportBundleModel? lastBundleImport;
  bool v2PlannerBusy = false;

  Future<FgoV2PlanSummaryModel?> runFgoV2Planner(String pluginId) async {
    if (!connected || v2PlannerBusy) return null;
    v2PlannerBusy = true;
    lastError = null;
    statusMessage = '正在执行 $pluginId Dry-Run 规划...';
    notifyListeners();
    try {
      Map<String, dynamic> raw;
      String title;
      String summary;
      if (pluginId == 'fgo-present-box') {
        raw = await _call('fgo.plan_present_box', {
          'account_profile_id': activeAccountId,
          'game_id': defaultGameId,
          'dry_run': true,
        }) as Map<String, dynamic>;
        title = '礼物箱条件领取 Dry-Run';
        summary =
            '计划领取 ${raw['planned_claim_count'] ?? 0} 条 · 跳过 ${raw['skipped_count'] ?? 0} 条 · 空位(从者 ${raw['free_servant_slots'] ?? 0} / 礼装 ${raw['free_ce_slots'] ?? 0})';
      } else if (pluginId == 'fgo-fp-gacha') {
        raw = await _call('fgo.plan_fp_gacha', {
          'account_profile_id': activeAccountId,
          'game_id': defaultGameId,
          'dry_run': true,
        }) as Map<String, dynamic>;
        title = '友情池连抽 + 满仓清理 Dry-Run';
        summary =
            '锁定 ${raw['banner_locked_to'] ?? 'friend_point_summon'} · 计划 ${raw['planned_ten_rolls'] ?? 0} 次 10 连 · 消耗 ${raw['total_fp_cost'] ?? 0} FP · 清理循环 ${raw['planned_cleanup_cycles'] ?? 0} 轮';
      } else if (pluginId == 'fgo-lottery-open') {
        raw = await _call('fgo.plan_lottery', {
          'account_profile_id': activeAccountId,
          'game_id': defaultGameId,
          'dry_run': true,
        }) as Map<String, dynamic>;
        title = '无限池自动抽箱 Dry-Run';
        summary =
            '第 ${raw['start_box'] ?? 1}~${raw['end_box'] ?? 1} 箱（共 ${raw['planned_boxes'] ?? 0} 箱 · 消耗 ${raw['total_currency_cost'] ?? 0} 代币 · 预估绿方 ${raw['estimated_mana_prisms'] ?? 0}）';
      } else {
        raw = await _call('fgo.plan_battle_loop', {
          'account_profile_id': activeAccountId,
          'game_id': defaultGameId,
          'current_ap': 140,
          'max_ap_pool': 140,
          'dry_run': true,
        }) as Map<String, dynamic>;
        title = '3T 周回战斗脚本 Dry-Run';
        summary =
            '「${raw['script_name'] ?? '标准模板'}」${raw['planned_runs'] ?? 0} 轮 · ${raw['wave_count'] ?? 0} Wave · 需 ${raw['total_ap_required'] ?? 0} AP · 预估苹果 ${raw['estimated_apples_needed'] ?? 0} 颗';
      }
      final notes = (raw['safety_notes'] as List<dynamic>? ?? const [])
          .map((e) => e.toString())
          .toList();
      lastV2PlanSummary = FgoV2PlanSummaryModel(
        pluginId: pluginId,
        title: title,
        dryRun: (raw['dry_run'] as bool?) ?? true,
        summary: summary,
        safetyNotes: notes,
        rawPlan: (raw['plan_json'] as Map<String, dynamic>?) ?? raw,
      );
      statusMessage = '$title 完成：$summary';
      return lastV2PlanSummary;
    } catch (e) {
      lastError = '$pluginId 规划失败：$e';
      statusMessage = '$pluginId 规划失败';
      return null;
    } finally {
      v2PlannerBusy = false;
      notifyListeners();
    }
  }

  Future<ConfigExportBundleModel?> exportConfigBundle({
    String? outputPath,
    bool redactSecrets = true,
  }) async {
    if (!connected || v2PlannerBusy) return null;
    v2PlannerBusy = true;
    lastError = null;
    statusMessage = '正在导出便携配置与脚本快照包...';
    notifyListeners();
    try {
      final raw = await _call('config.export_bundle', {
        if (outputPath != null && outputPath.trim().isNotEmpty)
          'output_path': outputPath.trim(),
        'redact_secrets': redactSecrets,
      }) as Map<String, dynamic>;
      lastBundleExport = ConfigExportBundleModel.fromJson(raw);
      statusMessage = '配置快照已导出至 ${lastBundleExport!.bundlePath}';
      return lastBundleExport;
    } catch (e) {
      lastError = '导出配置快照失败：$e';
      statusMessage = '导出配置快照失败';
      return null;
    } finally {
      v2PlannerBusy = false;
      notifyListeners();
    }
  }

  Future<ConfigImportBundleModel?> importConfigBundle({
    required String bundlePath,
    bool dryRun = true,
    String? expectedSha256,
  }) async {
    if (!connected || v2PlannerBusy) return null;
    v2PlannerBusy = true;
    lastError = null;
    statusMessage = dryRun ? '正在预检配置快照包...' : '正在导入恢复配置快照包...';
    notifyListeners();
    try {
      final raw = await _call('config.import_bundle', {
        'bundle_path': bundlePath.trim(),
        'dry_run': dryRun,
        if (expectedSha256 != null && expectedSha256.trim().isNotEmpty)
          'expected_sha256': expectedSha256.trim(),
      }) as Map<String, dynamic>;
      lastBundleImport = ConfigImportBundleModel.fromJson(raw);
      if (!dryRun) {
        await refreshAccounts();
        await refreshCronSchedules();
        await refreshScripts();
      }
      statusMessage = dryRun
          ? '配置快照预检通过（账号 ${lastBundleImport!.accountsImported} · 策略 ${lastBundleImport!.retentionPoliciesImported} · 脚本 ${lastBundleImport!.customScriptsImported}）'
          : '配置快照已成功恢复导入！';
      return lastBundleImport;
    } catch (e) {
      lastError = '配置快照导入失败：$e';
      statusMessage = '配置快照导入失败';
      return null;
    } finally {
      v2PlannerBusy = false;
      notifyListeners();
    }
  }

  // ============================================================================
  // FEAT-CORE-07: Automation Task Scripts (`script.*`)
  // ============================================================================

  Future<void> refreshScripts() async {
    if (!connected) return;
    try {
      final raw = await _call('script.list', const {}) as Map<String, dynamic>;
      scriptsDir = raw['scripts_dir'] as String?;
      final list = (raw['scripts'] as List<dynamic>? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(ScriptSummaryModel.fromJson)
          .toList();
      taskScripts = list;
      notifyListeners();
    } catch (_) {}
  }

  Future<Map<String, dynamic>?> loadScriptJson(String scriptId) async {
    if (!connected) return null;
    try {
      final raw = await _call('script.get', {'script_id': scriptId});
      if (raw is Map<String, dynamic>) {
        return raw;
      }
      return null;
    } catch (e) {
      lastError = '读取脚本 `$scriptId` 失败：$e';
      notifyListeners();
      return null;
    }
  }

  Future<ScriptValidateResultModel?> validateScriptJson(
    Map<String, dynamic> scriptJson,
  ) async {
    if (!connected) return null;
    try {
      final raw = await _call('script.validate', {'script_json': scriptJson})
          as Map<String, dynamic>;
      lastScriptValidation = ScriptValidateResultModel.fromJson(raw);
      notifyListeners();
      return lastScriptValidation;
    } catch (e) {
      lastError = '脚本校验调用失败：$e';
      notifyListeners();
      return null;
    }
  }

  Future<ScriptSummaryModel?> saveScriptJson(
    Map<String, dynamic> scriptJson,
  ) async {
    if (!connected) return null;
    scriptBusy = true;
    lastError = null;
    notifyListeners();
    try {
      final raw = await _call('script.save', {'script_json': scriptJson})
          as Map<String, dynamic>;
      final saved = ScriptSummaryModel.fromJson(raw);
      statusMessage = '已保存脚本 `${saved.id}` (${saved.stepCount} 步)';
      await refreshScripts();
      return saved;
    } catch (e) {
      lastError = '保存脚本失败：$e';
      return null;
    } finally {
      scriptBusy = false;
      notifyListeners();
    }
  }

  Future<bool> deleteScript(String scriptId) async {
    if (!connected) return false;
    scriptBusy = true;
    lastError = null;
    notifyListeners();
    try {
      await _call('script.delete', {'script_id': scriptId});
      statusMessage = '已删除脚本 `$scriptId`';
      await refreshScripts();
      return true;
    } catch (e) {
      lastError = '删除脚本失败：$e';
      return false;
    } finally {
      scriptBusy = false;
      notifyListeners();
    }
  }

  Future<ScriptRunResultModel?> runScript({
    String? scriptId,
    Map<String, dynamic>? scriptJson,
    required bool dryRun,
    String? deviceUri,
  }) async {
    if (!connected || scriptBusy) return null;
    scriptBusy = true;
    lastError = null;
    statusMessage = dryRun ? '正在 Dry-Run 预览任务脚本...' : '正在执行自动化任务脚本...';
    notifyListeners();
    try {
      final raw = await _call(
        'script.run',
        {
          if (scriptId != null) 'script_id': scriptId,
          if (scriptJson != null) 'script_json': scriptJson,
          'account_profile_id': activeAccountId,
          if (deviceUri != null && deviceUri.isNotEmpty) 'device_uri': deviceUri,
          'dry_run': dryRun,
        },
        timeout: const Duration(minutes: 15),
      ) as Map<String, dynamic>;
      lastScriptRunResult = ScriptRunResultModel.fromJson(raw);
      final r = lastScriptRunResult!;
      statusMessage =
          '脚本 `${r.scriptName}` (${r.dryRun ? "Dry-Run预览" : "执行"}) ${r.succeeded ? "成功" : "中止"} · ${r.steps.length} 步 (${r.elapsedMs}ms)';
      await refreshGalleryAndAudit();
      await refreshDuplicateStats();
      return r;
    } catch (e) {
      lastError = '运行脚本失败：$e';
      statusMessage = '运行脚本失败';
      return null;
    } finally {
      scriptBusy = false;
      notifyListeners();
    }
  }

  Future<void> refreshScriptElements({String? gameId}) async {
    if (!connected) return;
    try {
      final raw = await _call(
        'script.list_elements',
        {if (gameId != null && gameId.isNotEmpty) 'game_id': gameId},
      ) as Map<String, dynamic>;
      scriptElements = (raw['elements'] as List<dynamic>? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(ScriptElementAssetModel.fromJson)
          .toList();
      scriptRecentCaptures =
          (raw['recent_captures'] as List<dynamic>? ?? const [])
              .whereType<Map<String, dynamic>>()
              .map(ScriptRecentCaptureModel.fromJson)
              .toList();
      notifyListeners();
    } catch (_) {}
  }

  Future<ScriptCaptureExtractResultModel?> captureAndExtractScriptElements({
    required String gameId,
    String? deviceUri,
    String? sourceImagePath,
  }) async {
    if (!connected || scriptCaptureBusy) return null;
    scriptCaptureBusy = true;
    lastError = null;
    statusMessage = sourceImagePath != null
        ? '正在加载截图并自动识别候选按钮/判断元素...'
        : '正在截取对应游戏画面并自动裁剪候选元素...';
    notifyListeners();
    try {
      final raw = await _call(
        'script.capture_and_extract',
        {
          'game_id': gameId,
          if (deviceUri != null && deviceUri.isNotEmpty)
            'device_uri': deviceUri,
          if (sourceImagePath != null && sourceImagePath.isNotEmpty)
            'source_image_path': sourceImagePath,
        },
        timeout: const Duration(seconds: 45),
      ) as Map<String, dynamic>;
      lastScriptCaptureExtract = ScriptCaptureExtractResultModel.fromJson(raw);
      statusMessage =
          '已获取 ${lastScriptCaptureExtract!.width}x${lastScriptCaptureExtract!.height} 画面，自动提取 ${lastScriptCaptureExtract!.candidates.length} 个候选元素';
      await refreshScriptElements(gameId: gameId);
      return lastScriptCaptureExtract;
    } catch (e) {
      lastError = '截取/分析游戏画面失败：$e';
      statusMessage = '截取游戏画面失败';
      return null;
    } finally {
      scriptCaptureBusy = false;
      notifyListeners();
    }
  }

  Future<ScriptElementAssetModel?> cropAndSaveScriptElement({
    required String gameId,
    required String imagePath,
    String? elementId,
    required String name,
    required String kind,
    required ScriptRectModel rect,
    double? padX,
    double? padY,
    double? minScore,
  }) async {
    if (!connected) return null;
    lastError = null;
    notifyListeners();
    try {
      final raw = await _call('script.crop_element', {
        'game_id': gameId,
        'image_path': imagePath,
        if (elementId != null && elementId.trim().isNotEmpty)
          'element_id': elementId.trim(),
        'name': name,
        'kind': kind,
        'rect': rect.toJson(),
        if (padX != null) 'pad_x': padX,
        if (padY != null) 'pad_y': padY,
        if (minScore != null) 'min_score': minScore,
      }) as Map<String, dynamic>;
      final saved = ScriptElementAssetModel.fromJson(raw);
      statusMessage = '已裁剪保存元素素材 `${saved.name}` (${saved.id})';
      await refreshScriptElements(gameId: gameId);
      return saved;
    } catch (e) {
      lastError = '裁剪保存元素失败：$e';
      notifyListeners();
      return null;
    }
  }

  Future<bool> deleteScriptElement({
    required String gameId,
    required String elementId,
  }) async {
    if (!connected) return false;
    try {
      await _call('script.delete_element', {
        'game_id': gameId,
        'element_id': elementId,
      });
      statusMessage = '已删除元素素材 `$elementId`';
      await refreshScriptElements(gameId: gameId);
      return true;
    } catch (e) {
      lastError = '删除元素素材失败：$e';
      notifyListeners();
      return false;
    }
  }

  Future<ScriptExportBundleResultModel?> exportScriptBundle({
    required Map<String, dynamic> scriptJson,
    required String outputPath,
  }) async {
    if (!connected) return null;
    lastError = null;
    notifyListeners();
    try {
      final raw = await _call('script.export_bundle', {
        'script_json': scriptJson,
        'output_path': outputPath,
      }) as Map<String, dynamic>;
      final res = ScriptExportBundleResultModel.fromJson(raw);
      statusMessage =
          '已导出单文件分享包（内嵌 ${res.embeddedElementCount} 个裁剪小图）-> ${res.outputPath}';
      notifyListeners();
      return res;
    } catch (e) {
      lastError = '导出脚本分享包失败：$e';
      notifyListeners();
      return null;
    }
  }

  Future<ScriptImportBundleResultModel?> importScriptBundle({
    required String inputPath,
    bool saveScript = true,
  }) async {
    if (!connected) return null;
    lastError = null;
    notifyListeners();
    try {
      final raw = await _call('script.import_bundle', {
        'input_path': inputPath,
        'save_script': saveScript,
      }) as Map<String, dynamic>;
      final res = ScriptImportBundleResultModel.fromJson(raw);
      statusMessage =
          '已导入脚本包（解包 ${res.importedElementCount} 个元素小图入库）';
      await refreshScripts();
      await refreshScriptElements();
      return res;
    } catch (e) {
      lastError = '导入脚本分享包失败：$e';
      notifyListeners();
      return null;
    }
  }

  // ============================================================================
  // FEAT-CORE-03: Multi-Account Profiles (`account.*`)
  // ============================================================================

  Future<void> refreshAccounts() async {
    if (!connected) return;
    try {
      final raw = await _call('account.list', const {}) as List<dynamic>;
      accountProfiles = raw
          .whereType<Map<String, dynamic>>()
          .map(AccountProfileModel.fromJson)
          .toList();
      if (accountProfiles.isNotEmpty &&
          !accountProfiles.any((a) => a.accountProfileId == activeAccountId)) {
        activeAccountId = accountProfiles.first.accountProfileId;
      }
      notifyListeners();
    } catch (_) {}
  }

  Future<void> selectAccount(String accountId) async {
    if (accountId == activeAccountId) return;
    activeAccountId = accountId;
    statusMessage = '已切换当前账号档案 -> $accountId';
    notifyListeners();
    await Future.wait([
      refreshGalleryAndAudit(),
      refreshPendingActions(),
      refreshDuplicateStats(),
    ]);
  }

  Future<bool> upsertAccount({
    required String id,
    required String displayName,
    String gameId = defaultGameId,
    String deviceUri = 'mumu12://0',
  }) async {
    if (!connected) return false;
    try {
      final driver = deviceUri.startsWith('adb://')
          ? 'android_direct'
          : (deviceUri.startsWith('ldplayer9://') ? 'ldplayer9' : 'mumu12');
      await _call('account.upsert', {
        'account_profile_id': id,
        'display_name': displayName,
        'game_id': gameId,
        'device_driver': driver,
        'device_uri': deviceUri,
      });
      await refreshAccounts();
      await selectAccount(id);
      return true;
    } catch (e) {
      lastError = '保存账号档案失败：$e';
      notifyListeners();
      return false;
    }
  }

  Future<bool> deleteAccount(String id) async {
    if (!connected) return false;
    try {
      await _call('account.delete', {'account_profile_id': id});
      if (activeAccountId == id) {
        activeAccountId = defaultAccountId;
      }
      await refreshAccounts();
      await refreshGalleryAndAudit();
      return true;
    } catch (e) {
      lastError = '删除账号档案失败：$e';
      notifyListeners();
      return false;
    }
  }

  // ============================================================================
  // FEAT-FGO-04..14: Two-Tier Maintenance Planner (`fgo.plan_maintenance`)
  // ============================================================================

  Future<MaintenancePlanResultModel?> runMaintenancePlanner({
    bool includeEnhancer = true,
    bool includeSeller = true,
    bool enqueueHighTier = true,
  }) async {
    if (!connected || plannerBusy) return null;
    plannerBusy = true;
    lastError = null;
    statusMessage = '正在基于双仓账本核算强化/搓丸子/变还计划（强制新鲜度与千里眼护栏）...';
    notifyListeners();
    try {
      final raw = await _call('fgo.plan_maintenance', {
        'account_profile_id': activeAccountId,
        'game_id': defaultGameId,
        'include_enhancer': includeEnhancer,
        'include_seller': includeSeller,
        'enqueue_high_tier': enqueueHighTier,
      }) as Map<String, dynamic>;
      lastMaintenancePlan = MaintenancePlanResultModel.fromJson(raw);
      final p = lastMaintenancePlan!;
      statusMessage =
          '维护计划生成完成：双仓新鲜=${p.dualContainerFresh ? "是" : "否"} · 一级自动 ${p.lowTierSteps.length} 项 · 高阶待办 ${p.proposedHighTierCount} 项（新增入队 ${p.newlyEnqueuedHighTierCount}）';
      await refreshPendingActions();
      return p;
    } catch (e) {
      lastError = '生成维护计划失败：$e';
      statusMessage = '生成维护计划失败';
      return null;
    } finally {
      plannerBusy = false;
      notifyListeners();
    }
  }

  // ============================================================================
  // FEAT-CORE-05: Toast & Webhook Notification Config (`notify.*`)
  // ============================================================================

  Future<void> refreshNotifyConfig() async {
    if (!connected) return;
    try {
      final raw =
          await _call('notify.get_config', const {}) as Map<String, dynamic>;
      notifyConfig = NotifyConfigModel.fromJson(raw);
      notifyListeners();
    } catch (_) {}
  }

  Future<bool> saveNotifyConfig(NotifyConfigModel cfg) async {
    if (!connected) return false;
    try {
      await _call('notify.save_config', cfg.toJson());
      await refreshNotifyConfig();
      statusMessage = '已保存通知与 Webhook 告警配置';
      notifyListeners();
      return true;
    } catch (e) {
      lastError = '保存通知配置失败：$e';
      notifyListeners();
      return false;
    }
  }

  Future<String?> sendTestNotification() async {
    if (!connected) return null;
    try {
      final raw =
          await _call('notify.test', const {}) as Map<String, dynamic>;
      final toast = (raw['toast_sent'] as bool?) ?? false;
      final hook = raw['webhook_status'] as String?;
      final msg =
          '通知测试已发出：Toast=${toast ? "已发送" : "未开启"} · Webhook=${hook ?? "未启用"}';
      statusMessage = msg;
      notifyListeners();
      return msg;
    } catch (e) {
      lastError = '通知测试失败：$e';
      notifyListeners();
      return null;
    }
  }

  // ============================================================================
  // FEAT-UI-04 / FEAT-PLUG-01 / FEAT-FGO-01: Plugin Config, .epkg & Assets Sync
  // ============================================================================

  Future<Map<String, dynamic>> loadPluginConfig(String pluginId) async {
    if (!connected) return const {};
    try {
      final raw = await _call('plugin.get_config', {
        'account_profile_id': activeAccountId,
        'plugin_id': pluginId,
      }) as Map<String, dynamic>;
      final cfg = raw['config_json'];
      if (cfg is Map<String, dynamic>) {
        return cfg;
      }
      return const {};
    } catch (_) {
      return const {};
    }
  }

  Future<bool> savePluginConfig(
    String pluginId,
    Map<String, dynamic> configJson,
  ) async {
    if (!connected) return false;
    try {
      await _call('plugin.save_config', {
        'account_profile_id': activeAccountId,
        'plugin_id': pluginId,
        'config_json': configJson,
      });
      statusMessage = '已保存插件 `$pluginId` 配置至当前账号 ($activeAccountId)';
      notifyListeners();
      return true;
    } catch (e) {
      lastError = '保存插件配置失败：$e';
      notifyListeners();
      return false;
    }
  }

  Future<void> refreshInstalledPlugins() async {
    if (!connected) return;
    try {
      final raw = await _call('plugin.list', const {}) as List<dynamic>;
      installedPlugins = raw
          .whereType<Map<String, dynamic>>()
          .map(InstalledPluginModel.fromJson)
          .toList();
      notifyListeners();
    } catch (_) {}
  }

  Future<bool> installEpkgPlugin(String filePath) async {
    if (!connected) return false;
    try {
      await _call('plugin.install', {'file_path': filePath});
      await refreshInstalledPlugins();
      statusMessage = '已加载 .epkg 插件 -> $filePath';
      notifyListeners();
      return true;
    } catch (e) {
      lastError = '加载 .epkg 插件失败：$e';
      notifyListeners();
      return false;
    }
  }

  Future<String?> syncAssetsPack({
    String mode = 'local_builder',
    String? proxy,
  }) async {
    if (!connected) return null;
    busy = true;
    statusMessage = '正在同步/重建 FGO 国服特征包 (.ephpack)...';
    notifyListeners();
    try {
      final raw = await _call(
        'assets.sync',
        {
          'game_id': defaultGameId,
          'mode': mode,
          if (proxy != null && proxy.trim().isNotEmpty) 'proxy': proxy.trim(),
        },
        timeout: const Duration(minutes: 5),
      ) as Map<String, dynamic>;
      final ver = (raw['pack_version'] as String?) ?? 'ok';
      final msg = '特征包同步任务响应：$ver';
      statusMessage = msg;
      await refreshGalleryAndAudit();
      return msg;
    } catch (e) {
      lastError = '特征包同步失败：$e';
      return null;
    } finally {
      busy = false;
      notifyListeners();
    }
  }

  // ============================================================================
  // FEAT-CORE-04: Cron Delete & Immediate Trigger
  // ============================================================================

  Future<bool> deleteCronSchedule(String scheduleId) async {
    if (!connected) return false;
    try {
      await _call('cron.delete', {'schedule_id': scheduleId});
      await refreshCronSchedules();
      statusMessage = '已删除定时计划 `$scheduleId`';
      notifyListeners();
      return true;
    } catch (e) {
      lastError = '删除定时计划失败：$e';
      notifyListeners();
      return false;
    }
  }

  Future<String?> triggerCronNow(String scheduleId) async {
    if (!connected) return null;
    busy = true;
    statusMessage = '正在立即执行定时计划 `$scheduleId`...';
    notifyListeners();
    try {
      final raw = await _call(
        'cron.trigger_now',
        {
          'schedule_id': scheduleId,
          if (selectedDeviceUri != null) 'device_uri': selectedDeviceUri,
        },
        timeout: const Duration(minutes: 15),
      ) as Map<String, dynamic>;
      final status = (raw['status'] as String?) ?? 'OK';
      statusMessage = '定时计划 `$scheduleId` 执行完成：$status';
      await refreshCronSchedules();
      await refreshGalleryAndAudit();
      await refreshPendingActions();
      return status;
    } catch (e) {
      lastError = '触发定时计划失败：$e';
      return null;
    } finally {
      busy = false;
      notifyListeners();
    }
  }

  // ============================================================================
  // FEAT-V2-03: MementoMori (Global / zh-TW / MuMu 12) Daily Harvest Trial Run
  // ============================================================================

  MmAnchorProfileModel? mmAnchors;
  MmInspectResultModel? lastMmInspect;
  MmDailyHarvestResultModel? lastMmHarvest;
  bool mmBusy = false;
  bool mmAutoRefresh = true;
  int mmRefreshIntervalSec = 5;
  bool _mmPreviewInFlight = false;
  Timer? _mmPreviewTimer;
  bool _mmPageWantsRefresh = false;

  /// The shell calls this while the MM page is the visible tab; it stops the
  /// timer again with [stopMmAutoRefresh], so the tab does not screenshot the
  /// emulator in the background.
  void startMmAutoRefresh() {
    _mmPageWantsRefresh = true;
    _syncMmAutoRefreshTimer();
  }

  /// Runs one refresh immediately (after the target device changes, for
  /// example); ignored while a harvest or another diagnosis is running.
  void refreshMmNow() => _tickMmAutoRefresh();

  void _startMmPreviewLoop() {
    _mmPreviewTimer = Timer.periodic(
      Duration(seconds: mmRefreshIntervalSec.clamp(2, 30)),
      (_) => _tickMmAutoRefresh(),
    );
    _tickMmAutoRefresh();
  }

  void stopMmAutoRefresh() {
    _mmPageWantsRefresh = false;
    _mmPreviewTimer?.cancel();
    _mmPreviewTimer = null;
  }

  void setMmAutoRefresh(bool enabled, {int? intervalSec}) {
    mmAutoRefresh = enabled;
    if (intervalSec != null && intervalSec > 0) {
      mmRefreshIntervalSec = intervalSec;
    }
    notifyListeners();
    _syncMmAutoRefreshTimer();
  }

  /// Restarts the MM timer when the MM page owns it and auto-refresh is on;
  /// clears it otherwise (page hidden, refresh disabled or daemon offline).
  void _syncMmAutoRefreshTimer() {
    final shouldRun = _mmPageWantsRefresh && mmAutoRefresh && connected;
    if (shouldRun) {
      if (_mmPreviewTimer?.isActive != true) _startMmPreviewLoop();
    } else {
      _mmPreviewTimer?.cancel();
      _mmPreviewTimer = null;
    }
  }

  void _tickMmAutoRefresh() {
    if (!connected || mmBusy || _mmPreviewInFlight) return;
    if (activeSessionsCount > 0) return;
    final dev = selectedDeviceUri;
    if (dev == null) return;
    if (!devices.any((d) => d.deviceUri == dev && d.isRunning)) return;
    unawaited(_mmAutoRefreshOnce(dev));
  }

  Future<void> _mmAutoRefreshOnce(String dev) async {
    _mmPreviewInFlight = true;
    try {
      await inspectMementoMori(deviceUri: dev, silent: true);
    } finally {
      _mmPreviewInFlight = false;
    }
  }

  /// Longest a harvest RPC may run. A full 14-stage MementoMori run takes
  /// about 14 minutes on a MuMu 12 instance; F12 stops it at any time.
  static const Duration harvestRpcTimeout = Duration(minutes: 45);

  /// Latest frame pushed by a running (or just finished) harvest.
  MmLiveFrameModel? mmLiveFrame;
  Uint8List? mmLiveBytes;

  Future<void> _applyHarvestFrame(Map<String, dynamic> params) async {
    final frame = MmLiveFrameModel.fromJson(params);
    try {
      mmLiveBytes = await File(frame.imagePath).readAsBytes();
    } catch (_) {
      return;
    }
    mmLiveFrame = frame;
    if (mmBusy && frame.step.isNotEmpty) {
      statusMessage = '收菜中 ${frame.pct}% · ${frame.step}';
    }
    notifyListeners();
  }

  Future<MmAnchorProfileModel?> refreshMmAnchors() async {
    if (!connected) return null;
    try {
      final raw =
          await _call('mm.get_anchors', const {}) as Map<String, dynamic>;
      mmAnchors = MmAnchorProfileModel.fromJson(raw);
      notifyListeners();
      return mmAnchors;
    } catch (e) {
      lastError = '讀取 MementoMori 錨點失敗：$e';
      notifyListeners();
      return null;
    }
  }

  Future<bool> saveMmAnchors(Map<String, dynamic> profileJson) async {
    if (!connected) return false;
    try {
      final raw = await _call('mm.save_anchors', {
        'profile_json': profileJson,
      }) as Map<String, dynamic>;
      mmAnchors = MmAnchorProfileModel.fromJson(raw);
      statusMessage =
          '已儲存 MementoMori 錨點配置（calibrated=${mmAnchors?.calibrated}）';
      lastError = null;
      notifyListeners();
      return true;
    } catch (e) {
      lastError = '儲存 MementoMori 錨點失敗：$e';
      notifyListeners();
      return false;
    }
  }

  Future<bool> resetMmAnchors() async {
    if (!connected) return false;
    try {
      final raw =
          await _call('mm.reset_anchors', const {}) as Map<String, dynamic>;
      mmAnchors = MmAnchorProfileModel.fromJson(raw);
      statusMessage = '已重置 MementoMori 錨點為預設 1920x1080 繁中模板';
      lastError = null;
      notifyListeners();
      return true;
    } catch (e) {
      lastError = '重置 MementoMori 錨點失敗：$e';
      notifyListeners();
      return false;
    }
  }

  Future<MmInspectResultModel?> inspectMementoMori({
    String? deviceUri,
    String? imagePath,
    bool silent = false,
  }) async {
    if (!connected) return null;
    final dev = deviceUri ?? selectedDeviceUri ?? 'mumu12://0';
    if (silent) {
      // Background refresh: keep buttons enabled and the status bar untouched;
      // a failed tick is ignored and the next one retries.
      try {
        final raw = await _call(
          'mm.inspect',
          {'device_uri': dev},
          timeout: const Duration(seconds: 30),
        ) as Map<String, dynamic>;
        // A harvest or a manual diagnosis may have started while this call
        // was in flight; do not overwrite the screen they own.
        if (mmBusy) return null;
        lastMmInspect = MmInspectResultModel.fromJson(raw);
        mmLiveFrame = null;
        notifyListeners();
        return lastMmInspect;
      } catch (_) {
        return null;
      }
    }
    mmBusy = true;
    lastError = null;
    statusMessage = '正在對 MementoMori ($dev) 執行截屏紅點與錨點診斷...';
    notifyListeners();
    try {
      final raw = await _call(
        'mm.inspect',
        {
          if (imagePath == null) 'device_uri': dev,
          if (imagePath != null) 'image_path': imagePath,
        },
        timeout: const Duration(seconds: 60),
      ) as Map<String, dynamic>;
      lastMmInspect = MmInspectResultModel.fromJson(raw);
      mmLiveFrame = null;
      statusMessage =
          'MementoMori 診斷完成：${lastMmInspect!.screenLabelZhTw} · 偵測紅點 ${lastMmInspect!.activeRedDotKeys.length} 處 (${lastMmInspect!.elapsedMs}ms)';
      await refreshMmAnchors();
      return lastMmInspect;
    } catch (e) {
      lastError = 'MementoMori 截屏診斷失敗：$e';
      return null;
    } finally {
      mmBusy = false;
      notifyListeners();
    }
  }

  /// Captures one raw MementoMori frame into the persistent screenshot folder
  /// (`<data_root>/screenshots/`, data root `~/.ephemeris`) and returns its path.
  /// Read-only (one frame grab, no taps); used to collect evidence for popups
  /// the automation does not yet recognize, e.g. the 「追加更新」 download dialog.
  Future<String?> captureMementoMoriScreenshot(String deviceUri) async {
    if (!connected) return null;
    final ts = DateTime.now().millisecondsSinceEpoch;
    final home = Platform.isWindows
        ? (Platform.environment['USERPROFILE'] ?? Directory.systemTemp.path)
        : (Platform.environment['HOME'] ?? Directory.systemTemp.path);
    final dir = Directory('$home${Platform.pathSeparator}.ephemeris'
        '${Platform.pathSeparator}screenshots');
    final path =
        '${dir.path}${Platform.pathSeparator}mm_shot_$ts.png';
    try {
      await Directory(dir.path).create(recursive: true);
      final res = await _call(
        'device.capture',
        {
          'device_uri': deviceUri,
          'output_path': path,
          'normalize_1080p': true,
          'game_hint': 'mm',
        },
        timeout: const Duration(seconds: 25),
      ) as Map<String, dynamic>;
      final saved = (res['output_path'] as String?) ?? path;
      statusMessage = '已保存 MementoMori 截图：$saved';
      lastError = null;
      notifyListeners();
      return saved;
    } catch (e) {
      lastError = 'MementoMori 一键截图失败：$e';
      notifyListeners();
      return null;
    }
  }

  Future<MmDailyHarvestResultModel?> runMementoMoriHarvest({
    String? deviceUri,
    List<String> tasks = const [],
    bool dryRun = true,
    bool onlyWhenRedDotPresent = false,
    bool allowUncalibratedLive = false,
    int maxTowerSweeps = 3,
    int maxArenaBattles = 5,
    int stepDelayMs = 950,
  }) async {
    if (!connected) return null;
    final dev = deviceUri ?? selectedDeviceUri ?? 'mumu12://0';
    mmBusy = true;
    mmLiveFrame = null;
    lastError = null;
    statusMessage = dryRun
        ? '正在執行 MementoMori 收菜試運行（Dry-Run 零點擊）...'
        : '正在 MuMu 12 上執行 MementoMori 實機收菜（零花鑽護欄）...';
    notifyListeners();
    try {
      final raw = await _call(
        'mm.daily_harvest',
        {
          'account_profile_id': activeAccountId,
          'device_uri': dev,
          'tasks': tasks,
          'dry_run': dryRun,
          'only_when_red_dot_present': onlyWhenRedDotPresent,
          'allow_uncalibrated_live': allowUncalibratedLive,
          'max_fast_battle_runs': 1,
          'max_tower_sweeps': maxTowerSweeps,
          'max_arena_battles': maxArenaBattles,
          'step_delay_ms': stepDelayMs,
        },
        timeout: harvestRpcTimeout,
      ) as Map<String, dynamic>;
      lastMmHarvest = MmDailyHarvestResultModel.fromJson(raw);
      statusMessage =
          'MementoMori 收菜(${dryRun ? 'Dry-Run' : '實機'})完成：${lastMmHarvest!.completedStages}/${lastMmHarvest!.totalStages} 階段 · 點擊 ${lastMmHarvest!.totalExecutedTaps}/${lastMmHarvest!.totalPlannedTaps} · 鑽石攔截 ${lastMmHarvest!.diamondGuardBlocks}';
      await refreshGalleryAndAudit();
      return lastMmHarvest;
    } catch (e) {
      lastError = 'MementoMori 收菜執行失敗：$e';
      return null;
    } finally {
      mmBusy = false;
      notifyListeners();
    }
  }

  // ============================================================================
  // Android / MuMu 12 Environment One-Click Toolkit (`toolkit.*`)
  // ============================================================================

  ToolkitEnvStatusModel? toolkitEnv;
  List<ToolkitPresetModel> toolkitPresets = [];
  ToolkitInstallResultModel? lastToolkitInstall;
  ToolkitProgressModel? toolkitProgress;
  bool toolkitBusy = false;

  void clearToolkitProgress() {
    if (toolkitBusy) return;
    toolkitProgress = null;
    notifyListeners();
  }

  Future<void> refreshToolkitPresets() async {
    if (!connected) return;
    try {
      final raw =
          await _call('toolkit.list_presets', const {}) as List<dynamic>;
      toolkitPresets = raw
          .whereType<Map<String, dynamic>>()
          .map(ToolkitPresetModel.fromJson)
          .toList();
      notifyListeners();
    } catch (_) {}
  }

  Future<ToolkitEnvStatusModel?> refreshToolkitEnv({String? deviceUri}) async {
    if (!connected) return null;
    final dev = deviceUri ?? selectedDeviceUri ?? 'mumu12://0';
    toolkitBusy = true;
    lastError = null;
    statusMessage = '正在檢測裝置 $dev 的谷歌框架、市場與遊戲安裝環境...';
    notifyListeners();
    try {
      final raw = await _call(
        'toolkit.env_status',
        {'device_uri': dev},
        timeout: const Duration(seconds: 40),
      ) as Map<String, dynamic>;
      toolkitEnv = ToolkitEnvStatusModel.fromJson(raw);
      statusMessage =
          '環境檢測完成 ($dev)：GMS=${toolkitEnv!.gmsReady ? "已就緒" : "未安裝"} · Play=${toolkitEnv!.playStoreInstalled ? "已裝" : "缺"} · MementoMori=${toolkitEnv!.mementomoriInstalled ? "已裝" : "未裝"}';
      return toolkitEnv;
    } catch (e) {
      lastError = '環境檢測失敗：$e';
      return null;
    } finally {
      toolkitBusy = false;
      notifyListeners();
    }
  }

  Future<ToolkitInstallResultModel?> installToolkitPreset(
    String presetId, {
    String? deviceUri,
    String? proxyUrl,
    bool autoLaunch = true,
  }) async {
    if (!connected) return null;
    final dev = deviceUri ?? selectedDeviceUri ?? 'mumu12://0';
    final matched =
        toolkitPresets.where((p) => p.id == presetId).toList(growable: false);
    final label = matched.isNotEmpty ? matched.first.name : presetId;
    final isAction =
        matched.isNotEmpty && matched.first.actionKind == 'device_action';
    final initSteps = isAction
        ? const [
            ToolkitStageStepModel(
                key: 'connect', label: '連接模擬器', state: 'active'),
            ToolkitStageStepModel(
                key: 'launch', label: '喚起應用', state: 'pending'),
          ]
        : const [
            ToolkitStageStepModel(
                key: 'connect', label: '連接模擬器', state: 'active'),
            ToolkitStageStepModel(
                key: 'download', label: '下載安裝包', state: 'pending'),
            ToolkitStageStepModel(
                key: 'verify', label: '安全校驗', state: 'pending'),
            ToolkitStageStepModel(
                key: 'extract', label: '解析與拆包', state: 'pending'),
            ToolkitStageStepModel(
                key: 'install', label: '寫入模擬器', state: 'pending'),
            ToolkitStageStepModel(
                key: 'launch', label: '啟動並完成', state: 'pending'),
          ];
    toolkitBusy = true;
    lastError = null;
    toolkitProgress = ToolkitProgressModel(
      taskLabel: label,
      deviceUri: dev,
      stage: 'connect',
      stageTitle: '1/${initSteps.length} 連接模擬器',
      stageIndex: 1,
      totalStages: initSteps.length,
      overallProgress: 0.03,
      stageProgress: null,
      detail: '已提交任務，正在連接 $dev 並準備執行「$label」...',
      bytesDownloaded: null,
      bytesTotal: null,
      status: 'running',
      steps: initSteps,
      updatedAtMs: DateTime.now().millisecondsSinceEpoch,
    );
    statusMessage = '正在執行工具箱一鍵項目 `$label` ($dev)...';
    notifyListeners();
    try {
      final raw = await _call(
        'toolkit.install_preset',
        {
          'device_uri': dev,
          'preset_id': presetId,
          if (proxyUrl != null && proxyUrl.trim().isNotEmpty)
            'proxy_url': proxyUrl.trim(),
          'auto_launch': autoLaunch,
        },
        timeout: const Duration(minutes: 30),
      ) as Map<String, dynamic>;
      lastToolkitInstall = ToolkitInstallResultModel.fromJson(raw);
      statusMessage = lastToolkitInstall!.message;
      await refreshToolkitEnv(deviceUri: dev);
      return lastToolkitInstall;
    } catch (e) {
      lastError = '一鍵安裝 `$label` 失敗：$e';
      if (toolkitProgress != null && !toolkitProgress!.isFailed) {
        toolkitProgress = ToolkitProgressModel(
          taskLabel: toolkitProgress!.taskLabel,
          deviceUri: toolkitProgress!.deviceUri,
          stage: toolkitProgress!.stage,
          stageTitle: toolkitProgress!.stageTitle,
          stageIndex: toolkitProgress!.stageIndex,
          totalStages: toolkitProgress!.totalStages,
          overallProgress: toolkitProgress!.overallProgress,
          stageProgress: null,
          detail: '執行失敗：$e',
          bytesDownloaded: toolkitProgress!.bytesDownloaded,
          bytesTotal: toolkitProgress!.bytesTotal,
          status: 'failed',
          steps: toolkitProgress!.steps
              .map((s) => s.state == 'active'
                  ? ToolkitStageStepModel(
                      key: s.key, label: s.label, state: 'failed')
                  : s)
              .toList(),
          updatedAtMs: DateTime.now().millisecondsSinceEpoch,
        );
      }
      return null;
    } finally {
      toolkitBusy = false;
      notifyListeners();
    }
  }

  Future<ToolkitInstallResultModel?> installToolkitPackage(
    String source, {
    String? deviceUri,
    String? proxyUrl,
    String? autoLaunchPackage,
  }) async {
    if (!connected) return null;
    final dev = deviceUri ?? selectedDeviceUri ?? 'mumu12://0';
    final trimmedSrc = source.trim();
    final isRemote =
        trimmedSrc.startsWith('https://') || trimmedSrc.startsWith('http://');
    final initSteps = isRemote
        ? const [
            ToolkitStageStepModel(
                key: 'connect', label: '連接模擬器', state: 'active'),
            ToolkitStageStepModel(
                key: 'download', label: '下載安裝包', state: 'pending'),
            ToolkitStageStepModel(
                key: 'verify', label: '安全校驗', state: 'pending'),
            ToolkitStageStepModel(
                key: 'extract', label: '解析與拆包', state: 'pending'),
            ToolkitStageStepModel(
                key: 'install', label: '寫入模擬器', state: 'pending'),
            ToolkitStageStepModel(
                key: 'launch', label: '啟動並完成', state: 'pending'),
          ]
        : const [
            ToolkitStageStepModel(
                key: 'connect', label: '連接模擬器', state: 'active'),
            ToolkitStageStepModel(
                key: 'verify', label: '安全校驗', state: 'pending'),
            ToolkitStageStepModel(
                key: 'extract', label: '解析與拆包', state: 'pending'),
            ToolkitStageStepModel(
                key: 'install', label: '寫入模擬器', state: 'pending'),
            ToolkitStageStepModel(
                key: 'launch', label: '啟動並完成', state: 'pending'),
          ];
    toolkitBusy = true;
    lastError = null;
    toolkitProgress = ToolkitProgressModel(
      taskLabel: isRemote ? '遠端直鏈下載並安裝套件' : '本地 APK / XAPK 拆包安裝',
      deviceUri: dev,
      stage: 'connect',
      stageTitle: '1/${initSteps.length} 連接模擬器',
      stageIndex: 1,
      totalStages: initSteps.length,
      overallProgress: 0.03,
      stageProgress: null,
      detail: '正在連接 $dev 並準備處理安裝來源...',
      bytesDownloaded: null,
      bytesTotal: null,
      status: 'running',
      steps: initSteps,
      updatedAtMs: DateTime.now().millisecondsSinceEpoch,
    );
    statusMessage = '正在向 $dev 安裝套件（自動支援 .apk / .xapk / .apks 拆包）...';
    notifyListeners();
    try {
      final raw = await _call(
        'toolkit.install_package',
        {
          'device_uri': dev,
          'source': trimmedSrc,
          if (proxyUrl != null && proxyUrl.trim().isNotEmpty)
            'proxy_url': proxyUrl.trim(),
          if (autoLaunchPackage != null && autoLaunchPackage.trim().isNotEmpty)
            'auto_launch_package': autoLaunchPackage.trim(),
        },
        timeout: const Duration(minutes: 30),
      ) as Map<String, dynamic>;
      lastToolkitInstall = ToolkitInstallResultModel.fromJson(raw);
      statusMessage = lastToolkitInstall!.message;
      await refreshToolkitEnv(deviceUri: dev);
      return lastToolkitInstall;
    } catch (e) {
      lastError = '安裝套件失敗：$e';
      if (toolkitProgress != null && !toolkitProgress!.isFailed) {
        toolkitProgress = ToolkitProgressModel(
          taskLabel: toolkitProgress!.taskLabel,
          deviceUri: toolkitProgress!.deviceUri,
          stage: toolkitProgress!.stage,
          stageTitle: toolkitProgress!.stageTitle,
          stageIndex: toolkitProgress!.stageIndex,
          totalStages: toolkitProgress!.totalStages,
          overallProgress: toolkitProgress!.overallProgress,
          stageProgress: null,
          detail: '安裝失敗：$e',
          bytesDownloaded: toolkitProgress!.bytesDownloaded,
          bytesTotal: toolkitProgress!.bytesTotal,
          status: 'failed',
          steps: toolkitProgress!.steps
              .map((s) => s.state == 'active'
                  ? ToolkitStageStepModel(
                      key: s.key, label: s.label, state: 'failed')
                  : s)
              .toList(),
          updatedAtMs: DateTime.now().millisecondsSinceEpoch,
        );
      }
      return null;
    } finally {
      toolkitBusy = false;
      notifyListeners();
    }
  }

  ToolkitProxyTestModel? lastToolkitProxyTest;
  ToolkitVpnAppProxyResultModel? lastVpnAppProxy;
  ToolkitRootTproxyResultModel? lastRootTproxy;

  Future<ToolkitVpnAppProxyResultModel?> setupVpnAppProxy({
    String? deviceUri,
    String? proxyHostPort,
    String? downloadProxyUrl,
    bool autoInstall = true,
    String scope = 'mm_and_gms',
    bool autoConfigure = true,
    bool autoConnect = true,
  }) async {
    if (!connected) return null;
    final dev = deviceUri ?? selectedDeviceUri ?? 'mumu12://0';
    toolkitBusy = true;
    lastError = null;
    statusMessage = '正在一鍵配置方案二（ADB 反向隧道 + SocksDroid 自動寫入並連線）...';
    notifyListeners();
    try {
      final raw = await _call(
        'toolkit.setup_vpn_app_proxy',
        {
          'device_uri': dev,
          if (proxyHostPort != null && proxyHostPort.trim().isNotEmpty)
            'proxy_host_port': proxyHostPort.trim(),
          if (downloadProxyUrl != null && downloadProxyUrl.trim().isNotEmpty)
            'download_proxy_url': downloadProxyUrl.trim(),
          'auto_install': autoInstall,
          'scope': scope,
          'auto_configure': autoConfigure,
          'auto_connect': autoConnect,
        },
        timeout: const Duration(minutes: 10),
      ) as Map<String, dynamic>;
      lastVpnAppProxy = ToolkitVpnAppProxyResultModel.fromJson(raw);
      statusMessage = lastVpnAppProxy!.message;
      await refreshToolkitEnv(deviceUri: dev);
      return lastVpnAppProxy;
    } catch (e) {
      lastError = '配置方案二（SocksDroid 輕量透明代理）失敗：$e';
      return null;
    } finally {
      toolkitBusy = false;
      notifyListeners();
    }
  }

  Future<ToolkitRootTproxyResultModel?> manageRootTproxy({
    required String action,
    String? deviceUri,
    String? proxyHostPort,
    String? proxyProtocol,
    String scope = 'mm_and_gms',
    bool hijackDns = true,
    String? downloadProxyUrl,
    String? localSingboxPath,
  }) async {
    if (!connected) return null;
    final dev = deviceUri ?? selectedDeviceUri ?? 'mumu12://0';
    toolkitBusy = true;
    lastError = null;
    statusMessage = action == 'disable'
        ? '正在停用並還原 $dev 的 Root 透明代理...'
        : action == 'status'
            ? '正在檢查 $dev 的 Root 透明代理狀態...'
            : '正在啟用 $dev 的 Root 一鍵透明代理（sing-box + iptables）...';
    notifyListeners();
    try {
      final raw = await _call(
        'toolkit.root_tproxy',
        {
          'device_uri': dev,
          'action': action,
          if (proxyHostPort != null && proxyHostPort.trim().isNotEmpty)
            'proxy_host_port': proxyHostPort.trim(),
          if (proxyProtocol != null && proxyProtocol.trim().isNotEmpty)
            'proxy_protocol': proxyProtocol.trim(),
          'scope': scope,
          'hijack_dns': hijackDns,
          if (downloadProxyUrl != null && downloadProxyUrl.trim().isNotEmpty)
            'download_proxy_url': downloadProxyUrl.trim(),
          if (localSingboxPath != null && localSingboxPath.trim().isNotEmpty)
            'local_singbox_path': localSingboxPath.trim(),
        },
        timeout: const Duration(minutes: 15),
      ) as Map<String, dynamic>;
      lastRootTproxy = ToolkitRootTproxyResultModel.fromJson(raw);
      statusMessage = lastRootTproxy!.message;
      await refreshToolkitEnv(deviceUri: dev);
      return lastRootTproxy;
    } catch (e) {
      lastError = 'Root 透明代理操作 ($action) 失敗：$e';
      return null;
    } finally {
      toolkitBusy = false;
      notifyListeners();
    }
  }

  Future<bool> setToolkitProxy({
    String? deviceUri,
    String? proxyHostPort,
    String? mode,
    int? hostPort,
    bool applyToAll = false,
  }) async {
    if (!connected) return false;
    final dev = deviceUri ?? selectedDeviceUri ?? 'mumu12://0';
    toolkitBusy = true;
    lastError = null;
    notifyListeners();
    try {
      final raw = await _call('toolkit.set_proxy', {
        'device_uri': dev,
        if (proxyHostPort != null && proxyHostPort.trim().isNotEmpty)
          'proxy_host_port': proxyHostPort.trim(),
        if (mode != null && mode.trim().isNotEmpty) 'mode': mode.trim(),
        if (hostPort != null && hostPort > 0) 'host_port': hostPort,
        'apply_to_all': applyToAll,
      }) as Map<String, dynamic>;
      statusMessage = (raw['message'] as String?) ?? '代理設定已更新';
      await refreshToolkitEnv(deviceUri: dev);
      return true;
    } catch (e) {
      lastError = '設定模擬器代理失敗：$e';
      return false;
    } finally {
      toolkitBusy = false;
      notifyListeners();
    }
  }

  Future<ToolkitProxyTestModel?> testToolkitProxy({String? deviceUri}) async {
    if (!connected) return null;
    final dev = deviceUri ?? selectedDeviceUri ?? 'mumu12://0';
    toolkitBusy = true;
    lastError = null;
    notifyListeners();
    try {
      final raw = await _call('toolkit.test_proxy', {
        'device_uri': dev,
      }) as Map<String, dynamic>;
      lastToolkitProxyTest = ToolkitProxyTestModel.fromJson(raw);
      statusMessage = lastToolkitProxyTest!.detail;
      return lastToolkitProxyTest;
    } catch (e) {
      lastError = '測試模擬器代理連通性失敗：$e';
      return null;
    } finally {
      toolkitBusy = false;
      notifyListeners();
    }
  }

  Future<bool> runToolkitAction(String action, {String? deviceUri}) async {
    if (!connected) return false;
    final dev = deviceUri ?? selectedDeviceUri ?? 'mumu12://0';
    toolkitBusy = true;
    lastError = null;
    notifyListeners();
    try {
      final raw = await _call('toolkit.run_action', {
        'device_uri': dev,
        'action': action,
      }) as Map<String, dynamic>;
      statusMessage = (raw['message'] as String?) ?? '操作完成';
      if (action == 'uninstall_go_google_installer' ||
          action == 'set_resolution_1080p' ||
          action == 'reset_resolution') {
        await refreshToolkitEnv(deviceUri: dev);
      }
      return true;
    } catch (e) {
      lastError = '執行工具箱動作 `$action` 失敗：$e';
      return false;
    } finally {
      toolkitBusy = false;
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
    _previewTimer?.cancel();
    _mmPreviewTimer?.cancel();
    await _closeBridge();
    connected = false;
    notifyListeners();
  }

  @override
  void dispose() {
    _pollTimer?.cancel();
    _previewTimer?.cancel();
    _mmPreviewTimer?.cancel();
    unawaited(_closeBridge());
    super.dispose();
  }
}
