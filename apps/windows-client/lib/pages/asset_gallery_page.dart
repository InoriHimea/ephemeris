import 'package:flutter/material.dart';
import '../models/ephemeris_models.dart';
import '../services/daemon_service.dart';
import '../widgets/card_portrait_avatar.dart';

/// Real SQLite + `.ephpack` 3000+ card smooth `SliverGrid` Asset Gallery Dashboard (`T2-14`),
/// extended with `FEAT-FGO-15` dual-warehouse duplicate statistics reconciliation & export and
/// `FEAT-FGO-16` fail-closed on-demand auto-lock controls.
class AssetGalleryPage extends StatefulWidget {
  final DaemonService daemon;
  const AssetGalleryPage({super.key, required this.daemon});

  @override
  State<AssetGalleryPage> createState() => _AssetGalleryPageState();
}

class _AssetGalleryPageState extends State<AssetGalleryPage> {
  String _viewMode = 'gallery'; // 'gallery' | 'duplicates' | 'lock_audit'
  String _query = '';
  String _categoryFilter = 'all';
  bool _ownedOnly = false;

  // FEAT-FGO-15 / FEAT-FGO-16 controls
  int _servantKeep = 5;
  int _ceKeep = 5;
  String _dupFilter = 'all'; // 'all' | 'anomaly' | 'lock' | 'sell'
  String _lockContainer = 'inventory';
  String _lockCategory = 'servant';

  // Read-only Return Shop lock-audit controls (`inventory.lock_audit`)
  String _auditCategory = 'craft_essence'; // 'craft_essence' | 'command_code'
  int _auditMaxSteps = 80;

  @override
  Widget build(BuildContext context) {
    final daemon = widget.daemon;
    if (_viewMode == 'duplicates') {
      return _buildDuplicatesView(context, daemon);
    }
    if (_viewMode == 'lock_audit') {
      return _buildLockAuditView(context, daemon);
    }
    return _buildGalleryView(context, daemon);
  }

  Widget _buildViewModeHeader(BuildContext context, DaemonService daemon) {
    return SegmentedButton<String>(
      segments: [
        const ButtonSegment(
          value: 'gallery',
          icon: Icon(Icons.grid_view, size: 16),
          label: Text('资产图鉴'),
        ),
        ButtonSegment(
          value: 'duplicates',
          icon: const Icon(Icons.analytics_outlined, size: 16),
          label: Text(
            daemon.duplicateStats != null &&
                    daemon.duplicateStats!.anomalyBelowTargetCount > 0
                ? '重复统计 & 加锁 (异常 ${daemon.duplicateStats!.anomalyBelowTargetCount})'
                : '重复统计 & 加锁',
          ),
        ),
        const ButtonSegment(
          value: 'lock_audit',
          icon: Icon(Icons.fact_check_outlined, size: 16),
          label: Text('锁定态比对'),
        ),
      ],
      selected: {_viewMode},
      onSelectionChanged: (s) {
        setState(() => _viewMode = s.first);
        if (s.first == 'duplicates' && daemon.connected) {
          daemon.refreshDuplicateStats(
            servantKeep: _servantKeep,
            ceKeep: _ceKeep,
          );
        }
      },
    );
  }

  Widget _buildGalleryView(BuildContext context, DaemonService daemon) {
    final unknownEntry = daemon.gallery
        .where((i) => i.assetId == '__unknown__')
        .fold<int>(0, (sum, i) => sum + i.inventoryCount + i.secondArchiveCount);
    final filtered = daemon.gallery.where((item) {
      if (item.assetId == '__unknown__') {
        return false;
      }
      if (_ownedOnly && (item.inventoryCount + item.secondArchiveCount) == 0) {
        return false;
      }
      if (_categoryFilter == 'material') {
        if (item.category != 'exp' &&
            item.category != 'fou' &&
            item.category != 'ce_exp') {
          return false;
        }
      } else if (_categoryFilter != 'all' && item.category != _categoryFilter) {
        return false;
      }
      if (_query.isNotEmpty) {
        final q = _query.toLowerCase();
        final hitName = item.displayName.toLowerCase().contains(q);
        final hitId = item.assetId.toLowerCase().contains(q);
        final hitClass = (item.classId ?? '').toLowerCase().contains(q);
        final hitNo =
            item.collectionNo > 0 && '#${item.collectionNo}'.contains(q);
        if (!hitName && !hitId && !hitClass && !hitNo) {
          return false;
        }
      }
      return true;
    }).toList();

    return CustomScrollView(
      slivers: [
        SliverPadding(
          padding: const EdgeInsets.all(16),
          sliver: SliverToBoxAdapter(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Wrap(
                  spacing: 10,
                  runSpacing: 8,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    Text(
                      '双仓资产图鉴看板 (${filtered.length} / ${daemon.totalCatalogCount})',
                      style: Theme.of(context).textTheme.headlineSmall,
                    ),
                    _buildViewModeHeader(context, daemon),
                    Chip(
                      avatar: const Icon(Icons.offline_pin,
                          size: 16, color: Colors.green),
                      label: Text(
                        '离线头像 ${daemon.offlineIconCount}/${daemon.totalCatalogCount}',
                      ),
                    ),
                    Chip(
                      label: Text(
                        '已扫描：所持 ${daemon.totalInventoryScanned} · 保管室 ${daemon.totalSecondArchiveScanned}',
                      ),
                    ),
                    if (unknownEntry > 0)
                      Chip(
                        avatar: const Icon(Icons.warning_amber,
                            size: 16, color: Colors.orange),
                        label: Text('未知待确认：$unknownEntry'),
                      ),
                    FilledButton.tonalIcon(
                      onPressed: daemon.connected
                          ? () async {
                              final out = await daemon.exportInventory();
                              if (context.mounted && out != null) {
                                ScaffoldMessenger.of(context).showSnackBar(
                                  SnackBar(content: Text('已导出清单 -> $out')),
                                );
                              }
                            }
                          : null,
                      icon: const Icon(Icons.download),
                      label: const Text('导出 JSON / CSV'),
                    ),
                  ],
                ),
                const SizedBox(height: 12),
                Wrap(
                  spacing: 12,
                  runSpacing: 8,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    SizedBox(
                      width: 260,
                      child: TextField(
                        decoration: const InputDecoration(
                          prefixIcon: Icon(Icons.search),
                          hintText: '搜索卡名、#图鉴号、职阶或 ID...',
                          isDense: true,
                          border: OutlineInputBorder(),
                        ),
                        onChanged: (v) => setState(() => _query = v),
                      ),
                    ),
                    SegmentedButton<String>(
                      segments: const [
                        ButtonSegment(value: 'all', label: Text('全部')),
                        ButtonSegment(value: 'servant', label: Text('从者')),
                        ButtonSegment(
                            value: 'craft_essence', label: Text('礼装')),
                        ButtonSegment(
                            value: 'material', label: Text('种火/芙芙')),
                        ButtonSegment(
                            value: 'command_code', label: Text('纹章')),
                      ],
                      selected: {_categoryFilter},
                      onSelectionChanged: (s) =>
                          setState(() => _categoryFilter = s.first),
                    ),
                    FilterChip(
                      label: Text('仅看已扫描 (${daemon.ownedUniqueCount})'),
                      selected: _ownedOnly,
                      onSelected: (v) => setState(() => _ownedOnly = v),
                    ),
                  ],
                ),
              ],
            ),
          ),
        ),
        if (filtered.isEmpty)
          const SliverFillRemaining(
            hasScrollBody: false,
            child: Center(
              child: Text(
                '暂无匹配的图鉴或盘点记录。请在「多开监控」页点击「单页只读盘点」或「自动翻页全仓盘点」。',
                style: TextStyle(color: Colors.blueGrey),
              ),
            ),
          )
        else
          SliverPadding(
            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
            sliver: SliverGrid(
              gridDelegate: const SliverGridDelegateWithMaxCrossAxisExtent(
                maxCrossAxisExtent: 268,
                mainAxisSpacing: 10,
                crossAxisSpacing: 10,
                childAspectRatio: 1.32,
              ),
              delegate: SliverChildBuilderDelegate(
                (context, index) => _AssetCardTile(
                  item: filtered[index],
                  daemon: daemon,
                ),
                childCount: filtered.length,
              ),
            ),
          ),
      ],
    );
  }

  Widget _buildDuplicatesView(BuildContext context, DaemonService daemon) {
    final report = daemon.duplicateStats;
    final items = (report?.items ?? const <DuplicateStatItemModel>[]).where((it) {
      if (_dupFilter == 'anomaly' && !it.anomalyBelowTargetUnprotected) {
        return false;
      }
      if (_dupFilter == 'lock' && it.lockCandidates == 0) {
        return false;
      }
      if (_dupFilter == 'sell' && it.sellCandidates == 0) {
        return false;
      }
      if (_query.isNotEmpty) {
        final q = _query.toLowerCase();
        if (!it.displayName.toLowerCase().contains(q) &&
            !it.assetId.toLowerCase().contains(q)) {
          return false;
        }
      }
      return true;
    }).toList();

    final deviceUri = daemon.selectedDeviceUri;
    final lastLock = daemon.lastAutoLockResult;

    return Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Wrap(
            spacing: 10,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Text(
                '双仓重复统计与按需加锁 (FEAT-FGO-15 / 16)',
                style: Theme.of(context).textTheme.headlineSmall,
              ),
              _buildViewModeHeader(context, daemon),
              FilledButton.tonalIcon(
                onPressed: daemon.connected
                    ? () => daemon.refreshDuplicateStats(
                          servantKeep: _servantKeep,
                          ceKeep: _ceKeep,
                        )
                    : null,
                icon: const Icon(Icons.refresh, size: 18),
                label: const Text('刷新对账'),
              ),
              FilledButton.tonalIcon(
                onPressed: daemon.connected
                    ? () async {
                        final out = await daemon.exportDuplicateStats(
                          servantKeep: _servantKeep,
                          ceKeep: _ceKeep,
                        );
                        if (context.mounted && out != null) {
                          ScaffoldMessenger.of(context).showSnackBar(
                            SnackBar(content: Text('已导出重复统计 -> $out')),
                          );
                        }
                      }
                    : null,
                icon: const Icon(Icons.download, size: 18),
                label: const Text('导出统计 CSV/JSON'),
              ),
            ],
          ),
          const SizedBox(height: 12),
          if (report != null)
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                Chip(
                  label: Text(
                    '已对账：${report.totalUniqueAssets} 种 / ${report.totalCardsCounted} 张（锁 ${report.totalLocked} · 未锁 ${report.totalUnlocked}）',
                  ),
                ),
                Chip(
                  backgroundColor: Colors.teal.shade50,
                  label: Text('可加锁候选：${report.totalLockCandidates}'),
                ),
                Chip(
                  backgroundColor: Colors.blue.shade50,
                  label: Text('可售出候选(只读)：${report.totalSellCandidates}'),
                ),
                Chip(
                  backgroundColor: report.anomalyBelowTargetCount > 0
                      ? Colors.red.shade100
                      : Colors.green.shade50,
                  label: Text(
                    '异常(持有<保留且未锁)：${report.anomalyBelowTargetCount}',
                    style: TextStyle(
                      fontWeight: FontWeight.bold,
                      color: report.anomalyBelowTargetCount > 0
                          ? Colors.red.shade900
                          : Colors.green.shade800,
                    ),
                  ),
                ),
                if (report.unknownSkippedCount > 0)
                  Chip(
                    label: Text('跳过未知卡：${report.unknownSkippedCount}'),
                  ),
              ],
            ),
          const SizedBox(height: 12),
          // Controls row: keep targets + filter + FEAT-FGO-16 safe auto-lock triggers
          Card(
            child: Padding(
              padding: const EdgeInsets.all(12),
              child: Wrap(
                spacing: 12,
                runSpacing: 8,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  SizedBox(
                    width: 220,
                    child: TextField(
                      decoration: const InputDecoration(
                        prefixIcon: Icon(Icons.search, size: 18),
                        hintText: '搜索卡名或 ID...',
                        isDense: true,
                        border: OutlineInputBorder(),
                      ),
                      onChanged: (v) => setState(() => _query = v),
                    ),
                  ),
                  DropdownButton<int>(
                    value: _servantKeep,
                    items: const [1, 2, 3, 5, 6]
                        .map((v) => DropdownMenuItem(
                              value: v,
                              child: Text('从者保留: $v'),
                            ))
                        .toList(),
                    onChanged: (v) {
                      if (v == null) return;
                      setState(() => _servantKeep = v);
                      daemon.refreshDuplicateStats(
                        servantKeep: _servantKeep,
                        ceKeep: _ceKeep,
                      );
                    },
                  ),
                  DropdownButton<int>(
                    value: _ceKeep,
                    items: const [1, 2, 5, 10]
                        .map((v) => DropdownMenuItem(
                              value: v,
                              child: Text('礼装保留: $v'),
                            ))
                        .toList(),
                    onChanged: (v) {
                      if (v == null) return;
                      setState(() => _ceKeep = v);
                      daemon.refreshDuplicateStats(
                        servantKeep: _servantKeep,
                        ceKeep: _ceKeep,
                      );
                    },
                  ),
                  SegmentedButton<String>(
                    segments: const [
                      ButtonSegment(value: 'all', label: Text('全部')),
                      ButtonSegment(value: 'anomaly', label: Text('仅异常')),
                      ButtonSegment(value: 'lock', label: Text('可加锁')),
                      ButtonSegment(value: 'sell', label: Text('可售出')),
                    ],
                    selected: {_dupFilter},
                    onSelectionChanged: (s) =>
                        setState(() => _dupFilter = s.first),
                  ),
                  const SizedBox(width: 8),
                  DropdownButton<String>(
                    value: _lockContainer,
                    items: const [
                      DropdownMenuItem(value: 'inventory', child: Text('现行所持')),
                      DropdownMenuItem(
                          value: 'second_archive', child: Text('灵基保管室')),
                    ],
                    onChanged: (v) {
                      if (v != null) setState(() => _lockContainer = v);
                    },
                  ),
                  DropdownButton<String>(
                    value: _lockCategory,
                    items: const [
                      DropdownMenuItem(value: 'servant', child: Text('从者')),
                      DropdownMenuItem(
                          value: 'craft_essence', child: Text('概念礼装')),
                    ],
                    onChanged: (v) {
                      if (v != null) setState(() => _lockCategory = v);
                    },
                  ),
                  FilledButton.tonalIcon(
                    onPressed: (daemon.connected &&
                            !daemon.autoLockBusy &&
                            deviceUri != null)
                        ? () => daemon.runAutoLock(
                              deviceUri: deviceUri,
                              containerId: _lockContainer,
                              category: _lockCategory,
                              dryRun: true,
                              servantKeep: _servantKeep,
                              ceKeep: _ceKeep,
                            )
                        : null,
                    icon: const Icon(Icons.shield_outlined, size: 18),
                    label: Text(
                      daemon.autoLockBusy ? '执行中...' : '按需加锁 (Dry-Run)',
                    ),
                  ),
                  FilledButton.icon(
                    style: FilledButton.styleFrom(
                      backgroundColor: Colors.teal.shade700,
                    ),
                    onPressed: (daemon.connected &&
                            !daemon.autoLockBusy &&
                            deviceUri != null)
                        ? () => _confirmAndRunLiveAutoLock(
                              context,
                              daemon,
                              deviceUri,
                            )
                        : null,
                    icon: const Icon(Icons.lock_outline, size: 18),
                    label: const Text('执行实机加锁 (只锁不解)'),
                  ),
                ],
              ),
            ),
          ),
          if (lastLock != null) ...[
            const SizedBox(height: 8),
            Container(
              width: double.infinity,
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
              decoration: BoxDecoration(
                color: lastLock.dryRun
                    ? Colors.blue.shade50
                    : Colors.teal.shade50,
                borderRadius: BorderRadius.circular(8),
                border: Border.all(
                  color: lastLock.dryRun
                      ? Colors.blue.shade200
                      : Colors.teal.shade300,
                ),
              ),
              child: Text(
                '最近加锁结果 [${lastLock.dryRun ? "Dry-Run演练" : "实机写入"} · ${lastLock.containerId}/${lastLock.assetCategory}]：'
                '扫描 ${lastLock.pagesScanned} 页 · 计划 ${lastLock.plannedLockCount} · 执行 ${lastLock.executedLockCount} · '
                '跳过(已锁 ${lastLock.skippedLockedCount} / 低置信 ${lastLock.skippedLowConfidenceCount} / 无卡框 ${lastLock.skippedNoCardFrameCount})'
                '${lastLock.beforeScreenshotPath != null ? " · 留证截图已归档" : ""}',
                style: const TextStyle(fontSize: 12),
              ),
            ),
          ],
          const SizedBox(height: 10),
          Expanded(
            child: items.isEmpty
                ? const Center(
                    child: Text(
                      '暂无符合条件的重复统计条目。请先在「多开监控」页完成仓库盘点。',
                      style: TextStyle(color: Colors.blueGrey),
                    ),
                  )
                : ListView.separated(
                    itemCount: items.length,
                    separatorBuilder: (_, __) => const Divider(height: 1),
                    itemBuilder: (context, index) {
                      final it = items[index];
                      return ListTile(
                        dense: true,
                        leading: CardPortraitAvatar(
                          iconPath: it.iconPath,
                          faceUrl: it.faceUrl,
                          category: it.category,
                          rarity: it.rarity,
                          size: 40,
                        ),
                        title: Row(
                          children: [
                            Text(
                              '${it.rarity}★ ${it.displayName}',
                              style:
                                  const TextStyle(fontWeight: FontWeight.w600),
                            ),
                            const SizedBox(width: 8),
                            Text(
                              it.assetId,
                              style: const TextStyle(
                                fontSize: 11,
                                color: Colors.blueGrey,
                              ),
                            ),
                            const SizedBox(width: 8),
                            if (it.anomalyBelowTargetUnprotected)
                              Container(
                                padding: const EdgeInsets.symmetric(
                                    horizontal: 6, vertical: 2),
                                decoration: BoxDecoration(
                                  color: Colors.red.shade100,
                                  borderRadius: BorderRadius.circular(4),
                                ),
                                child: Text(
                                  '异常：持有<${it.retentionTarget}且0锁定',
                                  style: TextStyle(
                                    fontSize: 11,
                                    fontWeight: FontWeight.bold,
                                    color: Colors.red.shade900,
                                  ),
                                ),
                              ),
                            if (!it.anomalyBelowTargetUnprotected &&
                                it.anomalyAllUnlocked)
                              Container(
                                padding: const EdgeInsets.symmetric(
                                    horizontal: 6, vertical: 2),
                                decoration: BoxDecoration(
                                  color: Colors.orange.shade100,
                                  borderRadius: BorderRadius.circular(4),
                                ),
                                child: Text(
                                  '全部未锁',
                                  style: TextStyle(
                                    fontSize: 11,
                                    color: Colors.orange.shade900,
                                  ),
                                ),
                              ),
                          ],
                        ),
                        subtitle: Text(
                          '持有 ${it.totalCount}（所持 ${it.inventoryCount} + 保管室 ${it.secondArchiveCount}）· '
                          '已锁 ${it.lockedCount} · 未锁 ${it.unlockedCount} · '
                          '需保留 ${it.retentionTarget} · '
                          '可加锁候选 ${it.lockCandidates} · 可售出候选 ${it.sellCandidates}'
                          '${it.reconciled ? " · 已对账✓" : " · 对账异常!"}',
                        ),
                        trailing: Wrap(
                          spacing: 6,
                          children: [
                            if (it.lockCandidates > 0)
                              Chip(
                                visualDensity: VisualDensity.compact,
                                backgroundColor: Colors.teal.shade50,
                                label: Text(
                                  '待锁 ${it.lockCandidates}',
                                  style: const TextStyle(fontSize: 11),
                                ),
                              ),
                            if (it.sellCandidates > 0)
                              Chip(
                                visualDensity: VisualDensity.compact,
                                backgroundColor: Colors.amber.shade50,
                                label: Text(
                                  '溢出 ${it.sellCandidates}',
                                  style: const TextStyle(fontSize: 11),
                                ),
                              ),
                          ],
                        ),
                      );
                    },
                  ),
          ),
        ],
      ),
    );
  }

  Widget _buildLockAuditView(BuildContext context, DaemonService daemon) {
    final deviceUri = daemon.selectedDeviceUri ??
        (daemon.devices.isNotEmpty ? daemon.devices.first.deviceUri : null);
    final res = daemon.lastLockAuditResult;

    return Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Wrap(
            spacing: 10,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Text(
                '灵基变还只读锁定态比对',
                style: Theme.of(context).textTheme.headlineSmall,
              ),
              _buildViewModeHeader(context, daemon),
              if (daemon.lockAuditBusy)
                const SizedBox(
                  width: 18,
                  height: 18,
                  child: CircularProgressIndicator(strokeWidth: 2),
                ),
            ],
          ),
          const SizedBox(height: 12),
          Container(
            width: double.infinity,
            padding: const EdgeInsets.all(12),
            decoration: BoxDecoration(
              color: Colors.blue.shade50,
              borderRadius: BorderRadius.circular(8),
              border: Border.all(color: Colors.blue.shade200),
            ),
            child: const Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Icon(Icons.verified_user_outlined,
                    size: 18, color: Colors.blue),
                SizedBox(width: 8),
                Expanded(
                  child: Text(
                    '只读安全约束：请先在模拟器中手动进入「商店 → 灵基变还」并切到对应页签（概念礼装 / 指令纹章）。'
                    '审计过程仅拖动列表计算位移，绝不点击任何卡片、「决定」、「统一锁定」或「统一标记」，也不改写本地账本。',
                    style: TextStyle(fontSize: 12.5, height: 1.4),
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 12),
          Card(
            child: Padding(
              padding: const EdgeInsets.all(12),
              child: Wrap(
                spacing: 12,
                runSpacing: 8,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  Chip(
                    avatar: const Icon(Icons.devices, size: 16),
                    label: Text('目标设备：${deviceUri ?? "未连接"}'),
                  ),
                  DropdownButton<String>(
                    value: _auditCategory,
                    items: const [
                      DropdownMenuItem(
                        value: 'servant',
                        child: Text('从者（灵基变还 · 自动剔除种火/芙芙）'),
                      ),
                      DropdownMenuItem(
                        value: 'craft_essence',
                        child: Text('概念礼装（灵基变还）'),
                      ),
                      DropdownMenuItem(
                        value: 'command_code',
                        child: Text('指令纹章（灵基变还）'),
                      ),
                    ],
                    onChanged: daemon.lockAuditBusy
                        ? null
                        : (v) {
                            if (v != null) setState(() => _auditCategory = v);
                          },
                  ),
                  DropdownButton<int>(
                    value: _auditMaxSteps,
                    items: const [
                      DropdownMenuItem(value: 40, child: Text('上限 40 步')),
                      DropdownMenuItem(value: 80, child: Text('上限 80 步')),
                      DropdownMenuItem(value: 140, child: Text('上限 140 步')),
                    ],
                    onChanged: daemon.lockAuditBusy
                        ? null
                        : (v) {
                            if (v != null) setState(() => _auditMaxSteps = v);
                          },
                  ),
                  FilledButton.icon(
                    onPressed: (daemon.connected &&
                            !daemon.lockAuditBusy &&
                            deviceUri != null)
                        ? () => daemon.runInventoryLockAudit(
                              deviceUri: deviceUri,
                              assetCategory: _auditCategory,
                              maxSteps: _auditMaxSteps,
                            )
                        : null,
                    icon: const Icon(Icons.fact_check_outlined, size: 18),
                    label: Text(
                      daemon.lockAuditBusy ? '只读比对中...' : '开始只读锁定比对',
                    ),
                  ),
                ],
              ),
            ),
          ),
          const SizedBox(height: 12),
          if (res == null)
            const Expanded(
              child: Center(
                child: Text(
                  '尚未执行锁定态比对。请在模拟器打开「灵基变还」对应页签后点击上方「开始只读锁定比对」。',
                  style: TextStyle(color: Colors.blueGrey),
                ),
              ),
            )
          else ...[
            Container(
              width: double.infinity,
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: res.matches
                    ? Colors.green.shade50
                    : Colors.orange.shade50,
                borderRadius: BorderRadius.circular(8),
                border: Border.all(
                  color: res.matches
                      ? Colors.green.shade300
                      : Colors.orange.shade300,
                ),
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Icon(
                        res.matches
                            ? Icons.check_circle
                            : Icons.warning_amber_rounded,
                        color: res.matches
                            ? Colors.green.shade700
                            : Colors.orange.shade800,
                      ),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Text(
                          res.matches
                              ? '完全一致 (matches=true) · ${res.assetCategory == "servant" ? "从者" : (res.assetCategory == "command_code" ? "指令纹章" : "概念礼装")} 账本与变还页 100% 吻合'
                              : '存在差异或未完结 · 差异项 ${res.items.length} 条 · 未识别 ${res.shopUnknownCount}',
                          style: TextStyle(
                            fontWeight: FontWeight.w600,
                            color: res.matches
                                ? Colors.green.shade900
                                : Colors.orange.shade900,
                          ),
                        ),
                      ),
                      Text(
                        '${(res.elapsedMs / 1000.0).toStringAsFixed(1)}s',
                        style: const TextStyle(
                            fontSize: 12, color: Colors.black54),
                      ),
                    ],
                  ),
                  const SizedBox(height: 8),
                  Wrap(
                    spacing: 8,
                    runSpacing: 6,
                    children: [
                      Chip(
                        label: Text(
                          '变还页未锁：${res.shopUnlockedTotal} / 账本未锁：${res.ledgerUnlockedTotal}',
                          style: const TextStyle(fontSize: 12),
                        ),
                      ),
                      Chip(
                        label: Text(
                          '账本已锁：${res.ledgerLockedTotal} · 变还页遇锁停止：${res.shopLockedSeen}',
                          style: const TextStyle(fontSize: 12),
                        ),
                      ),
                      Chip(
                        label: Text(
                          '滑动 ${res.steps} 步 · 未识别 ${res.shopUnknownCount}${res.shopSkippedMaterials > 0 ? " · 跳过素材 ${res.shopSkippedMaterials}" : ""}',
                          style: const TextStyle(fontSize: 12),
                        ),
                      ),
                      Chip(
                        backgroundColor: res.reachedLockedBlock
                            ? Colors.green.shade100
                            : Colors.orange.shade100,
                        label: Text(
                          '触及锁定区：${res.reachedLockedBlock ? "是" : "否"} · 排序一致：${res.orderConsistent ? "是" : "否"}${res.truncated ? " · 已截断" : ""}',
                          style: const TextStyle(fontSize: 12),
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
            const SizedBox(height: 10),
            Expanded(
              child: res.items.isEmpty
                  ? Center(
                      child: Text(
                        res.matches
                            ? '零差异！变还页未锁卡牌与账本逐 asset_id 完全一致。'
                            : '无逐项差异条目（请查看上方未识别数或截断状态）。',
                        style: TextStyle(
                          color: res.matches
                              ? Colors.green.shade800
                              : Colors.orange.shade800,
                        ),
                      ),
                    )
                  : ListView.separated(
                      itemCount: res.items.length,
                      separatorBuilder: (_, __) => const Divider(height: 1),
                      itemBuilder: (context, index) {
                        final it = res.items[index];
                        final deltaColor = it.delta < 0
                            ? Colors.red.shade700
                            : Colors.orange.shade800;
                        final deltaHint = it.delta < 0
                            ? '账本偏少 ${-it.delta}（可能误判为已锁）'
                            : '账本偏多 +${it.delta}（可能误判为未锁）';
                        return ListTile(
                          dense: true,
                          title: Text(
                            '${it.displayName ?? it.assetId} (${it.assetId})',
                            style: const TextStyle(fontWeight: FontWeight.w500),
                          ),
                          subtitle: Text(
                            '变还页未锁 ${it.shopUnlocked} · 账本未锁 ${it.ledgerUnlocked}',
                          ),
                          trailing: Container(
                            padding: const EdgeInsets.symmetric(
                                horizontal: 8, vertical: 4),
                            decoration: BoxDecoration(
                              color: deltaColor.withValues(alpha: 0.12),
                              borderRadius: BorderRadius.circular(10),
                            ),
                            child: Text(
                              deltaHint,
                              style: TextStyle(
                                fontSize: 12,
                                fontWeight: FontWeight.w600,
                                color: deltaColor,
                              ),
                            ),
                          ),
                        );
                      },
                    ),
            ),
          ],
        ],
      ),
    );
  }

  Future<void> _confirmAndRunLiveAutoLock(
    BuildContext context,
    DaemonService daemon,
    String deviceUri,
  ) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('二次确认：执行实机按需加锁 (FEAT-FGO-16)'),
        content: Text(
          '即将在设备 $deviceUri 的「${_lockContainer == "inventory" ? "现行所持" : "灵基保管室"} / ${_lockCategory == "servant" ? "从者" : "概念礼装"}」执行实机按需加锁。\n\n'
          '强制安全护栏：\n'
          '• 只加锁、绝不解锁（lock_score ≥ 0.35 或已锁定格子一律跳过）\n'
          '• 严格卡框存在性校验 + FEAT-SAFE-02（≥0.995 / margin≥0.015）\n'
          '• 自动在 ~/.ephemeris/audit_snapshots/ 留存执行前后截图并写入审计日志\n'
          '• 任意时刻按 F12 立即急停',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('取消'),
          ),
          FilledButton.icon(
            onPressed: () => Navigator.of(ctx).pop(true),
            icon: const Icon(Icons.lock),
            label: const Text('确认执行加锁'),
          ),
        ],
      ),
    );
    if (confirmed == true) {
      await daemon.runAutoLock(
        deviceUri: deviceUri,
        containerId: _lockContainer,
        category: _lockCategory,
        dryRun: false,
        servantKeep: _servantKeep,
        ceKeep: _ceKeep,
      );
    }
  }
}

class _AssetCardTile extends StatelessWidget {
  final AssetGalleryItem item;
  final DaemonService daemon;
  const _AssetCardTile({required this.item, required this.daemon});

  @override
  Widget build(BuildContext context) {
    final hasClairvoyance = item.clairvoyanceEvents.isNotEmpty;
    final owned = (item.inventoryCount + item.secondArchiveCount) > 0;

    return Card(
      color: owned
          ? Theme.of(context).colorScheme.primaryContainer.withAlpha(56)
          : null,
      child: Padding(
        padding: const EdgeInsets.all(10),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                CardPortraitAvatar(
                  iconPath: item.iconPath,
                  faceUrl: item.faceUrl,
                  category: item.category,
                  rarity: item.rarity,
                  size: 46,
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        children: [
                          Text(
                            '${item.rarity}★',
                            style: TextStyle(
                              fontWeight: FontWeight.bold,
                              color: item.rarity >= 4
                                  ? Colors.amber.shade700
                                  : Colors.blueGrey,
                            ),
                          ),
                          const SizedBox(width: 4),
                          Expanded(
                            child: Text(
                              item.displayName,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style:
                                  const TextStyle(fontWeight: FontWeight.w600),
                            ),
                          ),
                          if (item.hasLockedAnchor)
                            const Icon(Icons.lock,
                                size: 15, color: Colors.green),
                        ],
                      ),
                      const SizedBox(height: 2),
                      Text(
                        '${item.collectionNo > 0 ? '#${item.collectionNo} · ' : ''}'
                        '${item.classId != null ? '${item.classId} · ' : ''}'
                        '${item.assetId}',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(
                            fontSize: 11, color: Colors.blueGrey),
                      ),
                    ],
                  ),
                ),
              ],
            ),
            const SizedBox(height: 6),
            Text(
              '所持: ${item.inventoryCount} · 保管室: ${item.secondArchiveCount} · 锁定: ${item.lockedCount}'
              '${item.category == 'craft_essence' ? ' · 满破: ${item.lockedMlbCount}' : ''}',
              style: Theme.of(context).textTheme.bodySmall,
            ),
            const Spacer(),
            Wrap(
              spacing: 4,
              runSpacing: 4,
              children: [
                if (item.hardProtected)
                  Tooltip(
                    message: item.protectionReason ?? '默认硬保护资产',
                    child: const Chip(
                      label: Text('硬保护', style: TextStyle(fontSize: 10)),
                      visualDensity: VisualDensity.compact,
                    ),
                  ),
                if (item.obtainSource != null && item.obtainSource != 'gacha')
                  Chip(
                    label: Text(
                      _formatObtainSource(item.obtainSource!),
                      style: const TextStyle(fontSize: 10),
                    ),
                    visualDensity: VisualDensity.compact,
                  ),
                if (hasClairvoyance)
                  Chip(
                    backgroundColor: Colors.indigo.shade100,
                    label: Text(
                      '千里眼: ${item.clairvoyanceEvents.first}',
                      style: const TextStyle(fontSize: 10),
                    ),
                    visualDensity: VisualDensity.compact,
                  ),
                if (item.category == 'craft_essence' && item.rarity == 5)
                  FilterChip(
                    label: const Text('5★白名单', style: TextStyle(fontSize: 10)),
                    selected: item.whitelistedForHighStarBurn,
                    visualDensity: VisualDensity.compact,
                    onSelected: (v) =>
                        daemon.toggleFiveStarCeWhitelist(item.assetId, v),
                  ),
              ],
            ),
          ],
        ),
      ),
    );
  }

  static String _formatObtainSource(String raw) {
    switch (raw) {
      case 'welfare':
        return '活动赠送';
      case 'fp_rare':
        return '友情极稀有';
      case 'fp_common':
        return '友情池';
      case 'bond':
        return '羁绊礼装';
      case 'valentine':
        return '情人节';
      case 'commemorative':
        return '纪念礼装';
      case 'event':
        return '活动限定';
      case 'quest':
        return '强化素材';
      default:
        return raw;
    }
  }
}
