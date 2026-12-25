import 'dart:typed_data';

/// Core DTO models mirroring `core-ipc` and `core-ledger` JSON payloads.

class DeviceModel {
  final String deviceUri;
  final String driver;
  final String displayName;
  final bool isRunning;
  final int width;
  final int height;

  const DeviceModel({
    required this.deviceUri,
    required this.driver,
    required this.displayName,
    required this.isRunning,
    required this.width,
    required this.height,
  });

  factory DeviceModel.fromJson(Map<String, dynamic> j) {
    final phys = j['physical_size'] as Map<String, dynamic>?;
    return DeviceModel(
      deviceUri: (j['device_uri'] as String?) ?? '',
      driver: (j['driver'] as String?) ?? 'unknown',
      displayName: (j['display_name'] as String?) ?? '',
      isRunning: (j['is_running'] as bool?) ?? false,
      width: (phys?['width'] as num?)?.toInt() ?? 0,
      height: (phys?['height'] as num?)?.toInt() ?? 0,
    );
  }
}

class AdbMdnsServiceModel {
  final String instanceName;
  final String address;
  final bool isPairing;

  const AdbMdnsServiceModel({
    required this.instanceName,
    required this.address,
    required this.isPairing,
  });

  factory AdbMdnsServiceModel.fromJson(Map<String, dynamic> j) {
    return AdbMdnsServiceModel(
      instanceName: (j['instance_name'] as String?) ?? '',
      address: (j['address'] as String?) ?? '',
      isPairing: (j['is_pairing'] as bool?) ?? false,
    );
  }
}

class SessionModel {
  final String sessionId;
  final String accountProfileId;
  final String gameId;
  final String deviceUri;
  final String state;
  final String currentStep;
  final int progressPct;
  final bool dryRun;

  const SessionModel({
    required this.sessionId,
    required this.accountProfileId,
    required this.gameId,
    required this.deviceUri,
    required this.state,
    required this.currentStep,
    required this.progressPct,
    this.dryRun = false,
  });

  factory SessionModel.fromJson(Map<String, dynamic> j) {
    return SessionModel(
      sessionId: (j['session_id'] as String?) ?? '',
      accountProfileId: (j['account_profile_id'] as String?) ?? 'acc-main',
      gameId: (j['game_id'] as String?) ?? 'game-fgo-cn',
      deviceUri: (j['device_uri'] as String?) ?? '',
      state: (j['state'] as String?) ?? 'RUNNING',
      currentStep: (j['current_step'] as String?) ?? '',
      progressPct: (j['progress_pct'] as num?)?.toInt() ?? 0,
      dryRun: !((j['is_write_session'] as bool?) ?? false),
    );
  }
}

class RoiBoxModel {
  final double x;
  final double y;
  final double width;
  final double height;
  final String assetId;
  final String label;
  final int colorArgb;
  final double confidence;
  final double margin;
  final bool isLocked;
  final bool isUnknown;
  final String? iconPath;
  final String? faceUrl;

  const RoiBoxModel({
    required this.x,
    required this.y,
    required this.width,
    required this.height,
    this.assetId = '',
    required this.label,
    required this.colorArgb,
    required this.confidence,
    this.margin = 0.0,
    this.isLocked = false,
    this.isUnknown = false,
    this.iconPath,
    this.faceUrl,
  });
}

/// Parses daemon `overlays` (`RoiOverlayBox`: rect, label, `0xRRGGBBAA`).
List<RoiBoxModel> roiBoxesFromOverlays(Object? raw) {
  return (raw as List<dynamic>? ?? const [])
      .whereType<Map<String, dynamic>>()
      .map((o) {
    final rect = (o['rect'] as Map<String, dynamic>?) ?? const {};
    final rgba = (o['color_rgba'] as num?)?.toInt() ?? 0x22C55EFF;
    return RoiBoxModel(
      x: (rect['x'] as num?)?.toDouble() ?? 0,
      y: (rect['y'] as num?)?.toDouble() ?? 0,
      width: (rect['width'] as num?)?.toDouble() ?? 0,
      height: (rect['height'] as num?)?.toDouble() ?? 0,
      label: (o['label'] as String?) ?? '',
      colorArgb: ((rgba & 0xFF) << 24) | (rgba >> 8),
      confidence: (o['confidence'] as num?)?.toDouble() ?? 0,
    );
  }).toList();
}

/// One frame mirrored by a running harvest (`event.harvest_frame`).
class MmLiveFrameModel {
  final String deviceUri;
  final String imagePath;
  final String screenLabelZhTw;
  final List<RoiBoxModel> boxes;
  final List<String> activeRedDotKeys;
  final double? lastTapX;
  final double? lastTapY;
  final String step;
  final int pct;

  const MmLiveFrameModel({
    required this.deviceUri,
    required this.imagePath,
    required this.screenLabelZhTw,
    required this.boxes,
    required this.activeRedDotKeys,
    required this.lastTapX,
    required this.lastTapY,
    required this.step,
    required this.pct,
  });

  factory MmLiveFrameModel.fromJson(Map<String, dynamic> j) {
    final tap = j['last_tap'] as Map<String, dynamic>?;
    return MmLiveFrameModel(
      deviceUri: (j['device_uri'] as String?) ?? '',
      imagePath: (j['image_path'] as String?) ?? '',
      screenLabelZhTw: (j['screen_label_zh_tw'] as String?) ?? '未識別',
      boxes: roiBoxesFromOverlays(j['overlays']),
      activeRedDotKeys: (j['active_red_dot_keys'] as List<dynamic>? ?? const [])
          .map((e) => e.toString())
          .toList(),
      lastTapX: (tap?['x'] as num?)?.toDouble(),
      lastTapY: (tap?['y'] as num?)?.toDouble(),
      step: (j['step'] as String?) ?? '',
      pct: (j['pct'] as num?)?.toInt() ?? 0,
    );
  }
}

class InspectSummaryModel {
  final String source;
  final String transport;
  final int width;
  final int height;
  final String layout;
  final int captureMs;
  final int visionMs;
  final int cols;
  final int rows;
  final int matchedCount;
  final int unknownCount;
  final int lockedCount;
  final String? screenState;
  final int? headerCurrentCount;
  final int? headerCapacityLimit;
  final String? packLoaded;
  final String? previewImagePath;
  final Uint8List? previewImageBytes;
  final DateTime capturedAt;
  final List<RoiBoxModel> boxes;

  const InspectSummaryModel({
    required this.source,
    required this.transport,
    required this.width,
    required this.height,
    required this.layout,
    required this.captureMs,
    required this.visionMs,
    required this.cols,
    required this.rows,
    required this.matchedCount,
    required this.unknownCount,
    required this.lockedCount,
    this.screenState,
    this.headerCurrentCount,
    this.headerCapacityLimit,
    this.packLoaded,
    this.previewImagePath,
    this.previewImageBytes,
    required this.capturedAt,
    required this.boxes,
  });
}

class AssetGalleryItem {
  final String assetId;
  final String displayName;
  final String category; // "servant" | "craft_essence" | "exp" | "fou" | "ce_exp" | "command_code"
  final int rarity;
  final int collectionNo;
  final String? classId;
  final String? obtainSource;
  final String? protectionReason;
  final int burnRarePrism;
  final int burnManaPrism;
  final int inventoryCount;
  final int secondArchiveCount;
  final bool hasLockedAnchor;
  final int lockedCount;
  final int? maxNpLevel;
  final int lockedMlbCount;
  final bool hardProtected;
  final List<String> clairvoyanceEvents;
  bool whitelistedForHighStarBurn;
  int keepMaxedN;
  int keepExtraM;
  final String? iconPath;
  final String? faceUrl;

  AssetGalleryItem({
    required this.assetId,
    required this.displayName,
    required this.category,
    required this.rarity,
    this.collectionNo = 0,
    this.classId,
    this.obtainSource,
    this.protectionReason,
    this.burnRarePrism = 0,
    this.burnManaPrism = 0,
    required this.inventoryCount,
    required this.secondArchiveCount,
    required this.hasLockedAnchor,
    this.lockedCount = 0,
    this.maxNpLevel,
    this.lockedMlbCount = 0,
    this.hardProtected = false,
    this.clairvoyanceEvents = const [],
    this.whitelistedForHighStarBurn = false,
    this.keepMaxedN = 2,
    this.keepExtraM = 0,
    this.iconPath,
    this.faceUrl,
  });

  factory AssetGalleryItem.fromJson(Map<String, dynamic> j) {
    final eventsRaw = j['clairvoyance_events'] as List<dynamic>? ?? const [];
    return AssetGalleryItem(
      assetId: (j['asset_id'] as String?) ?? '',
      displayName: (j['display_name'] as String?) ?? '',
      category: (j['category'] as String?) ?? 'servant',
      rarity: (j['rarity'] as num?)?.toInt() ?? 0,
      collectionNo: (j['collection_no'] as num?)?.toInt() ?? 0,
      classId: j['class_id'] as String?,
      obtainSource: j['obtain_source'] as String?,
      protectionReason: j['protection_reason'] as String?,
      burnRarePrism: (j['burn_rare_prism'] as num?)?.toInt() ?? 0,
      burnManaPrism: (j['burn_mana_prism'] as num?)?.toInt() ?? 0,
      inventoryCount: (j['inventory_count'] as num?)?.toInt() ?? 0,
      secondArchiveCount: (j['second_archive_count'] as num?)?.toInt() ?? 0,
      hasLockedAnchor: (j['has_locked_anchor'] as bool?) ?? false,
      lockedCount: (j['locked_count'] as num?)?.toInt() ?? 0,
      lockedMlbCount: (j['locked_mlb_count'] as num?)?.toInt() ?? 0,
      hardProtected: (j['hard_protected'] as bool?) ?? false,
      clairvoyanceEvents: eventsRaw.map((e) => e.toString()).toList(),
      whitelistedForHighStarBurn: (j['whitelisted_for_high_star_burn'] as bool?) ?? false,
      keepMaxedN: (j['keep_maxed_n'] as num?)?.toInt() ?? 2,
      keepExtraM: (j['keep_extra_m'] as num?)?.toInt() ?? 0,
      iconPath: j['icon_path'] as String?,
      faceUrl: j['face_url'] as String?,
    );
  }
}

class PendingHighTierActionModel {
  final String actionId;
  final String accountProfileId;
  final String pluginId;
  final String actionType;
  final String assetId;
  final String assetName;
  final int plannedQty;
  final Map<String, dynamic> evidence;
  String status;

  PendingHighTierActionModel({
    required this.actionId,
    required this.accountProfileId,
    required this.pluginId,
    required this.actionType,
    required this.assetId,
    required this.assetName,
    required this.plannedQty,
    required this.evidence,
    this.status = 'PENDING_USER_REVIEW',
  });

  factory PendingHighTierActionModel.fromJson(Map<String, dynamic> j) {
    final assetId = (j['asset_id'] as String?) ?? '';
    return PendingHighTierActionModel(
      actionId: (j['action_id'] as String?) ?? '',
      accountProfileId: (j['account_profile_id'] as String?) ?? 'acc-main',
      pluginId: (j['plugin_id'] as String?) ?? '',
      actionType: (j['action_type'] as String?) ?? '',
      assetId: assetId,
      assetName: (j['asset_name'] as String?) ?? assetId,
      plannedQty: (j['planned_qty'] as num?)?.toInt() ?? 1,
      evidence: (j['evidence_json'] as Map<String, dynamic>?) ?? const {},
      status: (j['status'] as String?) ?? 'PENDING_USER_REVIEW',
    );
  }
}

class AuditLogModel {
  final int auditId;
  final String eventType;
  final String pluginId;
  final String summaryText;
  final String? screenshotPath;
  final DateTime timestamp;

  const AuditLogModel({
    required this.auditId,
    required this.eventType,
    required this.pluginId,
    required this.summaryText,
    required this.screenshotPath,
    required this.timestamp,
  });

  factory AuditLogModel.fromJson(Map<String, dynamic> j) {
    final ms = (j['created_at'] as num?)?.toInt() ?? 0;
    return AuditLogModel(
      auditId: (j['audit_id'] as num?)?.toInt() ?? 0,
      eventType: (j['event_type'] as String?) ?? '',
      pluginId: (j['plugin_id'] as String?) ?? '',
      summaryText: (j['summary_text'] as String?) ?? '',
      screenshotPath: j['screenshot_path'] as String?,
      timestamp: DateTime.fromMillisecondsSinceEpoch(ms),
    );
  }
}

class CronScheduleModel {
  final String scheduleId;
  final String accountProfileId;
  String cronExpr;
  String timezone;
  List<String> pluginPipeline;
  bool enabled;

  CronScheduleModel({
    required this.scheduleId,
    required this.accountProfileId,
    required this.cronExpr,
    this.timezone = 'Asia/Shanghai',
    required this.pluginPipeline,
    this.enabled = true,
  });

  factory CronScheduleModel.fromJson(Map<String, dynamic> j) {
    final pipe = (j['plugin_pipeline'] as List<dynamic>? ?? const [])
        .map((e) => e.toString())
        .toList();
    return CronScheduleModel(
      scheduleId: (j['schedule_id'] as String?) ?? '',
      accountProfileId: (j['account_profile_id'] as String?) ?? 'acc-main',
      cronExpr: (j['cron_expr'] as String?) ?? '0 4,16 * * *',
      timezone: (j['timezone'] as String?) ?? 'Asia/Shanghai',
      pluginPipeline: pipe,
      enabled: (j['enabled'] as bool?) ?? true,
    );
  }

  Map<String, dynamic> toJson() => {
        'schedule_id': scheduleId,
        'account_profile_id': accountProfileId,
        'cron_expr': cronExpr,
        'timezone': timezone,
        'plugin_pipeline': pluginPipeline,
        'enabled': enabled,
      };
}

class ManagedProcessModel {
  final String id;
  final String name;
  final String kind; // "client" | "bridge" | "daemon" | "adb_server" | "orphan"
  final int? pid;
  final String status; // "RUNNING" | "STOPPED"
  final int? uptimeMs;
  final String? executablePath;
  final String detail;
  final bool canStart;
  final bool canStop;
  final bool canRestart;

  const ManagedProcessModel({
    required this.id,
    required this.name,
    required this.kind,
    this.pid,
    required this.status,
    this.uptimeMs,
    this.executablePath,
    required this.detail,
    this.canStart = false,
    this.canStop = false,
    this.canRestart = false,
  });

  factory ManagedProcessModel.fromJson(Map<String, dynamic> j) {
    return ManagedProcessModel(
      id: (j['id'] as String?) ?? '',
      name: (j['name'] as String?) ?? '',
      kind: (j['kind'] as String?) ?? 'daemon',
      pid: (j['pid'] as num?)?.toInt(),
      status: (j['status'] as String?) ?? 'STOPPED',
      uptimeMs: (j['uptime_ms'] as num?)?.toInt(),
      executablePath: j['executable_path'] as String?,
      detail: (j['detail'] as String?) ?? '',
      canStart: (j['can_start'] as bool?) ?? false,
      canStop: (j['can_stop'] as bool?) ?? false,
      canRestart: (j['can_restart'] as bool?) ?? false,
    );
  }
}

class AiConfigModel {
  final bool enabled;
  final String providerName;
  final String baseUrl;
  final String model;
  final String apiKey;
  final bool hasApiKey;
  final String systemPromptExtra;
  final bool enableErrorRecovery;
  final int maxRecoveryAttempts;
  final String? configPath;

  const AiConfigModel({
    required this.enabled,
    required this.providerName,
    required this.baseUrl,
    required this.model,
    required this.apiKey,
    required this.hasApiKey,
    required this.systemPromptExtra,
    this.enableErrorRecovery = true,
    this.maxRecoveryAttempts = 3,
    this.configPath,
  });

  factory AiConfigModel.fromJson(Map<String, dynamic> j) {
    return AiConfigModel(
      enabled: (j['enabled'] as bool?) ?? false,
      providerName: (j['provider_name'] as String?) ?? 'OpenAI 兼容接口',
      baseUrl: (j['base_url'] as String?) ?? 'https://dashscope.aliyuncs.com/compatible-mode/v1',
      model: (j['model'] as String?) ?? 'qwen-vl-max',
      apiKey: (j['api_key'] as String?) ?? '',
      hasApiKey: (j['has_api_key'] as bool?) ?? false,
      systemPromptExtra: (j['system_prompt_extra'] as String?) ?? '',
      enableErrorRecovery: (j['enable_error_recovery'] as bool?) ?? true,
      maxRecoveryAttempts: (j['max_recovery_attempts'] as num?)?.toInt() ?? 3,
      configPath: j['config_path'] as String?,
    );
  }

  Map<String, dynamic> toJson() => {
        'enabled': enabled,
        'provider_name': providerName,
        'base_url': baseUrl,
        'model': model,
        'api_key': apiKey,
        'has_api_key': hasApiKey,
        'system_prompt_extra': systemPromptExtra,
        'enable_error_recovery': enableErrorRecovery,
        'max_recovery_attempts': maxRecoveryAttempts,
      };
}

class AiPointHintModel {
  final String label;
  final double x;
  final double y;
  final String note;

  const AiPointHintModel({
    required this.label,
    required this.x,
    required this.y,
    required this.note,
  });

  factory AiPointHintModel.fromJson(Map<String, dynamic> j) {
    return AiPointHintModel(
      label: (j['label'] as String?) ?? '',
      x: (j['x'] as num?)?.toDouble() ?? 0.0,
      y: (j['y'] as num?)?.toDouble() ?? 0.0,
      note: (j['note'] as String?) ?? '',
    );
  }
}

class AiAnalyzeScreenResultModel {
  final String model;
  final String detectedScreen;
  final String answer;
  final List<AiPointHintModel> suggestedPoints;
  final int elapsedMs;

  const AiAnalyzeScreenResultModel({
    required this.model,
    required this.detectedScreen,
    required this.answer,
    required this.suggestedPoints,
    required this.elapsedMs,
  });

  factory AiAnalyzeScreenResultModel.fromJson(Map<String, dynamic> j) {
    final pts = (j['suggested_points'] as List<dynamic>? ?? const [])
        .whereType<Map<String, dynamic>>()
        .map(AiPointHintModel.fromJson)
        .toList();
    return AiAnalyzeScreenResultModel(
      model: (j['model'] as String?) ?? '',
      detectedScreen: (j['detected_screen'] as String?) ?? 'unknown',
      answer: (j['answer'] as String?) ?? '',
      suggestedPoints: pts,
      elapsedMs: (j['elapsed_ms'] as num?)?.toInt() ?? 0,
    );
  }
}

class AiBoxAdvisorResultModel {
  final String model;
  final String answer;
  final int inventoryCount;
  final int secondArchiveCount;
  final int elapsedMs;

  const AiBoxAdvisorResultModel({
    required this.model,
    required this.answer,
    required this.inventoryCount,
    required this.secondArchiveCount,
    required this.elapsedMs,
  });

  factory AiBoxAdvisorResultModel.fromJson(Map<String, dynamic> j) {
    return AiBoxAdvisorResultModel(
      model: (j['model'] as String?) ?? '',
      answer: (j['answer'] as String?) ?? '',
      inventoryCount: (j['inventory_count'] as num?)?.toInt() ?? 0,
      secondArchiveCount: (j['second_archive_count'] as num?)?.toInt() ?? 0,
      elapsedMs: (j['elapsed_ms'] as num?)?.toInt() ?? 0,
    );
  }
}

class RuntimeLogEntryModel {
  final int id;
  final int timestampMs;
  final String level; // DEBUG | INFO | WARN | ERROR
  final String category; // daemon | nav | filter | scan | vision | device | ai | rpc
  final String message;

  const RuntimeLogEntryModel({
    required this.id,
    required this.timestampMs,
    required this.level,
    required this.category,
    required this.message,
  });

  factory RuntimeLogEntryModel.fromJson(Map<String, dynamic> j) {
    return RuntimeLogEntryModel(
      id: (j['id'] as num?)?.toInt() ?? 0,
      timestampMs: (j['timestamp_ms'] as num?)?.toInt() ?? 0,
      level: ((j['level'] as String?) ?? 'INFO').toUpperCase(),
      category: (j['category'] as String?) ?? 'daemon',
      message: (j['message'] as String?) ?? '',
    );
  }

  String formattedTime() {
    final dt = DateTime.fromMillisecondsSinceEpoch(timestampMs);
    final h = dt.hour.toString().padLeft(2, '0');
    final m = dt.minute.toString().padLeft(2, '0');
    final s = dt.second.toString().padLeft(2, '0');
    final ms = dt.millisecond.toString().padLeft(3, '0');
    return '$h:$m:$s.$ms';
  }

  String formattedLine() => '${formattedTime()} [$level] [$category] $message';
}

// ============================================================================
// FEAT-FGO-15: Duplicate Statistics Models
// ============================================================================

class DuplicateStatItemModel {
  final String assetId;
  final String displayName;
  final String category;
  final int rarity;
  final int inventoryCount;
  final int secondArchiveCount;
  final int totalCount;
  final int lockedCount;
  final int unlockedCount;
  final int inventoryUnlockedCount;
  final int secondArchiveUnlockedCount;
  final int lockedMlbCount;
  final int retentionTarget;
  final int lockCandidates;
  final int sellCandidates;
  final bool anomalyBelowTargetUnprotected;
  final bool anomalyAllUnlocked;
  final bool hardProtected;
  final String? protectionReason;
  final bool reconciled;
  final String? iconPath;
  final String? faceUrl;

  const DuplicateStatItemModel({
    required this.assetId,
    required this.displayName,
    required this.category,
    required this.rarity,
    required this.inventoryCount,
    required this.secondArchiveCount,
    required this.totalCount,
    required this.lockedCount,
    required this.unlockedCount,
    required this.inventoryUnlockedCount,
    required this.secondArchiveUnlockedCount,
    required this.lockedMlbCount,
    required this.retentionTarget,
    required this.lockCandidates,
    required this.sellCandidates,
    required this.anomalyBelowTargetUnprotected,
    required this.anomalyAllUnlocked,
    required this.hardProtected,
    this.protectionReason,
    required this.reconciled,
    this.iconPath,
    this.faceUrl,
  });

  factory DuplicateStatItemModel.fromJson(Map<String, dynamic> j) {
    return DuplicateStatItemModel(
      assetId: (j['asset_id'] as String?) ?? '',
      displayName: (j['display_name'] as String?) ?? '',
      category: (j['asset_category'] as String?) ?? 'servant',
      rarity: (j['rarity'] as num?)?.toInt() ?? 0,
      inventoryCount: (j['inventory_count'] as num?)?.toInt() ?? 0,
      secondArchiveCount: (j['second_archive_count'] as num?)?.toInt() ?? 0,
      totalCount: (j['total_count'] as num?)?.toInt() ?? 0,
      lockedCount: (j['locked_count'] as num?)?.toInt() ?? 0,
      unlockedCount: (j['unlocked_count'] as num?)?.toInt() ?? 0,
      inventoryUnlockedCount: (j['inventory_unlocked_count'] as num?)?.toInt() ?? 0,
      secondArchiveUnlockedCount: (j['second_archive_unlocked_count'] as num?)?.toInt() ?? 0,
      lockedMlbCount: (j['locked_mlb_count'] as num?)?.toInt() ?? 0,
      retentionTarget: (j['retention_target'] as num?)?.toInt() ?? 5,
      lockCandidates: (j['lock_candidates'] as num?)?.toInt() ?? 0,
      sellCandidates: (j['sell_candidates'] as num?)?.toInt() ?? 0,
      anomalyBelowTargetUnprotected: (j['anomaly_below_target_unprotected'] as bool?) ?? false,
      anomalyAllUnlocked: (j['anomaly_all_unlocked'] as bool?) ?? false,
      hardProtected: (j['hard_protected'] as bool?) ?? false,
      protectionReason: j['protection_reason'] as String?,
      reconciled: (j['reconciled'] as bool?) ?? true,
      iconPath: j['icon_path'] as String?,
      faceUrl: j['face_url'] as String?,
    );
  }
}

class DuplicateStatsReportModel {
  final int servantKeepTarget;
  final int ceKeepTarget;
  final int ccKeepTarget;
  final int totalUniqueAssets;
  final int totalCardsCounted;
  final int totalLocked;
  final int totalUnlocked;
  final int totalLockCandidates;
  final int totalSellCandidates;
  final int anomalyBelowTargetCount;
  final int anomalyAllUnlockedCount;
  final int unknownSkippedCount;
  final String? outputJsonPath;
  final String? outputCsvPath;
  final List<DuplicateStatItemModel> items;

  const DuplicateStatsReportModel({
    required this.servantKeepTarget,
    required this.ceKeepTarget,
    required this.ccKeepTarget,
    required this.totalUniqueAssets,
    required this.totalCardsCounted,
    required this.totalLocked,
    required this.totalUnlocked,
    required this.totalLockCandidates,
    required this.totalSellCandidates,
    required this.anomalyBelowTargetCount,
    required this.anomalyAllUnlockedCount,
    required this.unknownSkippedCount,
    this.outputJsonPath,
    this.outputCsvPath,
    required this.items,
  });

  factory DuplicateStatsReportModel.fromJson(Map<String, dynamic> j) {
    final rawItems = (j['items'] as List<dynamic>? ?? const [])
        .whereType<Map<String, dynamic>>()
        .map(DuplicateStatItemModel.fromJson)
        .toList();
    return DuplicateStatsReportModel(
      servantKeepTarget: (j['servant_keep_target'] as num?)?.toInt() ?? 5,
      ceKeepTarget: (j['ce_keep_target'] as num?)?.toInt() ?? 5,
      ccKeepTarget: (j['cc_keep_target'] as num?)?.toInt() ?? 1,
      totalUniqueAssets: (j['total_unique_assets'] as num?)?.toInt() ?? rawItems.length,
      totalCardsCounted: (j['total_cards_counted'] as num?)?.toInt() ?? 0,
      totalLocked: (j['total_locked'] as num?)?.toInt() ?? 0,
      totalUnlocked: (j['total_unlocked'] as num?)?.toInt() ?? 0,
      totalLockCandidates: (j['total_lock_candidates'] as num?)?.toInt() ?? 0,
      totalSellCandidates: (j['total_sell_candidates'] as num?)?.toInt() ?? 0,
      anomalyBelowTargetCount: (j['anomaly_below_target_count'] as num?)?.toInt() ?? 0,
      anomalyAllUnlockedCount: (j['anomaly_all_unlocked_count'] as num?)?.toInt() ?? 0,
      unknownSkippedCount: (j['unknown_skipped_count'] as num?)?.toInt() ?? 0,
      outputJsonPath: j['output_json_path'] as String?,
      outputCsvPath: j['output_csv_path'] as String?,
      items: rawItems,
    );
  }
}

// ============================================================================
// FEAT-FGO-16: Auto-Lock Result Models
// ============================================================================

class AutoLockSlotActionModel {
  final int page;
  final int row;
  final int col;
  final String assetId;
  final String displayName;
  final double confidence;
  final double margin;
  final double lockScore;
  final bool executed;

  const AutoLockSlotActionModel({
    required this.page,
    required this.row,
    required this.col,
    required this.assetId,
    required this.displayName,
    required this.confidence,
    required this.margin,
    required this.lockScore,
    required this.executed,
  });

  factory AutoLockSlotActionModel.fromJson(Map<String, dynamic> j) {
    return AutoLockSlotActionModel(
      page: (j['page'] as num?)?.toInt() ?? 1,
      row: (j['row'] as num?)?.toInt() ?? 0,
      col: (j['col'] as num?)?.toInt() ?? 0,
      assetId: (j['asset_id'] as String?) ?? '',
      displayName: (j['display_name'] as String?) ?? '',
      confidence: (j['confidence'] as num?)?.toDouble() ?? 0.0,
      margin: (j['margin'] as num?)?.toDouble() ?? 0.0,
      lockScore: (j['lock_score'] as num?)?.toDouble() ?? 0.0,
      executed: (j['executed'] as bool?) ?? false,
    );
  }
}

class AutoLockResultModel {
  final String containerId;
  final String assetCategory;
  final bool dryRun;
  final int pagesScanned;
  final int plannedLockCount;
  final int executedLockCount;
  final int skippedLockedCount;
  final int skippedLowConfidenceCount;
  final int skippedNoCardFrameCount;
  final String? beforeScreenshotPath;
  final String? afterScreenshotPath;
  final int elapsedMs;
  final List<AutoLockSlotActionModel> actions;

  const AutoLockResultModel({
    required this.containerId,
    required this.assetCategory,
    required this.dryRun,
    required this.pagesScanned,
    required this.plannedLockCount,
    required this.executedLockCount,
    required this.skippedLockedCount,
    required this.skippedLowConfidenceCount,
    required this.skippedNoCardFrameCount,
    this.beforeScreenshotPath,
    this.afterScreenshotPath,
    required this.elapsedMs,
    required this.actions,
  });

  factory AutoLockResultModel.fromJson(Map<String, dynamic> j) {
    final acts = (j['actions'] as List<dynamic>? ?? const [])
        .whereType<Map<String, dynamic>>()
        .map(AutoLockSlotActionModel.fromJson)
        .toList();
    return AutoLockResultModel(
      containerId: (j['container_id'] as String?) ?? 'inventory',
      assetCategory: (j['asset_category'] as String?) ?? 'servant',
      dryRun: (j['dry_run'] as bool?) ?? true,
      pagesScanned: (j['pages_scanned'] as num?)?.toInt() ?? 0,
      plannedLockCount: (j['planned_lock_count'] as num?)?.toInt() ?? 0,
      executedLockCount: (j['executed_lock_count'] as num?)?.toInt() ?? 0,
      skippedLockedCount: (j['skipped_locked_count'] as num?)?.toInt() ?? 0,
      skippedLowConfidenceCount: (j['skipped_low_confidence_count'] as num?)?.toInt() ?? 0,
      skippedNoCardFrameCount: (j['skipped_no_card_frame_count'] as num?)?.toInt() ?? 0,
      beforeScreenshotPath: j['before_screenshot_path'] as String?,
      afterScreenshotPath: j['after_screenshot_path'] as String?,
      elapsedMs: (j['elapsed_ms'] as num?)?.toInt() ?? 0,
      actions: acts,
    );
  }
}

// ============================================================================
// FEAT-CORE-07: Automation Task Script Models
// ============================================================================

class ScriptSummaryModel {
  final String id;
  final String name;
  final String version;
  final String gameId;
  final String description;
  final int stepCount;
  final bool builtin;
  final int updatedAtMs;
  final String filePath;

  const ScriptSummaryModel({
    required this.id,
    required this.name,
    required this.version,
    required this.gameId,
    required this.description,
    required this.stepCount,
    required this.builtin,
    required this.updatedAtMs,
    required this.filePath,
  });

  factory ScriptSummaryModel.fromJson(Map<String, dynamic> j) {
    return ScriptSummaryModel(
      id: (j['id'] as String?) ?? '',
      name: (j['name'] as String?) ?? '',
      version: (j['version'] as String?) ?? '1.0.0',
      gameId: (j['game_id'] as String?) ?? 'game-fgo-cn',
      description: (j['description'] as String?) ?? '',
      stepCount: (j['step_count'] as num?)?.toInt() ?? 0,
      builtin: (j['builtin'] as bool?) ?? false,
      updatedAtMs: (j['updated_at_ms'] as num?)?.toInt() ?? 0,
      filePath: (j['file_path'] as String?) ?? '',
    );
  }
}

class ScriptValidationIssueModel {
  final String severity;
  final int? stepIndex;
  final String code;
  final String message;

  const ScriptValidationIssueModel({
    required this.severity,
    this.stepIndex,
    required this.code,
    required this.message,
  });

  factory ScriptValidationIssueModel.fromJson(Map<String, dynamic> j) {
    return ScriptValidationIssueModel(
      severity: (j['severity'] as String?) ?? 'error',
      stepIndex: (j['step_index'] as num?)?.toInt(),
      code: (j['code'] as String?) ?? '',
      message: (j['message'] as String?) ?? '',
    );
  }
}

class ScriptValidateResultModel {
  final bool valid;
  final String schemaVersion;
  final int stepCount;
  final bool requiresWriteConfirmation;
  final List<ScriptValidationIssueModel> issues;

  const ScriptValidateResultModel({
    required this.valid,
    required this.schemaVersion,
    required this.stepCount,
    required this.requiresWriteConfirmation,
    required this.issues,
  });

  factory ScriptValidateResultModel.fromJson(Map<String, dynamic> j) {
    final iss = (j['issues'] as List<dynamic>? ?? const [])
        .whereType<Map<String, dynamic>>()
        .map(ScriptValidationIssueModel.fromJson)
        .toList();
    return ScriptValidateResultModel(
      valid: (j['valid'] as bool?) ?? false,
      schemaVersion: (j['schema_version'] as String?) ?? '',
      stepCount: (j['step_count'] as num?)?.toInt() ?? 0,
      requiresWriteConfirmation: (j['requires_write_confirmation'] as bool?) ?? false,
      issues: iss,
    );
  }
}

class ScriptStepOutcomeModel {
  final int stepIndex;
  final String stepKind;
  final String label;
  final String status;
  final String detail;
  final int elapsedMs;

  const ScriptStepOutcomeModel({
    required this.stepIndex,
    required this.stepKind,
    required this.label,
    required this.status,
    required this.detail,
    required this.elapsedMs,
  });

  factory ScriptStepOutcomeModel.fromJson(Map<String, dynamic> j) {
    return ScriptStepOutcomeModel(
      stepIndex: (j['step_index'] as num?)?.toInt() ?? 0,
      stepKind: (j['step_kind'] as String?) ?? '',
      label: (j['label'] as String?) ?? '',
      status: (j['status'] as String?) ?? '',
      detail: (j['detail'] as String?) ?? '',
      elapsedMs: (j['elapsed_ms'] as num?)?.toInt() ?? 0,
    );
  }
}

class ScriptRunResultModel {
  final String scriptId;
  final String scriptName;
  final bool dryRun;
  final bool succeeded;
  final int elapsedMs;
  final List<ScriptStepOutcomeModel> steps;

  const ScriptRunResultModel({
    required this.scriptId,
    required this.scriptName,
    required this.dryRun,
    required this.succeeded,
    required this.elapsedMs,
    required this.steps,
  });

  factory ScriptRunResultModel.fromJson(Map<String, dynamic> j) {
    final st = (j['steps'] as List<dynamic>? ?? const [])
        .whereType<Map<String, dynamic>>()
        .map(ScriptStepOutcomeModel.fromJson)
        .toList();
    return ScriptRunResultModel(
      scriptId: (j['script_id'] as String?) ?? '',
      scriptName: (j['script_name'] as String?) ?? '',
      dryRun: (j['dry_run'] as bool?) ?? true,
      succeeded: (j['succeeded'] as bool?) ?? false,
      elapsedMs: (j['elapsed_ms'] as num?)?.toInt() ?? 0,
      steps: st,
    );
  }
}

class ScriptRectModel {
  final double x;
  final double y;
  final double width;
  final double height;

  const ScriptRectModel({
    required this.x,
    required this.y,
    required this.width,
    required this.height,
  });

  factory ScriptRectModel.fromJson(Map<String, dynamic> j) {
    return ScriptRectModel(
      x: (j['x'] as num?)?.toDouble() ?? 0.0,
      y: (j['y'] as num?)?.toDouble() ?? 0.0,
      width: (j['width'] as num?)?.toDouble() ?? 32.0,
      height: (j['height'] as num?)?.toDouble() ?? 32.0,
    );
  }

  Map<String, dynamic> toJson() => {
        'x': x,
        'y': y,
        'width': width,
        'height': height,
      };

  bool containsPoint(double px, double py) =>
      px >= x && px <= x + width && py >= y && py <= y + height;
}

class ScriptForbiddenZoneModel {
  final String id;
  final String label;
  final ScriptRectModel rect;

  const ScriptForbiddenZoneModel({
    required this.id,
    required this.label,
    required this.rect,
  });

  factory ScriptForbiddenZoneModel.fromJson(Map<String, dynamic> j) {
    return ScriptForbiddenZoneModel(
      id: (j['id'] as String?) ?? '',
      label: (j['label'] as String?) ?? '',
      rect: ScriptRectModel.fromJson(
        (j['rect'] as Map<String, dynamic>?) ?? const {},
      ),
    );
  }
}

class ExtractedElementCandidateModel {
  final String candidateId;
  final String kind;
  final String suggestedUsage;
  final String suggestedLabel;
  final ScriptRectModel rect;
  final ScriptRectModel searchRect;
  final double confidence;
  final bool glyphValid;
  final double recommendedMinScore;
  final bool isGoldActive;
  final bool buttonEnabled;
  final bool hasRedDot;
  final bool hasDiamondIcon;
  final String cropPngPath;
  final String? forbiddenZoneId;
  final String? forbiddenReason;

  const ExtractedElementCandidateModel({
    required this.candidateId,
    required this.kind,
    required this.suggestedUsage,
    required this.suggestedLabel,
    required this.rect,
    required this.searchRect,
    required this.confidence,
    required this.glyphValid,
    required this.recommendedMinScore,
    required this.isGoldActive,
    required this.buttonEnabled,
    required this.hasRedDot,
    required this.hasDiamondIcon,
    required this.cropPngPath,
    this.forbiddenZoneId,
    this.forbiddenReason,
  });

  factory ExtractedElementCandidateModel.fromJson(Map<String, dynamic> j) {
    return ExtractedElementCandidateModel(
      candidateId: (j['candidate_id'] as String?) ?? '',
      kind: (j['kind'] as String?) ?? 'button',
      suggestedUsage: (j['suggested_usage'] as String?) ?? 'both',
      suggestedLabel: (j['suggested_label'] as String?) ?? '',
      rect: ScriptRectModel.fromJson(
        (j['rect'] as Map<String, dynamic>?) ?? const {},
      ),
      searchRect: ScriptRectModel.fromJson(
        (j['search_rect'] as Map<String, dynamic>?) ?? const {},
      ),
      confidence: (j['confidence'] as num?)?.toDouble() ?? 0.0,
      glyphValid: (j['glyph_valid'] as bool?) ?? false,
      recommendedMinScore:
          (j['recommended_min_score'] as num?)?.toDouble() ?? 0.62,
      isGoldActive: (j['is_gold_active'] as bool?) ?? false,
      buttonEnabled: (j['button_enabled'] as bool?) ?? false,
      hasRedDot: (j['has_red_dot'] as bool?) ?? false,
      hasDiamondIcon: (j['has_diamond_icon'] as bool?) ?? false,
      cropPngPath: (j['crop_png_path'] as String?) ?? '',
      forbiddenZoneId: j['forbidden_zone_id'] as String?,
      forbiddenReason: j['forbidden_reason'] as String?,
    );
  }
}

class ScriptCaptureExtractResultModel {
  final String captureId;
  final String gameId;
  final String imagePath;
  final String transport;
  final int width;
  final int height;
  final List<ExtractedElementCandidateModel> candidates;
  final List<ScriptForbiddenZoneModel> forbiddenZones;

  const ScriptCaptureExtractResultModel({
    required this.captureId,
    required this.gameId,
    required this.imagePath,
    required this.transport,
    required this.width,
    required this.height,
    required this.candidates,
    required this.forbiddenZones,
  });

  factory ScriptCaptureExtractResultModel.fromJson(Map<String, dynamic> j) {
    final cands = (j['candidates'] as List<dynamic>? ?? const [])
        .whereType<Map<String, dynamic>>()
        .map(ExtractedElementCandidateModel.fromJson)
        .toList();
    final zones = (j['forbidden_zones'] as List<dynamic>? ?? const [])
        .whereType<Map<String, dynamic>>()
        .map(ScriptForbiddenZoneModel.fromJson)
        .toList();
    return ScriptCaptureExtractResultModel(
      captureId: (j['capture_id'] as String?) ?? '',
      gameId: (j['game_id'] as String?) ?? 'game-fgo-cn',
      imagePath: (j['image_path'] as String?) ?? '',
      transport: (j['transport'] as String?) ?? '',
      width: (j['width'] as num?)?.toInt() ?? 1920,
      height: (j['height'] as num?)?.toInt() ?? 1080,
      candidates: cands,
      forbiddenZones: zones,
    );
  }
}

class ScriptElementAssetModel {
  final String id;
  final String name;
  final String gameId;
  final String kind;
  final ScriptRectModel rect;
  final ScriptRectModel searchRect;
  final double minScore;
  final String pngPath;
  final String relativePngPath;
  final bool glyphValid;
  final bool isGoldActive;
  final bool hasRedDot;
  final bool hasDiamondIcon;
  final bool inForbiddenZone;
  final String? forbiddenZoneId;
  final int updatedAtMs;

  const ScriptElementAssetModel({
    required this.id,
    required this.name,
    required this.gameId,
    required this.kind,
    required this.rect,
    required this.searchRect,
    required this.minScore,
    required this.pngPath,
    required this.relativePngPath,
    required this.glyphValid,
    required this.isGoldActive,
    required this.hasRedDot,
    required this.hasDiamondIcon,
    required this.inForbiddenZone,
    this.forbiddenZoneId,
    required this.updatedAtMs,
  });

  factory ScriptElementAssetModel.fromJson(Map<String, dynamic> j) {
    return ScriptElementAssetModel(
      id: (j['id'] as String?) ?? '',
      name: (j['name'] as String?) ?? '',
      gameId: (j['game_id'] as String?) ?? 'game-fgo-cn',
      kind: (j['kind'] as String?) ?? 'button',
      rect: ScriptRectModel.fromJson(
        (j['rect'] as Map<String, dynamic>?) ?? const {},
      ),
      searchRect: ScriptRectModel.fromJson(
        (j['search_rect'] as Map<String, dynamic>?) ?? const {},
      ),
      minScore: (j['min_score'] as num?)?.toDouble() ?? 0.62,
      pngPath: (j['png_path'] as String?) ?? '',
      relativePngPath: (j['relative_png_path'] as String?) ?? '',
      glyphValid: (j['glyph_valid'] as bool?) ?? false,
      isGoldActive: (j['is_gold_active'] as bool?) ?? false,
      hasRedDot: (j['has_red_dot'] as bool?) ?? false,
      hasDiamondIcon: (j['has_diamond_icon'] as bool?) ?? false,
      inForbiddenZone: (j['in_forbidden_zone'] as bool?) ?? false,
      forbiddenZoneId: j['forbidden_zone_id'] as String?,
      updatedAtMs: (j['updated_at_ms'] as num?)?.toInt() ?? 0,
    );
  }

  Map<String, dynamic> toScriptElementJson() => {
        'id': id,
        'name': name,
        'game_id': gameId,
        'kind': kind,
        'rect': rect.toJson(),
        'search_rect': searchRect.toJson(),
        'min_score': minScore,
        if (relativePngPath.isNotEmpty) 'relative_png_path': relativePngPath,
        'in_forbidden_zone': inForbiddenZone,
        'updated_at_ms': updatedAtMs,
      };
}

class ScriptRecentCaptureModel {
  final String fileName;
  final String gameId;
  final String imagePath;
  final int updatedAtMs;

  const ScriptRecentCaptureModel({
    required this.fileName,
    required this.gameId,
    required this.imagePath,
    required this.updatedAtMs,
  });

  factory ScriptRecentCaptureModel.fromJson(Map<String, dynamic> j) {
    return ScriptRecentCaptureModel(
      fileName: (j['file_name'] as String?) ?? '',
      gameId: (j['game_id'] as String?) ?? 'game-fgo-cn',
      imagePath: (j['image_path'] as String?) ?? '',
      updatedAtMs: (j['updated_at_ms'] as num?)?.toInt() ?? 0,
    );
  }
}

class ScriptExportBundleResultModel {
  final String outputPath;
  final int embeddedElementCount;
  final int bytesWritten;

  const ScriptExportBundleResultModel({
    required this.outputPath,
    required this.embeddedElementCount,
    required this.bytesWritten,
  });

  factory ScriptExportBundleResultModel.fromJson(Map<String, dynamic> j) {
    return ScriptExportBundleResultModel(
      outputPath: (j['output_path'] as String?) ?? '',
      embeddedElementCount: (j['embedded_element_count'] as num?)?.toInt() ?? 0,
      bytesWritten: (j['bytes_written'] as num?)?.toInt() ?? 0,
    );
  }
}

class ScriptImportBundleResultModel {
  final Map<String, dynamic> scriptJson;
  final int importedElementCount;
  final ScriptSummaryModel? savedSummary;

  const ScriptImportBundleResultModel({
    required this.scriptJson,
    required this.importedElementCount,
    this.savedSummary,
  });

  factory ScriptImportBundleResultModel.fromJson(Map<String, dynamic> j) {
    final savedRaw = j['saved_summary'];
    return ScriptImportBundleResultModel(
      scriptJson:
          (j['script_json'] as Map<String, dynamic>?) ?? <String, dynamic>{},
      importedElementCount: (j['imported_element_count'] as num?)?.toInt() ?? 0,
      savedSummary: savedRaw is Map<String, dynamic>
          ? ScriptSummaryModel.fromJson(savedRaw)
          : null,
    );
  }
}

// ============================================================================
// FEAT-CORE-03 / FEAT-CORE-05 / FEAT-FGO-04..14 Models
// ============================================================================

class AccountProfileModel {
  final String accountProfileId;
  final String displayName;
  final String gameId;
  final String deviceDriver;
  final String deviceUri;
  final Map<String, dynamic> pluginConfigs;

  const AccountProfileModel({
    required this.accountProfileId,
    required this.displayName,
    required this.gameId,
    required this.deviceDriver,
    required this.deviceUri,
    this.pluginConfigs = const {},
  });

  factory AccountProfileModel.fromJson(Map<String, dynamic> j) {
    return AccountProfileModel(
      accountProfileId: (j['account_profile_id'] as String?) ?? 'acc-main',
      displayName: (j['display_name'] as String?) ?? '默认账号',
      gameId: (j['game_id'] as String?) ?? 'game-fgo-cn',
      deviceDriver: (j['device_driver'] as String?) ?? 'mumu12',
      deviceUri: (j['device_uri'] as String?) ?? '',
      pluginConfigs:
          (j['plugin_configs_json'] as Map<String, dynamic>?) ?? const {},
    );
  }
}

class NotifyConfigModel {
  bool enableToast;
  bool enableWebhook;
  String webhookProvider;
  String webhookUrl;
  String telegramBotToken;
  String telegramChatId;
  bool notifyOnPanicStop;
  bool notifyOnHighTierPending;
  bool notifyOnCronCompleted;
  final String? configPath;

  NotifyConfigModel({
    this.enableToast = true,
    this.enableWebhook = false,
    this.webhookProvider = 'bark',
    this.webhookUrl = '',
    this.telegramBotToken = '',
    this.telegramChatId = '',
    this.notifyOnPanicStop = true,
    this.notifyOnHighTierPending = true,
    this.notifyOnCronCompleted = true,
    this.configPath,
  });

  factory NotifyConfigModel.fromJson(Map<String, dynamic> j) {
    return NotifyConfigModel(
      enableToast: (j['enable_toast'] as bool?) ?? true,
      enableWebhook: (j['enable_webhook'] as bool?) ?? false,
      webhookProvider: (j['webhook_provider'] as String?) ?? 'bark',
      webhookUrl: (j['webhook_url'] as String?) ?? '',
      telegramBotToken: (j['telegram_bot_token'] as String?) ?? '',
      telegramChatId: (j['telegram_chat_id'] as String?) ?? '',
      notifyOnPanicStop: (j['notify_on_panic_stop'] as bool?) ?? true,
      notifyOnHighTierPending:
          (j['notify_on_high_tier_pending'] as bool?) ?? true,
      notifyOnCronCompleted: (j['notify_on_cron_completed'] as bool?) ?? true,
      configPath: j['config_path'] as String?,
    );
  }

  Map<String, dynamic> toJson() => {
        'enable_toast': enableToast,
        'enable_webhook': enableWebhook,
        'webhook_provider': webhookProvider,
        'webhook_url': webhookUrl,
        'telegram_bot_token': telegramBotToken,
        'telegram_chat_id': telegramChatId,
        'notify_on_panic_stop': notifyOnPanicStop,
        'notify_on_high_tier_pending': notifyOnHighTierPending,
        'notify_on_cron_completed': notifyOnCronCompleted,
      };
}

class PlannedLowTierStepModel {
  final String pluginId;
  final String stepId;
  final String description;

  const PlannedLowTierStepModel({
    required this.pluginId,
    required this.stepId,
    required this.description,
  });

  factory PlannedLowTierStepModel.fromJson(Map<String, dynamic> j) {
    return PlannedLowTierStepModel(
      pluginId: (j['plugin_id'] as String?) ?? '',
      stepId: (j['step_id'] as String?) ?? '',
      description: (j['description'] as String?) ?? '',
    );
  }
}

class MaintenancePlanResultModel {
  final bool dualContainerFresh;
  final List<String> missingOrStaleContainers;
  final List<PlannedLowTierStepModel> lowTierSteps;
  final int proposedHighTierCount;
  final int newlyEnqueuedHighTierCount;
  final bool sellerBlockedByFreshnessGate;

  const MaintenancePlanResultModel({
    required this.dualContainerFresh,
    required this.missingOrStaleContainers,
    required this.lowTierSteps,
    required this.proposedHighTierCount,
    required this.newlyEnqueuedHighTierCount,
    required this.sellerBlockedByFreshnessGate,
  });

  factory MaintenancePlanResultModel.fromJson(Map<String, dynamic> j) {
    final missing = (j['missing_or_stale_containers'] as List<dynamic>? ??
            const [])
        .map((e) => e.toString())
        .toList();
    final low = (j['low_tier_steps'] as List<dynamic>? ?? const [])
        .whereType<Map<String, dynamic>>()
        .map(PlannedLowTierStepModel.fromJson)
        .toList();
    return MaintenancePlanResultModel(
      dualContainerFresh: (j['dual_container_fresh'] as bool?) ?? false,
      missingOrStaleContainers: missing,
      lowTierSteps: low,
      proposedHighTierCount:
          (j['proposed_high_tier_count'] as num?)?.toInt() ?? 0,
      newlyEnqueuedHighTierCount:
          (j['newly_enqueued_high_tier_count'] as num?)?.toInt() ?? 0,
      sellerBlockedByFreshnessGate:
          (j['seller_blocked_by_freshness_gate'] as bool?) ?? false,
    );
  }
}

class InstalledPluginModel {
  final String pluginId;
  final String name;
  final String version;
  final String gameId;
  final bool signatureVerified;

  const InstalledPluginModel({
    required this.pluginId,
    required this.name,
    required this.version,
    required this.gameId,
    required this.signatureVerified,
  });

  factory InstalledPluginModel.fromJson(Map<String, dynamic> j) {
    return InstalledPluginModel(
      pluginId: (j['plugin_id'] as String?) ?? '',
      name: (j['name'] as String?) ?? '',
      version: (j['version'] as String?) ?? '1.0.0',
      gameId: (j['game_id'] as String?) ?? 'game-fgo-cn',
      signatureVerified: (j['signature_verified'] as bool?) ?? false,
    );
  }
}

class MmAnchorProbeModel {
  final String key;
  final String labelZhTw;
  final String group;
  final double x;
  final double y;
  final double width;
  final double height;
  final bool redDotPresent;
  final double redDotRatio;
  final bool buttonEnabled;

  const MmAnchorProbeModel({
    required this.key,
    required this.labelZhTw,
    required this.group,
    required this.x,
    required this.y,
    required this.width,
    required this.height,
    required this.redDotPresent,
    required this.redDotRatio,
    required this.buttonEnabled,
  });

  factory MmAnchorProbeModel.fromJson(Map<String, dynamic> j) {
    return MmAnchorProbeModel(
      key: (j['key'] as String?) ?? '',
      labelZhTw: (j['label_zh_tw'] as String?) ?? '',
      group: (j['group'] as String?) ?? '',
      x: (j['x'] as num?)?.toDouble() ?? 0.0,
      y: (j['y'] as num?)?.toDouble() ?? 0.0,
      width: (j['width'] as num?)?.toDouble() ?? 0.0,
      height: (j['height'] as num?)?.toDouble() ?? 0.0,
      redDotPresent: (j['red_dot_present'] as bool?) ?? false,
      redDotRatio: (j['red_dot_ratio'] as num?)?.toDouble() ?? 0.0,
      buttonEnabled: (j['button_enabled'] as bool?) ?? false,
    );
  }
}

class MmInspectResultModel {
  final String source;
  final String transport;
  final int physicalWidth;
  final int physicalHeight;
  final String screenState;
  final String screenLabelZhTw;
  final bool bottomNavVisible;
  final bool modalBackdropDark;
  final bool anchorsCalibrated;
  final List<String> activeRedDotKeys;
  final List<MmAnchorProbeModel> anchorProbes;
  final String? rawImagePath;
  final String? overlayOutputPath;
  final List<RoiBoxModel> boxes;
  final int elapsedMs;

  const MmInspectResultModel({
    required this.source,
    required this.transport,
    required this.physicalWidth,
    required this.physicalHeight,
    required this.screenState,
    required this.screenLabelZhTw,
    required this.bottomNavVisible,
    required this.modalBackdropDark,
    required this.anchorsCalibrated,
    required this.activeRedDotKeys,
    required this.anchorProbes,
    required this.rawImagePath,
    required this.overlayOutputPath,
    required this.boxes,
    required this.elapsedMs,
  });

  factory MmInspectResultModel.fromJson(Map<String, dynamic> j) {
    return MmInspectResultModel(
      source: (j['source'] as String?) ?? '',
      transport: (j['transport'] as String?) ?? '',
      physicalWidth: (j['physical_width'] as num?)?.toInt() ?? 0,
      physicalHeight: (j['physical_height'] as num?)?.toInt() ?? 0,
      screenState: (j['screen_state'] as String?) ?? 'unknown',
      screenLabelZhTw: (j['screen_label_zh_tw'] as String?) ?? '未識別',
      bottomNavVisible: (j['bottom_nav_visible'] as bool?) ?? false,
      modalBackdropDark: (j['modal_backdrop_dark'] as bool?) ?? false,
      anchorsCalibrated: (j['anchors_calibrated'] as bool?) ?? false,
      activeRedDotKeys: (j['active_red_dot_keys'] as List<dynamic>? ?? const [])
          .map((e) => e.toString())
          .toList(),
      anchorProbes: (j['anchor_probes'] as List<dynamic>? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(MmAnchorProbeModel.fromJson)
          .toList(),
      rawImagePath: j['raw_image_path'] as String?,
      overlayOutputPath: j['overlay_output_path'] as String?,
      boxes: roiBoxesFromOverlays(j['overlays']),
      elapsedMs: (j['elapsed_ms'] as num?)?.toInt() ?? 0,
    );
  }
}

class MmAnchorProfileModel {
  final String configPath;
  final Map<String, dynamic> profileJson;
  final bool calibrated;
  final String serverRegion;
  final String locale;
  final int? worldId;
  final int anchorCount;
  final int forbiddenZoneCount;

  const MmAnchorProfileModel({
    required this.configPath,
    required this.profileJson,
    required this.calibrated,
    required this.serverRegion,
    required this.locale,
    required this.worldId,
    required this.anchorCount,
    required this.forbiddenZoneCount,
  });

  factory MmAnchorProfileModel.fromJson(Map<String, dynamic> j) {
    return MmAnchorProfileModel(
      configPath: (j['config_path'] as String?) ?? '',
      profileJson:
          (j['profile_json'] as Map<String, dynamic>?) ?? <String, dynamic>{},
      calibrated: (j['calibrated'] as bool?) ?? false,
      serverRegion: (j['server_region'] as String?) ?? 'global',
      locale: (j['locale'] as String?) ?? 'zh-TW',
      worldId: (j['world_id'] as num?)?.toInt(),
      anchorCount: (j['anchor_count'] as num?)?.toInt() ?? 0,
      forbiddenZoneCount: (j['forbidden_zone_count'] as num?)?.toInt() ?? 0,
    );
  }
}

class MmStageNoticeModel {
  final String message;
  final String? screenshotPath;

  const MmStageNoticeModel({
    required this.message,
    required this.screenshotPath,
  });

  factory MmStageNoticeModel.fromJson(Map<String, dynamic> j) {
    return MmStageNoticeModel(
      message: (j['message'] as String?) ?? '',
      screenshotPath: j['screenshot_path'] as String?,
    );
  }
}

class MmStageOutcomeModel {
  final String taskId;
  final String titleZhTw;
  final String status;
  final int plannedTaps;
  final int executedTaps;
  final int skippedDisabledTaps;
  final int blockedDiamondGuardTaps;
  final bool? redDotSeen;
  final String detail;
  final List<MmStageNoticeModel> notices;

  const MmStageOutcomeModel({
    required this.taskId,
    required this.titleZhTw,
    required this.status,
    required this.plannedTaps,
    required this.executedTaps,
    required this.skippedDisabledTaps,
    required this.blockedDiamondGuardTaps,
    required this.redDotSeen,
    required this.detail,
    this.notices = const [],
  });

  factory MmStageOutcomeModel.fromJson(Map<String, dynamic> j) {
    return MmStageOutcomeModel(
      taskId: (j['task_id'] as String?) ?? '',
      titleZhTw: (j['title_zh_tw'] as String?) ?? '',
      status: (j['status'] as String?) ?? '',
      plannedTaps: (j['planned_taps'] as num?)?.toInt() ?? 0,
      executedTaps: (j['executed_taps'] as num?)?.toInt() ?? 0,
      skippedDisabledTaps: (j['skipped_disabled_taps'] as num?)?.toInt() ?? 0,
      blockedDiamondGuardTaps:
          (j['blocked_diamond_guard_taps'] as num?)?.toInt() ?? 0,
      redDotSeen: j['red_dot_seen'] as bool?,
      detail: (j['detail'] as String?) ?? '',
      notices: (j['notices'] as List<dynamic>? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(MmStageNoticeModel.fromJson)
          .toList(),
    );
  }
}

class MmDailyHarvestResultModel {
  final String accountProfileId;
  final String gameId;
  final String deviceUri;
  final String serverRegion;
  final String locale;
  final bool dryRun;
  final bool anchorsCalibrated;
  final String initialScreenState;
  final String initialScreenLabelZhTw;
  final int totalStages;
  final int completedStages;
  final int skippedStages;
  final int totalPlannedTaps;
  final int totalExecutedTaps;
  final int diamondGuardBlocks;
  final String? beforeOverlayPath;
  final String? afterScreenshotPath;
  final int elapsedMs;
  final List<MmStageOutcomeModel> stages;

  const MmDailyHarvestResultModel({
    required this.accountProfileId,
    required this.gameId,
    required this.deviceUri,
    required this.serverRegion,
    required this.locale,
    required this.dryRun,
    required this.anchorsCalibrated,
    required this.initialScreenState,
    required this.initialScreenLabelZhTw,
    required this.totalStages,
    required this.completedStages,
    required this.skippedStages,
    required this.totalPlannedTaps,
    required this.totalExecutedTaps,
    required this.diamondGuardBlocks,
    required this.beforeOverlayPath,
    required this.afterScreenshotPath,
    required this.elapsedMs,
    required this.stages,
  });

  factory MmDailyHarvestResultModel.fromJson(Map<String, dynamic> j) {
    return MmDailyHarvestResultModel(
      accountProfileId: (j['account_profile_id'] as String?) ?? 'acc-main',
      gameId: (j['game_id'] as String?) ?? 'game-mementomori',
      deviceUri: (j['device_uri'] as String?) ?? '',
      serverRegion: (j['server_region'] as String?) ?? 'global',
      locale: (j['locale'] as String?) ?? 'zh-TW',
      dryRun: (j['dry_run'] as bool?) ?? true,
      anchorsCalibrated: (j['anchors_calibrated'] as bool?) ?? false,
      initialScreenState: (j['initial_screen_state'] as String?) ?? 'unknown',
      initialScreenLabelZhTw:
          (j['initial_screen_label_zh_tw'] as String?) ?? '未識別',
      totalStages: (j['total_stages'] as num?)?.toInt() ?? 0,
      completedStages: (j['completed_stages'] as num?)?.toInt() ?? 0,
      skippedStages: (j['skipped_stages'] as num?)?.toInt() ?? 0,
      totalPlannedTaps: (j['total_planned_taps'] as num?)?.toInt() ?? 0,
      totalExecutedTaps: (j['total_executed_taps'] as num?)?.toInt() ?? 0,
      diamondGuardBlocks: (j['diamond_guard_blocks'] as num?)?.toInt() ?? 0,
      beforeOverlayPath: j['before_overlay_path'] as String?,
      afterScreenshotPath: j['after_screenshot_path'] as String?,
      elapsedMs: (j['elapsed_ms'] as num?)?.toInt() ?? 0,
      stages: (j['stages'] as List<dynamic>? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(MmStageOutcomeModel.fromJson)
          .toList(),
    );
  }
}

class ToolkitAppStatusModel {
  final String id;
  final String name;
  final String packageName;
  final String category;
  final bool installed;
  final String? versionName;

  const ToolkitAppStatusModel({
    required this.id,
    required this.name,
    required this.packageName,
    required this.category,
    required this.installed,
    required this.versionName,
  });

  factory ToolkitAppStatusModel.fromJson(Map<String, dynamic> j) {
    return ToolkitAppStatusModel(
      id: (j['id'] as String?) ?? '',
      name: (j['name'] as String?) ?? '',
      packageName: (j['package_name'] as String?) ?? '',
      category: (j['category'] as String?) ?? '',
      installed: (j['installed'] as bool?) ?? false,
      versionName: j['version_name'] as String?,
    );
  }
}

class ToolkitHostProxyCandidateModel {
  final String hostPort;
  final int port;
  final String sourceLabel;
  final bool listening;

  const ToolkitHostProxyCandidateModel({
    required this.hostPort,
    required this.port,
    required this.sourceLabel,
    required this.listening,
  });

  factory ToolkitHostProxyCandidateModel.fromJson(Map<String, dynamic> j) {
    return ToolkitHostProxyCandidateModel(
      hostPort: (j['host_port'] as String?) ?? '',
      port: (j['port'] as num?)?.toInt() ?? 0,
      sourceLabel: (j['source_label'] as String?) ?? '',
      listening: (j['listening'] as bool?) ?? false,
    );
  }
}

class ToolkitProxyTestModel {
  final bool ok;
  final String deviceUri;
  final String adbSerial;
  final String emulatorKind;
  final String emulatorLabel;
  final String currentHttpProxy;
  final List<String> activeAdbReverseRules;
  final bool hostProxyReachable;
  final bool deviceProxyReachable;
  final String unityTunHint;
  final String detail;

  const ToolkitProxyTestModel({
    required this.ok,
    required this.deviceUri,
    required this.adbSerial,
    required this.emulatorKind,
    required this.emulatorLabel,
    required this.currentHttpProxy,
    required this.activeAdbReverseRules,
    required this.hostProxyReachable,
    required this.deviceProxyReachable,
    required this.unityTunHint,
    required this.detail,
  });

  factory ToolkitProxyTestModel.fromJson(Map<String, dynamic> j) {
    return ToolkitProxyTestModel(
      ok: (j['ok'] as bool?) ?? false,
      deviceUri: (j['device_uri'] as String?) ?? '',
      adbSerial: (j['adb_serial'] as String?) ?? '',
      emulatorKind: (j['emulator_kind'] as String?) ?? '',
      emulatorLabel: (j['emulator_label'] as String?) ?? '',
      currentHttpProxy: (j['current_http_proxy'] as String?) ?? '未設定',
      activeAdbReverseRules:
          (j['active_adb_reverse_rules'] as List<dynamic>? ?? const [])
              .map((e) => e.toString())
              .toList(),
      hostProxyReachable: (j['host_proxy_reachable'] as bool?) ?? false,
      deviceProxyReachable: (j['device_proxy_reachable'] as bool?) ?? false,
      unityTunHint: (j['unity_tun_hint'] as String?) ?? '',
      detail: (j['detail'] as String?) ?? '',
    );
  }
}

class ToolkitEnvStatusModel {
  final String deviceUri;
  final String adbSerial;
  final String emulatorKind;
  final String emulatorLabel;
  final String androidVersion;
  final String cpuAbi;
  final String displaySize;
  final String systemLocale;
  final String currentHttpProxy;
  final String? suggestedHostLanIp;
  final String? deviceGatewayIp;
  final List<ToolkitHostProxyCandidateModel> detectedHostProxies;
  final List<String> activeAdbReverseRules;
  final bool rootAvailable;
  final bool rootTproxyActive;
  final String? rootTproxyDetail;
  final bool gmsReady;
  final bool playStoreInstalled;
  final bool mementomoriInstalled;
  final bool fgoCnInstalled;
  final List<ToolkitAppStatusModel> apps;

  const ToolkitEnvStatusModel({
    required this.deviceUri,
    required this.adbSerial,
    this.emulatorKind = '',
    this.emulatorLabel = '',
    required this.androidVersion,
    required this.cpuAbi,
    required this.displaySize,
    required this.systemLocale,
    required this.currentHttpProxy,
    required this.suggestedHostLanIp,
    this.deviceGatewayIp,
    this.detectedHostProxies = const [],
    this.activeAdbReverseRules = const [],
    this.rootAvailable = false,
    this.rootTproxyActive = false,
    this.rootTproxyDetail,
    required this.gmsReady,
    required this.playStoreInstalled,
    required this.mementomoriInstalled,
    required this.fgoCnInstalled,
    required this.apps,
  });

  factory ToolkitEnvStatusModel.fromJson(Map<String, dynamic> j) {
    return ToolkitEnvStatusModel(
      deviceUri: (j['device_uri'] as String?) ?? '',
      adbSerial: (j['adb_serial'] as String?) ?? '',
      emulatorKind: (j['emulator_kind'] as String?) ?? '',
      emulatorLabel: (j['emulator_label'] as String?) ?? '',
      androidVersion: (j['android_version'] as String?) ?? '',
      cpuAbi: (j['cpu_abi'] as String?) ?? '',
      displaySize: (j['display_size'] as String?) ?? '',
      systemLocale: (j['system_locale'] as String?) ?? '',
      currentHttpProxy: (j['current_http_proxy'] as String?) ?? '未設定',
      suggestedHostLanIp: j['suggested_host_lan_ip'] as String?,
      deviceGatewayIp: j['device_gateway_ip'] as String?,
      detectedHostProxies:
          (j['detected_host_proxies'] as List<dynamic>? ?? const [])
              .whereType<Map<String, dynamic>>()
              .map(ToolkitHostProxyCandidateModel.fromJson)
              .toList(),
      activeAdbReverseRules:
          (j['active_adb_reverse_rules'] as List<dynamic>? ?? const [])
              .map((e) => e.toString())
              .toList(),
      rootAvailable: (j['root_available'] as bool?) ?? false,
      rootTproxyActive: (j['root_tproxy_active'] as bool?) ?? false,
      rootTproxyDetail: j['root_tproxy_detail'] as String?,
      gmsReady: (j['gms_ready'] as bool?) ?? false,
      playStoreInstalled: (j['play_store_installed'] as bool?) ?? false,
      mementomoriInstalled: (j['mementomori_installed'] as bool?) ?? false,
      fgoCnInstalled: (j['fgo_cn_installed'] as bool?) ?? false,
      apps: (j['apps'] as List<dynamic>? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(ToolkitAppStatusModel.fromJson)
          .toList(),
    );
  }
}

class ToolkitPresetModel {
  final String id;
  final String name;
  final String category;
  final String packageName;
  final String description;
  final String actionKind;
  final String? downloadUrl;
  final String? officialPageUrl;
  final bool requiresProxyHint;

  const ToolkitPresetModel({
    required this.id,
    required this.name,
    required this.category,
    required this.packageName,
    required this.description,
    required this.actionKind,
    required this.downloadUrl,
    required this.officialPageUrl,
    required this.requiresProxyHint,
  });

  factory ToolkitPresetModel.fromJson(Map<String, dynamic> j) {
    return ToolkitPresetModel(
      id: (j['id'] as String?) ?? '',
      name: (j['name'] as String?) ?? '',
      category: (j['category'] as String?) ?? '',
      packageName: (j['package_name'] as String?) ?? '',
      description: (j['description'] as String?) ?? '',
      actionKind: (j['action_kind'] as String?) ?? '',
      downloadUrl: j['download_url'] as String?,
      officialPageUrl: j['official_page_url'] as String?,
      requiresProxyHint: (j['requires_proxy_hint'] as bool?) ?? false,
    );
  }
}

class ToolkitInstallResultModel {
  final bool ok;
  final String deviceUri;
  final String adbSerial;
  final String sourceResolved;
  final String packageFormat;
  final int apkCount;
  final int obbCount;
  final String? sha256;
  final bool launched;
  final String message;
  final int elapsedMs;

  const ToolkitInstallResultModel({
    required this.ok,
    required this.deviceUri,
    required this.adbSerial,
    required this.sourceResolved,
    required this.packageFormat,
    required this.apkCount,
    required this.obbCount,
    required this.sha256,
    required this.launched,
    required this.message,
    required this.elapsedMs,
  });

  factory ToolkitInstallResultModel.fromJson(Map<String, dynamic> j) {
    return ToolkitInstallResultModel(
      ok: (j['ok'] as bool?) ?? false,
      deviceUri: (j['device_uri'] as String?) ?? '',
      adbSerial: (j['adb_serial'] as String?) ?? '',
      sourceResolved: (j['source_resolved'] as String?) ?? '',
      packageFormat: (j['package_format'] as String?) ?? '',
      apkCount: (j['apk_count'] as num?)?.toInt() ?? 0,
      obbCount: (j['obb_count'] as num?)?.toInt() ?? 0,
      sha256: j['sha256'] as String?,
      launched: (j['launched'] as bool?) ?? false,
      message: (j['message'] as String?) ?? '',
      elapsedMs: (j['elapsed_ms'] as num?)?.toInt() ?? 0,
    );
  }
}

class ToolkitStageStepModel {
  final String key;
  final String label;
  final String state;

  const ToolkitStageStepModel({
    required this.key,
    required this.label,
    required this.state,
  });

  factory ToolkitStageStepModel.fromJson(Map<String, dynamic> j) {
    return ToolkitStageStepModel(
      key: (j['key'] as String?) ?? '',
      label: (j['label'] as String?) ?? '',
      state: (j['state'] as String?) ?? 'pending',
    );
  }
}

class ToolkitProgressModel {
  final String taskLabel;
  final String deviceUri;
  final String stage;
  final String stageTitle;
  final int stageIndex;
  final int totalStages;
  final double overallProgress;
  final double? stageProgress;
  final String detail;
  final int? bytesDownloaded;
  final int? bytesTotal;
  final String status;
  final List<ToolkitStageStepModel> steps;
  final int updatedAtMs;

  const ToolkitProgressModel({
    required this.taskLabel,
    required this.deviceUri,
    required this.stage,
    required this.stageTitle,
    required this.stageIndex,
    required this.totalStages,
    required this.overallProgress,
    required this.stageProgress,
    required this.detail,
    required this.bytesDownloaded,
    required this.bytesTotal,
    required this.status,
    required this.steps,
    required this.updatedAtMs,
  });

  bool get isRunning => status == 'running';
  bool get isDone => status == 'done';
  bool get isFailed => status == 'failed';

  factory ToolkitProgressModel.fromJson(Map<String, dynamic> j) {
    return ToolkitProgressModel(
      taskLabel: (j['task_label'] as String?) ?? '',
      deviceUri: (j['device_uri'] as String?) ?? '',
      stage: (j['stage'] as String?) ?? '',
      stageTitle: (j['stage_title'] as String?) ?? '',
      stageIndex: (j['stage_index'] as num?)?.toInt() ?? 1,
      totalStages: (j['total_stages'] as num?)?.toInt() ?? 1,
      overallProgress: (j['overall_progress'] as num?)?.toDouble() ?? 0.0,
      stageProgress: (j['stage_progress'] as num?)?.toDouble(),
      detail: (j['detail'] as String?) ?? '',
      bytesDownloaded: (j['bytes_downloaded'] as num?)?.toInt(),
      bytesTotal: (j['bytes_total'] as num?)?.toInt(),
      status: (j['status'] as String?) ?? 'running',
      steps: (j['steps'] as List<dynamic>? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(ToolkitStageStepModel.fromJson)
          .toList(),
      updatedAtMs: (j['updated_at_ms'] as num?)?.toInt() ?? 0,
    );
  }
}

class ToolkitVpnAppProxyResultModel {
  final bool ok;
  final String deviceUri;
  final String adbSerial;
  final String appPackage;
  final String appName;
  final bool installedNow;
  final int reversePort;
  final String serverAddress;
  final bool configured;
  final String configMethod;
  final bool vpnConnected;
  final String scope;
  final String message;

  const ToolkitVpnAppProxyResultModel({
    required this.ok,
    required this.deviceUri,
    required this.adbSerial,
    required this.appPackage,
    required this.appName,
    required this.installedNow,
    required this.reversePort,
    required this.serverAddress,
    this.configured = false,
    this.configMethod = '',
    this.vpnConnected = false,
    this.scope = 'mm_and_gms',
    required this.message,
  });

  factory ToolkitVpnAppProxyResultModel.fromJson(Map<String, dynamic> j) {
    return ToolkitVpnAppProxyResultModel(
      ok: (j['ok'] as bool?) ?? false,
      deviceUri: (j['device_uri'] as String?) ?? '',
      adbSerial: (j['adb_serial'] as String?) ?? '',
      appPackage: (j['app_package'] as String?) ?? '',
      appName: (j['app_name'] as String?) ?? '',
      installedNow: (j['installed_now'] as bool?) ?? false,
      reversePort: (j['reverse_port'] as num?)?.toInt() ?? 0,
      serverAddress: (j['server_address'] as String?) ?? '127.0.0.1',
      configured: (j['configured'] as bool?) ?? false,
      configMethod: (j['config_method'] as String?) ?? '',
      vpnConnected: (j['vpn_connected'] as bool?) ?? false,
      scope: (j['scope'] as String?) ?? 'mm_and_gms',
      message: (j['message'] as String?) ?? '',
    );
  }
}

class ToolkitRootTproxyResultModel {
  final bool ok;
  final bool active;
  final bool rootAvailable;
  final String deviceUri;
  final String adbSerial;
  final String cpuAbi;
  final int? proxyPort;
  final String proxyProtocol;
  final String scope;
  final bool hijackDns;
  final List<String> matchedUids;
  final String message;

  const ToolkitRootTproxyResultModel({
    required this.ok,
    required this.active,
    required this.rootAvailable,
    required this.deviceUri,
    required this.adbSerial,
    required this.cpuAbi,
    required this.proxyPort,
    required this.proxyProtocol,
    required this.scope,
    required this.hijackDns,
    required this.matchedUids,
    required this.message,
  });

  factory ToolkitRootTproxyResultModel.fromJson(Map<String, dynamic> j) {
    return ToolkitRootTproxyResultModel(
      ok: (j['ok'] as bool?) ?? false,
      active: (j['active'] as bool?) ?? false,
      rootAvailable: (j['root_available'] as bool?) ?? false,
      deviceUri: (j['device_uri'] as String?) ?? '',
      adbSerial: (j['adb_serial'] as String?) ?? '',
      cpuAbi: (j['cpu_abi'] as String?) ?? '',
      proxyPort: (j['proxy_port'] as num?)?.toInt(),
      proxyProtocol: (j['proxy_protocol'] as String?) ?? 'http',
      scope: (j['scope'] as String?) ?? 'mm_and_gms',
      hijackDns: (j['hijack_dns'] as bool?) ?? true,
      matchedUids: (j['matched_uids'] as List<dynamic>? ?? const [])
          .map((e) => e.toString())
          .toList(),
      message: (j['message'] as String?) ?? '',
    );
  }
}

class LockAuditItemModel {
  final String assetId;
  final String? displayName;
  final int shopUnlocked;
  final int ledgerUnlocked;
  final int delta;

  const LockAuditItemModel({
    required this.assetId,
    required this.displayName,
    required this.shopUnlocked,
    required this.ledgerUnlocked,
    required this.delta,
  });

  factory LockAuditItemModel.fromJson(Map<String, dynamic> j) {
    return LockAuditItemModel(
      assetId: (j['asset_id'] as String?) ?? '',
      displayName: j['display_name'] as String?,
      shopUnlocked: (j['shop_unlocked'] as num?)?.toInt() ?? 0,
      ledgerUnlocked: (j['ledger_unlocked'] as num?)?.toInt() ?? 0,
      delta: (j['delta'] as num?)?.toInt() ?? 0,
    );
  }
}

class InventoryLockAuditResultModel {
  final String accountProfileId;
  final String deviceUri;
  final String containerId;
  final String assetCategory;
  final String? ledgerSnapshotId;
  final int? ledgerCapturedAtMs;
  final int steps;
  final int shopUnlockedTotal;
  final int shopSkippedMaterials;
  final int shopUnknownCount;
  final int shopLockedSeen;
  final int ledgerUnlockedTotal;
  final int ledgerLockedTotal;
  final bool reachedLockedBlock;
  final bool orderConsistent;
  final bool truncated;
  final List<LockAuditItemModel> items;
  final bool matches;
  final int elapsedMs;

  const InventoryLockAuditResultModel({
    required this.accountProfileId,
    required this.deviceUri,
    required this.containerId,
    required this.assetCategory,
    required this.ledgerSnapshotId,
    required this.ledgerCapturedAtMs,
    required this.steps,
    required this.shopUnlockedTotal,
    this.shopSkippedMaterials = 0,
    required this.shopUnknownCount,
    required this.shopLockedSeen,
    required this.ledgerUnlockedTotal,
    required this.ledgerLockedTotal,
    required this.reachedLockedBlock,
    required this.orderConsistent,
    required this.truncated,
    required this.items,
    required this.matches,
    required this.elapsedMs,
  });

  factory InventoryLockAuditResultModel.fromJson(Map<String, dynamic> j) {
    return InventoryLockAuditResultModel(
      accountProfileId: (j['account_profile_id'] as String?) ?? '',
      deviceUri: (j['device_uri'] as String?) ?? '',
      containerId: (j['container_id'] as String?) ?? 'inventory',
      assetCategory: (j['asset_category'] as String?) ?? '',
      ledgerSnapshotId: j['ledger_snapshot_id'] as String?,
      ledgerCapturedAtMs: (j['ledger_captured_at_ms'] as num?)?.toInt(),
      steps: (j['steps'] as num?)?.toInt() ?? 0,
      shopUnlockedTotal: (j['shop_unlocked_total'] as num?)?.toInt() ?? 0,
      shopSkippedMaterials:
          (j['shop_skipped_materials'] as num?)?.toInt() ?? 0,
      shopUnknownCount: (j['shop_unknown_count'] as num?)?.toInt() ?? 0,
      shopLockedSeen: (j['shop_locked_seen'] as num?)?.toInt() ?? 0,
      ledgerUnlockedTotal: (j['ledger_unlocked_total'] as num?)?.toInt() ?? 0,
      ledgerLockedTotal: (j['ledger_locked_total'] as num?)?.toInt() ?? 0,
      reachedLockedBlock: (j['reached_locked_block'] as bool?) ?? false,
      orderConsistent: (j['order_consistent'] as bool?) ?? false,
      truncated: (j['truncated'] as bool?) ?? false,
      items: (j['items'] as List<dynamic>? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(LockAuditItemModel.fromJson)
          .toList(),
      matches: (j['matches'] as bool?) ?? false,
      elapsedMs: (j['elapsed_ms'] as num?)?.toInt() ?? 0,
    );
  }
}

class FgoV2PlanSummaryModel {
  final String pluginId;
  final String title;
  final bool dryRun;
  final String summary;
  final List<String> safetyNotes;
  final Map<String, dynamic> rawPlan;

  const FgoV2PlanSummaryModel({
    required this.pluginId,
    required this.title,
    required this.dryRun,
    required this.summary,
    required this.safetyNotes,
    required this.rawPlan,
  });
}

class ConfigExportBundleModel {
  final String bundlePath;
  final String schemaVersion;
  final String sha256;
  final int accountCount;
  final int retentionPolicyCount;
  final int cronScheduleCount;
  final int customScriptCount;
  final bool includesMmAnchors;
  final bool secretsRedacted;

  const ConfigExportBundleModel({
    required this.bundlePath,
    required this.schemaVersion,
    required this.sha256,
    required this.accountCount,
    required this.retentionPolicyCount,
    required this.cronScheduleCount,
    required this.customScriptCount,
    required this.includesMmAnchors,
    required this.secretsRedacted,
  });

  factory ConfigExportBundleModel.fromJson(Map<String, dynamic> j) {
    return ConfigExportBundleModel(
      bundlePath: (j['bundle_path'] as String?) ?? '',
      schemaVersion: (j['schema_version'] as String?) ?? '',
      sha256: (j['sha256'] as String?) ?? '',
      accountCount: (j['account_count'] as num?)?.toInt() ?? 0,
      retentionPolicyCount:
          (j['retention_policy_count'] as num?)?.toInt() ?? 0,
      cronScheduleCount: (j['cron_schedule_count'] as num?)?.toInt() ?? 0,
      customScriptCount: (j['custom_script_count'] as num?)?.toInt() ?? 0,
      includesMmAnchors: (j['includes_mm_anchors'] as bool?) ?? false,
      secretsRedacted: (j['secrets_redacted'] as bool?) ?? true,
    );
  }
}

class ConfigImportBundleModel {
  final bool ok;
  final bool dryRun;
  final String bundlePath;
  final String sha256;
  final int accountsImported;
  final int retentionPoliciesImported;
  final int cronSchedulesImported;
  final int customScriptsImported;
  final bool mmAnchorsImported;
  final List<String> warnings;

  const ConfigImportBundleModel({
    required this.ok,
    required this.dryRun,
    required this.bundlePath,
    required this.sha256,
    required this.accountsImported,
    required this.retentionPoliciesImported,
    required this.cronSchedulesImported,
    required this.customScriptsImported,
    required this.mmAnchorsImported,
    required this.warnings,
  });

  factory ConfigImportBundleModel.fromJson(Map<String, dynamic> j) {
    return ConfigImportBundleModel(
      ok: (j['ok'] as bool?) ?? false,
      dryRun: (j['dry_run'] as bool?) ?? true,
      bundlePath: (j['bundle_path'] as String?) ?? '',
      sha256: (j['sha256'] as String?) ?? '',
      accountsImported: (j['accounts_imported'] as num?)?.toInt() ?? 0,
      retentionPoliciesImported:
          (j['retention_policies_imported'] as num?)?.toInt() ?? 0,
      cronSchedulesImported:
          (j['cron_schedules_imported'] as num?)?.toInt() ?? 0,
      customScriptsImported:
          (j['custom_scripts_imported'] as num?)?.toInt() ?? 0,
      mmAnchorsImported: (j['mm_anchors_imported'] as bool?) ?? false,
      warnings: (j['warnings'] as List<dynamic>? ?? const [])
          .map((e) => e.toString())
          .toList(),
    );
  }
}
