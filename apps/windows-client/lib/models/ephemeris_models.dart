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
