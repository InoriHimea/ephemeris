import 'package:flutter/material.dart';
import '../services/daemon_service.dart';

/// Persisted JSON Schema (Draft 2020-12) dynamic plugin configuration form renderer (`FEAT-UI-04`),
/// `.epkg` Wasm sandbox plugin manager (`FEAT-PLUG-01/02`), and offline `.ephpack` sync (`FEAT-FGO-01`).
class SchemaFormPage extends StatefulWidget {
  final DaemonService daemon;
  const SchemaFormPage({super.key, required this.daemon});

  @override
  State<SchemaFormPage> createState() => _SchemaFormPageState();
}

class _SchemaFormPageState extends State<SchemaFormPage> {
  String _selectedPlugin = 'fgo-card-seller';
  final TextEditingController _epkgPathCtrl = TextEditingController();
  final TextEditingController _proxyCtrl = TextEditingController();

  static const Map<String, Map<String, dynamic>> _schemas = {
    'fgo-card-seller': {
      'title': 'fgo-card-seller（灵基变还安全清仓）配置',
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
        'burn_low_star_np5_overflow': {
          'type': 'boolean',
          'title': '一级自动变还双仓已满宝的 1★~3★ 常规溢出从者（硬保护友情极稀有）',
          'default': true,
        },
        'burn_three_star_ces': {
          'type': 'boolean',
          'title': '将超出水位的非千里眼 3★ 普通礼装变还换绿方（关闭则优先留给搓丸子）',
          'default': false,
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
    },
    'fgo-card-enhancer': {
      'title': 'fgo-card-enhancer（强化、升宝与搓小丸子）配置',
      'properties': {
        'enable_low_star_np5': {
          'type': 'boolean',
          'title': '一级自动执行 1★~3★ 常规从者升宝（自动跳过友情池稀有）',
          'default': true,
        },
        'enable_ce_bomb': {
          'type': 'boolean',
          'title': '一级自动执行低星礼装搓小丸子（Lv.50/55 CE Bomb）',
          'default': true,
        },
        'three_star_ce_route': {
          'type': 'string',
          'title': '3★ 普通非千里眼礼装分流去向',
          'enum': ['feed_ce_bomb', 'burn_mana_prism', 'keep'],
          'default': 'feed_ce_bomb',
        },
        'propose_high_star_np_upgrade': {
          'type': 'boolean',
          'title': '发现 4★/5★ 重复从者时生成「二级待审阅升宝建议」',
          'default': true,
        },
        'propose_high_star_ce_mlb': {
          'type': 'boolean',
          'title': '发现 ≥5 张 4★/5★ 礼装时生成「二级待审阅满破建议」',
          'default': true,
        },
      },
    },
  };

  Map<String, dynamic> _values = {};
  bool _loading = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _loadCurrentConfig());
  }

  @override
  void dispose() {
    _epkgPathCtrl.dispose();
    _proxyCtrl.dispose();
    super.dispose();
  }

  Future<void> _loadCurrentConfig() async {
    setState(() => _loading = true);
    final saved = await widget.daemon.loadPluginConfig(_selectedPlugin);
    final props = (_schemas[_selectedPlugin]!['properties']
        as Map<String, dynamic>);
    final merged = <String, dynamic>{};
    for (final entry in props.entries) {
      final spec = entry.value as Map<String, dynamic>;
      if (saved.containsKey(entry.key)) {
        merged[entry.key] = saved[entry.key];
      } else if (spec['type'] == 'array') {
        merged[entry.key] = <String>[];
      } else {
        merged[entry.key] = spec['default'];
      }
    }
    if (mounted) {
      setState(() {
        _values = merged;
        _loading = false;
      });
    }
  }

  Future<void> _saveCurrentConfig(BuildContext context) async {
    final ok = await widget.daemon.savePluginConfig(_selectedPlugin, _values);
    if (context.mounted && ok) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(
            '已持久化保存 $_selectedPlugin 配置至账号 ${widget.daemon.activeAccountId}',
          ),
        ),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final daemon = widget.daemon;
    final schema = _schemas[_selectedPlugin]!;
    final props = schema['properties'] as Map<String, dynamic>;

    return Padding(
      padding: const EdgeInsets.all(16),
      child: ListView(
        children: [
          Wrap(
            spacing: 12,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Text(
                '插件策略配置与扩展管理 (${daemon.activeAccountId})',
                style: Theme.of(context).textTheme.headlineSmall,
              ),
              SegmentedButton<String>(
                segments: const [
                  ButtonSegment(
                    value: 'fgo-card-seller',
                    label: Text('灵基变还'),
                  ),
                  ButtonSegment(
                    value: 'fgo-card-enhancer',
                    label: Text('强化与搓丸子'),
                  ),
                ],
                selected: {_selectedPlugin},
                onSelectionChanged: (s) {
                  setState(() => _selectedPlugin = s.first);
                  _loadCurrentConfig();
                },
              ),
              FilledButton.icon(
                onPressed: (daemon.connected && !_loading)
                    ? () => _saveCurrentConfig(context)
                    : null,
                icon: const Icon(Icons.save_outlined, size: 18),
                label: const Text('持久化保存配置'),
              ),
            ],
          ),
          const SizedBox(height: 12),
          if (_loading)
            const LinearProgressIndicator()
          else
            for (final entry in props.entries)
              _buildField(entry.key, entry.value as Map<String, dynamic>),
          const SizedBox(height: 16),
          // .epkg Wasm Sandbox Plugin Manager
          Card(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Text(
                        'Wasmtime .epkg 插件沙箱管理 (${daemon.installedPlugins.length})',
                        style: Theme.of(context).textTheme.titleMedium,
                      ),
                      const Spacer(),
                      IconButton(
                        tooltip: '刷新已安装插件',
                        icon: const Icon(Icons.refresh, size: 18),
                        onPressed: daemon.connected
                            ? daemon.refreshInstalledPlugins
                            : null,
                      ),
                    ],
                  ),
                  const SizedBox(height: 8),
                  Row(
                    children: [
                      Expanded(
                        child: TextField(
                          controller: _epkgPathCtrl,
                          decoration: const InputDecoration(
                            labelText: '本地 .epkg 插件包路径（正式模式校验 Ed25519 签名）',
                            isDense: true,
                            border: OutlineInputBorder(),
                          ),
                        ),
                      ),
                      const SizedBox(width: 8),
                      FilledButton.tonalIcon(
                        onPressed: daemon.connected
                            ? () async {
                                final p = _epkgPathCtrl.text.trim();
                                if (p.isEmpty) return;
                                await daemon.installEpkgPlugin(p);
                              }
                            : null,
                        icon: const Icon(Icons.extension_outlined, size: 18),
                        label: const Text('安装并热加载'),
                      ),
                    ],
                  ),
                  if (daemon.installedPlugins.isNotEmpty) ...[
                    const SizedBox(height: 8),
                    for (final pl in daemon.installedPlugins)
                      ListTile(
                        dense: true,
                        leading: Icon(
                          pl.signatureVerified
                              ? Icons.verified
                              : Icons.developer_mode,
                          color: pl.signatureVerified
                              ? Colors.green
                              : Colors.amber.shade700,
                        ),
                        title: Text('${pl.name} (${pl.pluginId} v${pl.version})'),
                        subtitle: Text(
                          '游戏：${pl.gameId} · 签名校验：${pl.signatureVerified ? "Ed25519 通过" : "DEV 未签名"}',
                        ),
                      ),
                  ],
                ],
              ),
            ),
          ),
          const SizedBox(height: 12),
          // Feature Pack Sync (`FEAT-FGO-01`)
          Card(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    'FGO 国服离线特征包与千里眼 EX 同步 (当前：${daemon.packVersion ?? "内置"})',
                    style: Theme.of(context).textTheme.titleMedium,
                  ),
                  const SizedBox(height: 8),
                  Row(
                    children: [
                      Expanded(
                        child: TextField(
                          controller: _proxyCtrl,
                          decoration: const InputDecoration(
                            labelText: '可选 HTTP / SOCKS5 代理（如 http://127.0.0.1:7890，留空直连）',
                            isDense: true,
                            border: OutlineInputBorder(),
                          ),
                        ),
                      ),
                      const SizedBox(width: 8),
                      FilledButton.tonalIcon(
                        onPressed: (daemon.connected && !daemon.busy)
                            ? () => daemon.syncAssetsPack(
                                  proxy: _proxyCtrl.text,
                                )
                            : null,
                        icon: const Icon(Icons.sync, size: 18),
                        label: const Text('触发同步/重建'),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildField(String key, Map<String, dynamic> spec) {
    final title = (spec['title'] as String?) ?? key;
    final uiWidget = spec['x-ui-widget'] as String?;

    if (uiWidget == 'asset_whitelist_picker') {
      final rawList = _values[key];
      final selected = rawList is List
          ? rawList.map((e) => e.toString()).toList()
          : <String>[];
      return Card(
        margin: const EdgeInsets.only(bottom: 10),
        child: ListTile(
          title: Text(title),
          subtitle: Text(
            selected.isEmpty
                ? '当前未勾选任何 5★ 礼装（全部只读保护）'
                : selected.join(', '),
          ),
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
        margin: const EdgeInsets.only(bottom: 10),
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
      final cur = ((_values[key] as num?) ?? (spec['default'] as num? ?? min))
          .toDouble()
          .clamp(min, max);
      return Card(
        margin: const EdgeInsets.only(bottom: 10),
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
      final cur = options.contains(_values[key])
          ? (_values[key] as String)
          : options.first;
      return Card(
        margin: const EdgeInsets.only(bottom: 10),
        child: Padding(
          padding: const EdgeInsets.all(14),
          child: Row(
            children: [
              Expanded(child: Text(title)),
              DropdownButton<String>(
                value: cur,
                items: options
                    .map((opt) =>
                        DropdownMenuItem<String>(value: opt, child: Text(opt)))
                    .toList(),
                onChanged: (v) {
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
        .take(60)
        .toList();
    final chosen = Set<String>.from(current);
    await showDialog<void>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDialogState) => AlertDialog(
          title: const Text('选择 5★ 礼装白名单'),
          content: SizedBox(
            width: 440,
            height: 380,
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
            TextButton(
              onPressed: () => Navigator.pop(ctx),
              child: const Text('取消'),
            ),
            FilledButton(
              onPressed: () {
                setState(() => _values[key] = chosen.toList());
                Navigator.pop(ctx);
              },
              child: const Text('确定（别忘了点击保存配置）'),
            ),
          ],
        ),
      ),
    );
  }
}
