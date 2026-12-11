import 'package:flutter/material.dart';
import '../models/ephemeris_models.dart';
import '../services/daemon_service.dart';

/// 2000+ card smooth `SliverGrid` Asset Gallery Dashboard (`T2-14`).
class AssetGalleryPage extends StatefulWidget {
  final DaemonService daemon;
  const AssetGalleryPage({super.key, required this.daemon});

  @override
  State<AssetGalleryPage> createState() => _AssetGalleryPageState();
}

class _AssetGalleryPageState extends State<AssetGalleryPage> {
  String _query = '';
  String _categoryFilter = 'all';

  @override
  Widget build(BuildContext context) {
    final filtered = widget.daemon.gallery.where((item) {
      if (_categoryFilter != 'all' && item.category != _categoryFilter) return false;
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
            child: Row(
              children: [
                Text('双仓资产图鉴看板 (${filtered.length})',
                    style: Theme.of(context).textTheme.headlineSmall),
                const SizedBox(width: 16),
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
                const SizedBox(width: 12),
                SegmentedButton<String>(
                  segments: const [
                    ButtonSegment(value: 'all', label: Text('全部')),
                    ButtonSegment(value: 'servant', label: Text('从者')),
                    ButtonSegment(value: 'craft_essence', label: Text('礼装')),
                  ],
                  selected: {_categoryFilter},
                  onSelectionChanged: (s) => setState(() => _categoryFilter = s.first),
                ),
              ],
            ),
          ),
        ),
        SliverPadding(
          padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
          sliver: SliverGrid(
            gridDelegate: const SliverGridDelegateWithMaxCrossAxisExtent(
              maxCrossAxisExtent: 260,
              mainAxisSpacing: 10,
              crossAxisSpacing: 10,
              childAspectRatio: 1.35,
            ),
            delegate: SliverChildBuilderDelegate(
              (context, index) => _AssetCardTile(
                item: filtered[index],
                daemon: widget.daemon,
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
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(10),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Text('${item.rarity}★',
                    style: TextStyle(
                      fontWeight: FontWeight.bold,
                      color: item.rarity >= 4 ? Colors.amber.shade700 : Colors.blueGrey,
                    )),
                const SizedBox(width: 6),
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
            const SizedBox(height: 6),
            Text(
              '所持: ${item.inventoryCount} · 保管室: ${item.secondArchiveCount}'
              '${item.maxNpLevel != null ? ' · 宝具Lv.${item.maxNpLevel}' : ' · 满破×${item.lockedMlbCount}'}',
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
