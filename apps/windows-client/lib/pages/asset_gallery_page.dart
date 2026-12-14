import 'package:flutter/material.dart';
import '../models/ephemeris_models.dart';
import '../services/daemon_service.dart';
import '../widgets/card_portrait_avatar.dart';

/// Real SQLite + `.ephpack` 3000+ card smooth `SliverGrid` Asset Gallery Dashboard (`T2-14`).
class AssetGalleryPage extends StatefulWidget {
  final DaemonService daemon;
  const AssetGalleryPage({super.key, required this.daemon});

  @override
  State<AssetGalleryPage> createState() => _AssetGalleryPageState();
}

class _AssetGalleryPageState extends State<AssetGalleryPage> {
  String _query = '';
  String _categoryFilter = 'all';
  bool _ownedOnly = false;

  @override
  Widget build(BuildContext context) {
    final daemon = widget.daemon;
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
        if (item.category != 'exp' && item.category != 'fou' && item.category != 'ce_exp') {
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
        final hitNo = item.collectionNo > 0 && '#${item.collectionNo}'.contains(q);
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
                Row(
                  children: [
                    Text(
                      '双仓资产图鉴看板 (${filtered.length} / ${daemon.totalCatalogCount})',
                      style: Theme.of(context).textTheme.headlineSmall,
                    ),
                    const Spacer(),
                    Chip(
                      avatar: const Icon(Icons.offline_pin, size: 16, color: Colors.green),
                      label: Text(
                        '全量离线图鉴：${daemon.offlineIconCount}/${daemon.totalCatalogCount} 头像已本地存储',
                      ),
                    ),
                    const SizedBox(width: 8),
                    Chip(
                      label: Text(
                        '已扫描：所持 ${daemon.totalInventoryScanned} · 保管室 ${daemon.totalSecondArchiveScanned}',
                      ),
                    ),
                    if (unknownEntry > 0) ...[
                      const SizedBox(width: 8),
                      Chip(
                        avatar: const Icon(Icons.warning_amber, size: 16, color: Colors.orange),
                        label: Text('未知待确认：$unknownEntry'),
                      ),
                    ],
                    const SizedBox(width: 8),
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
                        ButtonSegment(value: 'craft_essence', label: Text('礼装')),
                        ButtonSegment(value: 'material', label: Text('种火/芙芙')),
                        ButtonSegment(value: 'command_code', label: Text('纹章')),
                      ],
                      selected: {_categoryFilter},
                      onSelectionChanged: (s) => setState(() => _categoryFilter = s.first),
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
      color: owned ? Theme.of(context).colorScheme.primaryContainer.withAlpha(56) : null,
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
                              color: item.rarity >= 4 ? Colors.amber.shade700 : Colors.blueGrey,
                            ),
                          ),
                          const SizedBox(width: 4),
                          Expanded(
                            child: Text(
                              item.displayName,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: const TextStyle(fontWeight: FontWeight.w600),
                            ),
                          ),
                          if (item.hasLockedAnchor)
                            const Icon(Icons.lock, size: 15, color: Colors.green),
                        ],
                      ),
                      const SizedBox(height: 2),
                      Text(
                        '${item.collectionNo > 0 ? '#${item.collectionNo} · ' : ''}'
                        '${item.classId != null ? '${item.classId} · ' : ''}'
                        '${item.assetId}',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(fontSize: 11, color: Colors.blueGrey),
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
                    onSelected: (v) => daemon.toggleFiveStarCeWhitelist(item.assetId, v),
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
