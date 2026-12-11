/// Core DTO models mirroring `core-ipc` and `core-ledger` JSON payloads.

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
}

class RoiBoxModel {
  final double x;
  final double y;
  final double width;
  final double height;
  final String label;
  final int colorArgb;
  final double confidence;

  const RoiBoxModel({
    required this.x,
    required this.y,
    required this.width,
    required this.height,
    required this.label,
    required this.colorArgb,
    required this.confidence,
  });
}

class AssetGalleryItem {
  final String assetId;
  final String displayName;
  final String category; // "servant" | "craft_essence"
  final int rarity;
  final int inventoryCount;
  final int secondArchiveCount;
  final bool hasLockedAnchor;
  final int? maxNpLevel;
  final int lockedMlbCount;
  final bool hardProtected;
  final List<String> clairvoyanceEvents;
  bool whitelistedForHighStarBurn;
  int keepMaxedN;
  int keepExtraM;

  AssetGalleryItem({
    required this.assetId,
    required this.displayName,
    required this.category,
    required this.rarity,
    required this.inventoryCount,
    required this.secondArchiveCount,
    required this.hasLockedAnchor,
    this.maxNpLevel,
    this.lockedMlbCount = 0,
    this.hardProtected = false,
    this.clairvoyanceEvents = const [],
    this.whitelistedForHighStarBurn = false,
    this.keepMaxedN = 2,
    this.keepExtraM = 0,
  });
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
}
