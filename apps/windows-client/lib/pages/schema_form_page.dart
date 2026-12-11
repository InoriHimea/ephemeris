import 'package:flutter/material.dart';
import '../services/daemon_service.dart';

/// JSON Schema (Draft 2020-12) dynamic plugin configuration form renderer (`T3-11`, `FEAT-UI-04`).
///
/// Maps:
/// - `type: "boolean"` -> `SwitchListTile`
/// - `type: "integer"` + `minimum/maximum` -> `Slider`
/// - `type: "string"` + `enum` -> `DropdownMenu`
/// - `x-ui-widget: "asset_whitelist_picker"` -> Ephemeris native asset picker dialog
class SchemaFormPage extends StatefulWidget {
  final DaemonService daemon;
  const SchemaFormPage({super.key, required this.daemon});

  @override
  State<SchemaFormPage> createState() => _SchemaFormPageState();
}

class _SchemaFormPageState extends State<SchemaFormPage> {
  final Map<String, dynamic> _schema = const {
    'title': 'fgo-card-seller 插件动态配置',
    'type': 'object',
    'properties': {
      'burn_bronze_silver_exp': {
        'type': 'boolean',
        'title': '一级自动变还铜/银种火（硬保护礼装经验卡）',
        'default': true,
      },
      'keep_gold_exp': {
        'type': 'boolean',
        'title': '默认保留 4★ 金种火不自动变还',
        'default': true,
      },
      'three_star_ce_route': {
        'type': 'string',
        'title': '3★ 普通非千里眼礼装去向',
        'enum': ['feed_ce_bomb', 'burn_mana_prism', 'keep'],
        'default': 'feed_ce_bomb',
      },
      'keep_mlb_ce_copies': {
        'type': 'integer',
        'title': '4★/5★ 礼装保底保留锁定满破张数 (N)',
        'minimum': 1,
        'maximum': 5,
        'default': 2,
      },
      'five_star_ce_whitelist': {
        'type': 'array',
        'title': '5★ 礼装单卡允许溢出白名单（默认全部只读保护）',
        'x-ui-widget': 'asset_whitelist_picker',
      },
    },
  };

  final Map<String, dynamic> _values = {
    'burn_bronze_silver_exp': true,
    'keep_gold_exp': true,
    'three_star_ce_route': 'feed_ce_bomb',
    'keep_mlb_ce_copies': 2,
    'five_star_ce_whitelist': <String>[],
  };

  @override
  Widget build(BuildContext context) {
    final props = _schema['properties'] as Map<String, dynamic>;
    return Padding(
      padding: const EdgeInsets.all(16),
      child: ListView(
        children: [
          Text(_schema['title'] as String, style: Theme.of(context).textTheme.headlineSmall),
          const SizedBox(height: 16),
          for (final entry in props.entries) _buildField(entry.key, entry.value as Map<String, dynamic>),
        ],
      ),
    );
  }

  Widget _buildField(String key, Map<String, dynamic> spec) {
    final title = (spec['title'] as String?) ?? key;
    final uiWidget = spec['x-ui-widget'] as String?;

    if (uiWidget == 'asset_whitelist_picker') {
      final selected = (_values[key] as List<String>?) ?? <String>[];
      return Card(
        margin: const EdgeInsets.only(bottom: 12),
        child: ListTile(
          title: Text(title),
          subtitle: Text(selected.isEmpty ? '当前未勾选任何 5★ 礼装（全部只读保护）' : selected.join(', ')),
          trailing: FilledButton.tonal(
            onPressed: () => _openAssetPicker(key, selected),
            child: const Text('打开图鉴选择器'),
          ),
        ),
      );
    }

    final type = spec['type'] as String?;
    if (type == 'boolean') {
      return Card(
        margin: const EdgeInsets.only(bottom: 12),
        child: SwitchListTile(
          title: Text(title),
          value: (_values[key] as bool?) ?? (spec['default'] as bool? ?? false),
          onChanged: (v) => setState(() => _values[key] = v),
        ),
      );
    }

    if (type == 'integer') {
      final min = (spec['minimum'] as num?)?.toDouble() ?? 0;
      final max = (spec['maximum'] as num?)?.toDouble() ?? 10;
      final cur = ((_values[key] as num?) ?? (spec['default'] as num? ?? min)).toDouble();
      return Card(
        margin: const EdgeInsets.only(bottom: 12),
        child: Padding(
          padding: const EdgeInsets.all(14),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text('$title：${cur.round()}'),
              Slider(
                min: min,
                max: max,
                divisions: (max - min).round(),
                value: cur,
                label: cur.round().toString(),
                onChanged: (v) => setState(() => _values[key] = v.round()),
              ),
            ],
          ),
        ),
      );
    }

    if (type == 'string' && spec['enum'] is List) {
      final options = (spec['enum'] as List).cast<String>();
      final cur = (_values[key] as String?) ?? options.first;
      return Card(
        margin: const EdgeInsets.only(bottom: 12),
        child: Padding(
          padding: const EdgeInsets.all(14),
          child: Row(
            children: [
              Expanded(child: Text(title)),
              DropdownMenu<String>(
                initialSelection: cur,
                dropdownMenuEntries: options
                    .map((opt) => DropdownMenuEntry<String>(value: opt, label: opt))
                    .toList(),
                onSelected: (v) {
                  if (v != null) setState(() => _values[key] = v);
                },
              ),
            ],
          ),
        ),
      );
    }

    return const SizedBox.shrink();
  }

  Future<void> _openAssetPicker(String key, List<String> current) async {
    final fiveStarCes = widget.daemon.gallery
        .where((g) => g.category == 'craft_essence' && g.rarity == 5)
        .take(30)
        .toList();
    final chosen = Set<String>.from(current);
    await showDialog<void>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDialogState) => AlertDialog(
          title: const Text('选择 5★ 礼装白名单'),
          content: SizedBox(
            width: 420,
            height: 360,
            child: ListView(
              children: [
                for (final ce in fiveStarCes)
                  CheckboxListTile(
                    title: Text('${ce.displayName} (${ce.assetId})'),
                    value: chosen.contains(ce.assetId),
                    onChanged: (v) => setDialogState(() {
                      if (v == true) {
                        chosen.add(ce.assetId);
                      } else {
                        chosen.remove(ce.assetId);
                      }
                    }),
                  ),
              ],
            ),
          ),
          actions: [
            TextButton(onPressed: () => Navigator.pop(ctx), child: const Text('取消')),
            FilledButton(
              onPressed: () {
                setState(() => _values[key] = chosen.toList());
                Navigator.pop(ctx);
              },
              child: const Text('保存白名单'),
            ),
          ],
        ),
      ),
    );
  }
}
