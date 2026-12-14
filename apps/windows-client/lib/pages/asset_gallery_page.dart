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
    final filtered = daemon.gallery.where((item) {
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
      if (_query.isNotEmpty &&
          !item.displayName.toLowerCase().contains(_query.toLowerCase()) &&
          !item.assetId.toLowerCase().contains(_query.toLowerCase())) {
        return false;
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
                      label: Text(
                        '已扫描：所持 ${daemon.totalInventoryScanned} · 保管室 ${daemon.totalSecondArchiveScanned}',
                      ),
                    ),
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
                          hintText: '搜索卡名或 asset_id...',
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
                        item.assetId,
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
                  const Chip(
                    label: Text('硬保护', style: TextStyle(fontSize: 10)),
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
}
