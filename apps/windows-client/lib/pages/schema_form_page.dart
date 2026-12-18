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
  final TextEditingController _bundlePathCtrl = TextEditingController();
  final TextEditingController _bundleShaCtrl = TextEditingController();

  static const Map<String, String> _pluginLabels = {
    'fgo-card-seller': '灵基变还',
    'fgo-card-enhancer': '强化与搓丸子',
    'fgo-present-box': '礼物箱领取',
    'fgo-fp-gacha': '友情池连抽',
    'fgo-lottery-farmer': '无限池抽箱',
    'mm-daily-routine': 'MM 日常收菜',
  };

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
    'fgo-present-box': {
      'title': 'fgo-present-box（礼物箱条件领取 · FEAT-V2-01）配置',
      'properties': {
        'dry_run': {
          'type': 'boolean',
          'title': '默认 Dry-Run 仅预览待领清单（关闭才允许实机点击）',
          'default': true,
        },
        'claim_exp': {
          'type': 'boolean',
          'title': '按堆叠上限自动领取经验值种火',
          'default': true,
        },
        'max_exp_stack_size': {
          'type': 'integer',
          'title': '单条种火领取堆叠上限（超出则保留在礼物箱屯仓）',
          'minimum': 1,
          'maximum': 25,
          'default': 4,
        },
        'claim_non_slot_currencies': {
          'type': 'boolean',
          'title': '领取绿方 / 友情点 / QP / 素材（不占卡槽）',
          'default': true,
        },
        'protect_saint_quartz_and_tickets': {
          'type': 'boolean',
          'title': '圣晶石与呼符硬保护（默认留存礼物箱绝不自动领取）',
          'default': true,
        },
        'min_free_servant_slots': {
          'type': 'integer',
          'title': '现行所持从者/种火安全预留空位（低于即 Fail-Closed 停机）',
          'minimum': 5,
          'maximum': 100,
          'default': 15,
        },
        'max_claims_per_run': {
          'type': 'integer',
          'title': '单轮最多领取条数上限',
          'minimum': 1,
          'maximum': 200,
          'default': 50,
        },
      },
    },
    'fgo-fp-gacha': {
      'title': 'fgo-fp-gacha（友情池连抽与满仓清理 · FEAT-V2-01）配置',
      'properties': {
        'dry_run': {
          'type': 'boolean',
          'title': '默认 Dry-Run 仅演练抽卡与清理流水线',
          'default': true,
        },
        'include_daily_free_roll': {
          'type': 'boolean',
          'title': '优先消耗每日免费 10 连',
          'default': true,
        },
        'max_ten_rolls': {
          'type': 'integer',
          'title': '单轮最多执行 10 连次数（硬锁定友情池，严禁碰圣晶石池）',
          'minimum': 1,
          'maximum': 200,
          'default': 50,
        },
        'overflow_handler': {
          'type': 'string',
          'title': '满仓后自动清理交接策略',
          'enum': [
            'ce_bomb_and_burn_then_resume',
            'ce_bomb_then_resume',
            'burn_low_star_then_resume',
            'stop_only',
          ],
          'default': 'ce_bomb_and_burn_then_resume',
        },
        'max_cleanup_cycles': {
          'type': 'integer',
          'title': '单轮最大满仓自动清理循环次数',
          'minimum': 0,
          'maximum': 25,
          'default': 5,
        },
        'protect_fp_rare_servants': {
          'type': 'boolean',
          'title': '永久硬保护友情池稀有从者（安哥拉曼纽/莉莉/哈贝喵/织田信胜/玛丽·安宁）',
          'default': true,
        },
      },
    },
    'fgo-lottery-farmer': {
      'title': 'fgo-lottery-farmer（无限池抽箱与周回 · FEAT-V2-02）配置',
      'properties': {
        'dry_run': {
          'type': 'boolean',
          'title': '默认 Dry-Run 仅演练抽箱规划',
          'default': true,
        },
        'current_box_index': {
          'type': 'integer',
          'title': '当前所在箱号（1~10 箱允许大奖重置，11+ 箱抽空重置支持百连）',
          'minimum': 1,
          'maximum': 200,
          'default': 1,
        },
        'early_reset_until_box': {
          'type': 'integer',
          'title': '大奖提前重置截至箱号（0=全箱抽空）',
          'minimum': 0,
          'maximum': 10,
          'default': 10,
        },
        'max_boxes_per_run': {
          'type': 'integer',
          'title': '单轮最多抽箱数上限',
          'minimum': 1,
          'maximum': 100,
          'default': 20,
        },
        'max_present_box_entries_before_pause': {
          'type': 'integer',
          'title': '礼物箱安全水位上限（最高 390 / 400）',
          'minimum': 100,
          'maximum': 390,
          'default': 350,
        },
        'on_box_full': {
          'type': 'string',
          'title': '礼物箱触及水位时的处理策略',
          'enum': ['stop_fail_closed', 'handoff_present_box_and_ce_bomb'],
          'default': 'stop_fail_closed',
        },
      },
    },
    'mm-daily-routine': {
      'title': 'mm-daily-routine（MementoMori 每日收菜 · FEAT-V2-03）配置',
      'properties': {
        'dry_run': {
          'type': 'boolean',
          'title': 'Cron 定时触发时默认 Dry-Run 试运行（零花钻护栏永久锁定）',
          'default': true,
        },
        'only_when_red_dot_present': {
          'type': 'boolean',
          'title': '仅在检测到红点徽标时进入对应模块',
          'default': false,
        },
        'max_tower_sweeps': {
          'type': 'integer',
          'title': '无穷之塔每日免费扫荡上限',
          'minimum': 1,
          'maximum': 3,
          'default': 3,
        },
        'max_arena_battles': {
          'type': 'integer',
          'title': '竞技场每日免费挑战上限',
          'minimum': 1,
          'maximum': 5,
          'default': 5,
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
    _bundlePathCtrl.dispose();
    _bundleShaCtrl.dispose();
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
              Wrap(
                spacing: 6,
                runSpacing: 6,
                children: _pluginLabels.entries
                    .map(
                      (e) => ChoiceChip(
                        label: Text(e.value),
                        selected: _selectedPlugin == e.key,
                        onSelected: (sel) {
                          if (!sel) return;
                          setState(() => _selectedPlugin = e.key);
                          _loadCurrentConfig();
                        },
                      ),
                    )
                    .toList(),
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
          const SizedBox(height: 12),
          // V2 FGO Extension Planners Dry-Run Sandbox (`FEAT-V2-01` / `FEAT-V2-02`)
          Card(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    'FGO V2 扩展插件规划演练台（Dry-Run · 零圣晶石红线保护）',
                    style: Theme.of(context).textTheme.titleMedium,
                  ),
                  const SizedBox(height: 8),
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    children: [
                      FilledButton.tonalIcon(
                        onPressed: (daemon.connected && !daemon.v2PlannerBusy)
                            ? () => daemon.runFgoV2Planner('fgo-present-box')
                            : null,
                        icon: const Icon(Icons.card_giftcard, size: 18),
                        label: const Text('演练礼物箱领取'),
                      ),
                      FilledButton.tonalIcon(
                        onPressed: (daemon.connected && !daemon.v2PlannerBusy)
                            ? () => daemon.runFgoV2Planner('fgo-fp-gacha')
                            : null,
                        icon: const Icon(Icons.auto_awesome, size: 18),
                        label: const Text('演练友情池连抽'),
                      ),
                      FilledButton.tonalIcon(
                        onPressed: (daemon.connected && !daemon.v2PlannerBusy)
                            ? () => daemon.runFgoV2Planner('fgo-lottery-open')
                            : null,
                        icon: const Icon(Icons.inventory_2_outlined, size: 18),
                        label: const Text('演练无限池抽箱'),
                      ),
                      FilledButton.tonalIcon(
                        onPressed: (daemon.connected && !daemon.v2PlannerBusy)
                            ? () => daemon.runFgoV2Planner('fgo-battle-loop')
                            : null,
                        icon: const Icon(Icons.sports_martial_arts, size: 18),
                        label: const Text('演练 3T 周回脚本'),
                      ),
                    ],
                  ),
                  if (daemon.lastV2PlanSummary != null) ...[
                    const SizedBox(height: 10),
                    Container(
                      width: double.infinity,
                      padding: const EdgeInsets.all(10),
                      decoration: BoxDecoration(
                        color: Colors.blueGrey.shade50,
                        borderRadius: BorderRadius.circular(8),
                        border: Border.all(color: Colors.blueGrey.shade200),
                      ),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            '${daemon.lastV2PlanSummary!.title}：${daemon.lastV2PlanSummary!.summary}',
                            style: const TextStyle(fontWeight: FontWeight.w600),
                          ),
                          for (final note
                              in daemon.lastV2PlanSummary!.safetyNotes)
                            Padding(
                              padding: const EdgeInsets.only(top: 4),
                              child: Text(
                                '· $note',
                                style: const TextStyle(fontSize: 12),
                              ),
                            ),
                        ],
                      ),
                    ),
                  ],
                ],
              ),
            ),
          ),
          const SizedBox(height: 12),
          // Portable Local-First Config & Scripts Bundle (`FEAT-V2-04`)
          Card(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    '本地便携配置、策略与脚本快照备份 / 恢复 (FEAT-V2-04)',
                    style: Theme.of(context).textTheme.titleMedium,
                  ),
                  const SizedBox(height: 8),
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: [
                      FilledButton.icon(
                        onPressed: (daemon.connected && !daemon.v2PlannerBusy)
                            ? () async {
                                final exported =
                                    await daemon.exportConfigBundle();
                                if (exported != null && mounted) {
                                  _bundlePathCtrl.text = exported.bundlePath;
                                  _bundleShaCtrl.text = exported.sha256;
                                }
                              }
                            : null,
                        icon: const Icon(Icons.backup_outlined, size: 18),
                        label: const Text('一键导出脱敏配置包'),
                      ),
                      if (daemon.lastBundleExport != null)
                        Text(
                          '已导出：账号 ${daemon.lastBundleExport!.accountCount} · 策略 ${daemon.lastBundleExport!.retentionPolicyCount} · 定时 ${daemon.lastBundleExport!.cronScheduleCount} · 自定义脚本 ${daemon.lastBundleExport!.customScriptCount}',
                          style: const TextStyle(
                              fontSize: 12, color: Colors.green),
                        ),
                    ],
                  ),
                  const SizedBox(height: 10),
                  Row(
                    children: [
                      Expanded(
                        flex: 3,
                        child: TextField(
                          controller: _bundlePathCtrl,
                          decoration: const InputDecoration(
                            labelText: '配置快照包路径 (ephemeris-bundle-*.json)',
                            isDense: true,
                            border: OutlineInputBorder(),
                          ),
                        ),
                      ),
                      const SizedBox(width: 8),
                      Expanded(
                        flex: 2,
                        child: TextField(
                          controller: _bundleShaCtrl,
                          decoration: const InputDecoration(
                            labelText: '可选 SHA-256 校验值',
                            isDense: true,
                            border: OutlineInputBorder(),
                          ),
                        ),
                      ),
                      const SizedBox(width: 8),
                      OutlinedButton(
                        onPressed: (daemon.connected && !daemon.v2PlannerBusy)
                            ? () {
                                final p = _bundlePathCtrl.text.trim();
                                if (p.isEmpty) return;
                                daemon.importConfigBundle(
                                  bundlePath: p,
                                  dryRun: true,
                                  expectedSha256: _bundleShaCtrl.text,
                                );
                              }
                            : null,
                        child: const Text('预检'),
                      ),
                      const SizedBox(width: 6),
                      FilledButton.tonal(
                        onPressed: (daemon.connected && !daemon.v2PlannerBusy)
                            ? () {
                                final p = _bundlePathCtrl.text.trim();
                                if (p.isEmpty) return;
                                daemon.importConfigBundle(
                                  bundlePath: p,
                                  dryRun: false,
                                  expectedSha256: _bundleShaCtrl.text,
                                );
                              }
                            : null,
                        child: const Text('导入恢复'),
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
