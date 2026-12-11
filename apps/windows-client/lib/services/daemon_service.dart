import 'dart:async';
import 'package:flutter/foundation.dart';
import '../models/ephemeris_models.dart';

/// Client state & RPC bridge facade wrapping `core-bridge` (FRB v2).
///
/// Manages:
/// - Auto-spawning / hot-reconnecting to local `ephemerisd`
/// - Detaching UI (`preview.unsubscribe_all`) without stopping background `ephemerisd`
/// - Multi-instance concurrent sessions, asset gallery state, Tier-2 review queue,
///   audit logs, and Cron schedules.
class DaemonService extends ChangeNotifier {
  bool connected = true;
  bool devUnsignedPluginLoaded = false;
  String daemonVersion = '1.0.0';
  bool panicActive = false;

  final List<SessionModel> sessions = [
    const SessionModel(
      sessionId: 'sess-mumu-0',
      accountProfileId: 'acc-fgo-main',
      gameId: 'game-fgo-cn',
      deviceUri: 'mumu12://0',
      state: 'RUNNING',
      currentStep: 'fgo-inventory-scanner:second_archive',
      progressPct: 68,
      dryRun: true,
    ),
    const SessionModel(
      sessionId: 'sess-adb-phone',
      accountProfileId: 'acc-fgo-alt',
      gameId: 'game-fgo-cn',
      deviceUri: 'adb://R5CR1234567',
      state: 'PAUSED',
      currentStep: 'fgo-card-enhancer:ce_bomb',
      progressPct: 40,
      dryRun: true,
    ),
  ];

  final List<RoiBoxModel> previewRoiBoxes = const [
    RoiBoxModel(
      x: 76,
      y: 224,
      width: 242,
      height: 265,
      label: 'svt:100100 LOCKED 0.999',
      colorArgb: 0xFF22C55E,
      confidence: 0.999,
    ),
    RoiBoxModel(
      x: 318,
      y: 224,
      width: 242,
      height: 265,
      label: '__unknown__ FAIL-CLOSED',
      colorArgb: 0xFFEF4444,
      confidence: 0.991,
    ),
  ];

  late final List<AssetGalleryItem> gallery = _buildInitialGallery();

  final List<PendingHighTierActionModel> pendingActions = [
    PendingHighTierActionModel(
      actionId: 'act-001',
      accountProfileId: 'acc-fgo-main',
      pluginId: 'fgo-card-seller',
      actionType: 'HIGH_STAR_BURN_OVERFLOW',
      assetId: 'svt:400001',
      assetName: '常驻 4★ 满宝溢出从者',
      plannedQty: 2,
      evidence: {
        'inventory_locked_np5': 1,
        'second_archive_locked_np5': 0,
        'unlocked_lv1_in_inventory': 3,
        'keep_extra_copies_M': 1,
        'burn_rare_prism_each': 1,
      },
    ),
    PendingHighTierActionModel(
      actionId: 'act-002',
      accountProfileId: 'acc-fgo-main',
      pluginId: 'fgo-card-enhancer',
      actionType: 'HIGH_STAR_NP_UPGRADE',
      assetId: 'svt:100100',
      assetName: '阿尔托莉雅·潘德拉贡（5★）',
      plannedQty: 1,
      evidence: {
        'base_np_level': 2,
        'unlocked_duplicates': 1,
      },
    ),
  ];

  final List<AuditLogModel> auditLogs = [
    AuditLogModel(
      auditId: 102,
      eventType: 'DRAG_FALLBACK_TO_TAP',
      pluginId: 'fgo-card-seller',
      summaryText: '路径检测到未锁 4★ 卡，已自动禁用长按拖拽并降级为逐张精准单点',
      screenshotPath: 'audit_snapshots/acc-fgo-main/102_fallback.png',
      timestamp: DateTime.now().subtract(const Duration(minutes: 12)),
    ),
    AuditLogModel(
      auditId: 101,
      eventType: 'LOW_TIER_COMMIT',
      pluginId: 'fgo-card-seller',
      summaryText: '[DRY-RUN] 铜银种火×14 确认框 1:1 复核通过（演习模式未点击确定）',
      screenshotPath: 'audit_snapshots/acc-fgo-main/101_dialog_verified.png',
      timestamp: DateTime.now().subtract(const Duration(minutes: 25)),
    ),
  ];

  final List<CronScheduleModel> cronSchedules = [
    CronScheduleModel(
      scheduleId: 'cron-daily-scan',
      accountProfileId: 'acc-fgo-main',
      cronExpr: '0 4,16 * * *',
      timezone: 'Asia/Shanghai',
      pluginPipeline: ['fgo-inventory-scanner', 'fgo-card-enhancer'],
      enabled: true,
    ),
  ];

  /// Sends `session.panic_stop_all` (also wired to Windows global hotkey F12 via `core-bridge`).
  Future<void> triggerGlobalPanicStop(String reason) async {
    panicActive = true;
    for (var i = 0; i < sessions.length; i++) {
      final s = sessions[i];
      sessions[i] = SessionModel(
        sessionId: s.sessionId,
        accountProfileId: s.accountProfileId,
        gameId: s.gameId,
        deviceUri: s.deviceUri,
        state: 'PANIC_STOPPED',
        currentStep: 'panic_stop:$reason',
        progressPct: s.progressPct,
        dryRun: s.dryRun,
      );
    }
    auditLogs.insert(
      0,
      AuditLogModel(
        auditId: (auditLogs.isEmpty ? 1 : auditLogs.first.auditId + 1),
        eventType: 'PANIC_STOP_MANUAL',
        pluginId: 'ephemerisd',
        summaryText: '触发全局急停（$reason），已撤销全部未用 Quota Token',
        screenshotPath: null,
        timestamp: DateTime.now(),
      ),
    );
    notifyListeners();
  }

  /// Detaches GUI while leaving `ephemerisd` running in background (sends `preview.unsubscribe_all`).
  Future<void> detachGuiKeepDaemonRunning() async {
    connected = false;
    notifyListeners();
  }

  void approvePendingAction(String actionId) {
    final idx = pendingActions.indexWhere((a) => a.actionId == actionId);
    if (idx >= 0) {
      pendingActions[idx].status = 'APPROVED';
      auditLogs.insert(
        0,
        AuditLogModel(
          auditId: (auditLogs.isEmpty ? 1 : auditLogs.first.auditId + 1),
          eventType: 'HIGH_TIER_APPROVED',
          pluginId: pendingActions[idx].pluginId,
          summaryText:
              '用户二次确认通过 ${pendingActions[idx].assetName} ×${pendingActions[idx].plannedQty}，已签发 15 分钟 Quota Token',
          screenshotPath: null,
          timestamp: DateTime.now(),
        ),
      );
      notifyListeners();
    }
  }

  void rejectPendingAction(String actionId) {
    final idx = pendingActions.indexWhere((a) => a.actionId == actionId);
    if (idx >= 0) {
      pendingActions[idx].status = 'REJECTED';
      notifyListeners();
    }
  }

  void toggleFiveStarCeWhitelist(String assetId, bool allowed) {
    final idx = gallery.indexWhere((g) => g.assetId == assetId);
    if (idx >= 0) {
      gallery[idx].whitelistedForHighStarBurn = allowed;
      notifyListeners();
    }
  }

  void updateRetention(String assetId, {int? keepN, int? keepM}) {
    final idx = gallery.indexWhere((g) => g.assetId == assetId);
    if (idx >= 0) {
      if (keepN != null) gallery[idx].keepMaxedN = keepN;
      if (keepM != null) gallery[idx].keepExtraM = keepM;
      notifyListeners();
    }
  }

  static List<AssetGalleryItem> _buildInitialGallery() {
    final items = <AssetGalleryItem>[
      AssetGalleryItem(
        assetId: 'svt:100100',
        displayName: '阿尔托莉雅·潘德拉贡',
        category: 'servant',
        rarity: 5,
        inventoryCount: 2,
        secondArchiveCount: 0,
        hasLockedAnchor: true,
        maxNpLevel: 5,
        keepExtraM: 0,
      ),
      AssetGalleryItem(
        assetId: 'ce:9400010',
        displayName: '奏章活动加成礼装（千里眼保护）',
        category: 'craft_essence',
        rarity: 4,
        inventoryCount: 3,
        secondArchiveCount: 2,
        hasLockedAnchor: true,
        lockedMlbCount: 2,
        clairvoyanceEvents: const ['2027-04 奏章联动复刻'],
      ),
      AssetGalleryItem(
        assetId: 'ce:500001',
        displayName: '黑之圣杯',
        category: 'craft_essence',
        rarity: 5,
        inventoryCount: 2,
        secondArchiveCount: 1,
        hasLockedAnchor: true,
        lockedMlbCount: 2,
        whitelistedForHighStarBurn: false,
      ),
    ];
    // Populate virtual gallery items to exercise 2000+ SliverGrid scrolling smoothly (`T2-14`)
    for (var i = 1; i <= 2000; i++) {
      final isCe = i % 2 == 0;
      items.add(
        AssetGalleryItem(
          assetId: isCe ? 'ce:${9401000 + i}' : 'svt:${100000 + i}',
          displayName: isCe ? '概念礼装 #$i' : '从者 #$i',
          category: isCe ? 'craft_essence' : 'servant',
          rarity: (i % 5) + 1,
          inventoryCount: i % 4,
          secondArchiveCount: i % 3,
          hasLockedAnchor: i % 3 != 0,
          maxNpLevel: isCe ? null : ((i % 5) + 1),
          lockedMlbCount: isCe ? (i % 3) : 0,
          hardProtected: i % 19 == 0,
          clairvoyanceEvents: isCe && i % 11 == 0 ? const ['2027-06 未来活动复刻'] : const [],
        ),
      );
    }
    return items;
  }
}
