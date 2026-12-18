import 'dart:convert';
import 'dart:io';
import 'package:flutter/material.dart';
import '../services/daemon_service.dart';

/// Declarative Automation Task Script Editor (`FEAT-CORE-07`):
/// Supports visual step list editing, synchronized raw JSON editing, static guardrail validation,
/// local JSON import/export, Dry-Run step preview, and confirmed live execution.
class ScriptEditorPage extends StatefulWidget {
  final DaemonService daemon;
  const ScriptEditorPage({super.key, required this.daemon});

  @override
  State<ScriptEditorPage> createState() => _ScriptEditorPageState();
}

class _ScriptEditorPageState extends State<ScriptEditorPage> {
  String? _selectedScriptId;
  bool _rawJsonMode = false;
  final TextEditingController _jsonCtrl = TextEditingController();
  final TextEditingController _idCtrl = TextEditingController();
  final TextEditingController _nameCtrl = TextEditingController();
  final TextEditingController _descCtrl = TextEditingController();
  List<Map<String, dynamic>> _steps = [];
  String? _parseError;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) async {
      await widget.daemon.refreshScripts();
      if (mounted && widget.daemon.taskScripts.isNotEmpty) {
        await _selectScript(widget.daemon.taskScripts.first.id);
      }
    });
  }

  @override
  void dispose() {
    _jsonCtrl.dispose();
    _idCtrl.dispose();
    _nameCtrl.dispose();
    _descCtrl.dispose();
    super.dispose();
  }

  Future<void> _selectScript(String id) async {
    final doc = await widget.daemon.loadScriptJson(id);
    if (!mounted || doc == null) return;
    setState(() {
      _selectedScriptId = id;
      _applyDocToEditors(doc);
    });
    await widget.daemon.validateScriptJson(doc);
  }

  void _applyDocToEditors(Map<String, dynamic> doc) {
    _idCtrl.text = (doc['id'] as String?) ?? 'custom-script';
    _nameCtrl.text = (doc['name'] as String?) ?? '自定义脚本';
    _descCtrl.text = (doc['description'] as String?) ?? '';
    final rawSteps = doc['steps'] as List<dynamic>? ?? const [];
    _steps = rawSteps
        .whereType<Map<String, dynamic>>()
        .map((m) => Map<String, dynamic>.from(m))
        .toList();
    _jsonCtrl.text = const JsonEncoder.withIndent('  ').convert(doc);
    _parseError = null;
  }

  Map<String, dynamic>? _currentScriptDoc() {
    if (_rawJsonMode) {
      try {
        final decoded = jsonDecode(_jsonCtrl.text);
        if (decoded is Map<String, dynamic>) {
          _parseError = null;
          return decoded;
        }
        setState(() => _parseError = '顶层 JSON 必须是对象');
        return null;
      } catch (e) {
        setState(() => _parseError = 'JSON 语法错误：$e');
        return null;
      }
    }
    return {
      'schema_version': 'ephemeris.script.v1',
      'id': _idCtrl.text.trim(),
      'name': _nameCtrl.text.trim(),
      'version': '1.0.0',
      'game_id': 'game-fgo-cn',
      'description': _descCtrl.text.trim(),
      'builtin': false,
      'steps': _steps,
    };
  }

  void _syncVisualToJson() {
    final doc = {
      'schema_version': 'ephemeris.script.v1',
      'id': _idCtrl.text.trim(),
      'name': _nameCtrl.text.trim(),
      'version': '1.0.0',
      'game_id': 'game-fgo-cn',
      'description': _descCtrl.text.trim(),
      'builtin': false,
      'steps': _steps,
    };
    _jsonCtrl.text = const JsonEncoder.withIndent('  ').convert(doc);
  }

  void _createNewScript() {
    final ts = DateTime.now().millisecondsSinceEpoch % 100000;
    final doc = <String, dynamic>{
      'schema_version': 'ephemeris.script.v1',
      'id': 'custom-task-$ts',
      'name': '自定义日常任务 #$ts',
      'version': '1.0.0',
      'game_id': 'game-fgo-cn',
      'description': '可自由增删步骤，支持语法与安全护栏校验、Dry-Run 预览及保存复用。',
      'builtin': false,
      'steps': [
        {
          'kind': 'scan_inventory',
          'label': '现行所持 · 仅从者盘点',
          'enabled': true,
          'container_id': 'inventory',
          'asset_category': 'servant',
          'scroll': true,
          'skip_materials': true,
          'auto_navigate': true,
          'apply_in_game_filter': true,
          'max_pages': 0,
        },
        {
          'kind': 'compute_duplicate_stats',
          'label': '双仓重复与未锁异常统计',
          'enabled': true,
          'servant_keep_target': 5,
          'ce_keep_target': 5,
          'cc_keep_target': 1,
          'categories': ['servant', 'craft_essence'],
        },
      ],
    };
    setState(() {
      _selectedScriptId = null;
      _applyDocToEditors(doc);
    });
  }

  void _addStep(String kind) {
    final Map<String, dynamic> step;
    switch (kind) {
      case 'navigate':
        step = {
          'kind': 'navigate',
          'label': '导航至现行所持·从者',
          'enabled': true,
          'container_id': 'inventory',
          'asset_category': 'servant',
        };
        break;
      case 'scan_inventory':
        step = {
          'kind': 'scan_inventory',
          'label': '只读翻页盘点',
          'enabled': true,
          'container_id': 'inventory',
          'asset_category': 'servant',
          'scroll': true,
          'skip_materials': true,
          'auto_navigate': true,
          'apply_in_game_filter': true,
          'max_pages': 0,
        };
        break;
      case 'compute_duplicate_stats':
        step = {
          'kind': 'compute_duplicate_stats',
          'label': '双仓重复数量统计',
          'enabled': true,
          'servant_keep_target': 5,
          'ce_keep_target': 5,
          'cc_keep_target': 1,
          'categories': ['servant', 'craft_essence'],
        };
        break;
      case 'plan_maintenance':
        step = {
          'kind': 'plan_maintenance',
          'label': '核算低/高阶维护计划',
          'enabled': true,
          'include_enhancer': true,
          'include_seller': true,
          'enqueue_high_tier': true,
        };
        break;
      case 'auto_lock':
        step = {
          'kind': 'auto_lock',
          'label': '按需加锁 (默认 Dry-Run)',
          'enabled': true,
          'container_id': 'inventory',
          'asset_category': 'servant',
          'servant_keep_target': 5,
          'ce_keep_target': 5,
          'dry_run': true,
          'max_locks_per_run': 30,
          'max_pages': 60,
          'auto_navigate': true,
          'asset_ids_filter': <String>[],
        };
        break;
      case 'mm_daily_harvest':
        step = {
          'kind': 'mm_daily_harvest',
          'label': 'MementoMori 每日收菜 (默认 Dry-Run)',
          'enabled': true,
          'tasks': <String>[],
          'dry_run': true,
          'only_when_red_dot_present': false,
          'max_fast_battle_runs': 1,
          'max_tower_sweeps': 3,
          'max_arena_battles': 5,
        };
        break;
      case 'present_box_claim':
        step = {
          'kind': 'present_box_claim',
          'label': '礼物箱条件领取 (默认保护圣晶石)',
          'enabled': true,
          'dry_run': true,
          'claim_exp': true,
          'max_exp_stack_size': 4,
          'protect_saint_quartz_and_tickets': true,
          'max_claims_per_run': 50,
        };
        break;
      case 'fp_gacha_pipeline':
        step = {
          'kind': 'fp_gacha_pipeline',
          'label': '友情池连抽 + 满仓清理流水线',
          'enabled': true,
          'dry_run': true,
          'max_ten_rolls': 50,
          'min_fp_reserve': 0,
          'overflow_handler': 'ce_bomb_and_burn_then_resume',
          'max_cleanup_cycles': 5,
        };
        break;
      case 'lottery_open':
        step = {
          'kind': 'lottery_open',
          'label': '无限池自动抽箱',
          'enabled': true,
          'dry_run': true,
          'currency_per_box': 600,
          'current_box_index': 1,
          'max_boxes_per_run': 10,
          'available_currency': 6000,
        };
        break;
      case 'battle_loop':
        step = {
          'kind': 'battle_loop',
          'label': '3T 周回战斗辅助 (零圣晶石回体)',
          'enabled': true,
          'dry_run': true,
          'script_name': '标准 3T 周回模板',
          'max_runs': 3,
          'ap_cost_per_run': 40,
          'allow_saint_quartz_refill': false,
          'apple_kind': 'none_natural_ap_only',
          'max_apples_per_run': 0,
        };
        break;
      case 'wait':
        step = {
          'kind': 'wait',
          'label': '等待 1 秒',
          'enabled': true,
          'ms': 1000,
        };
        break;
      default:
        step = {
          'kind': 'note',
          'label': '日志备注',
          'enabled': true,
          'message': '阶段完成',
        };
    }
    setState(() {
      _steps.add(step);
      _syncVisualToJson();
    });
  }

  Future<void> _exportCurrentScript(BuildContext context) async {
    final doc = _currentScriptDoc();
    if (doc == null) return;
    final id = (doc['id'] as String?) ?? 'script';
    final dir = widget.daemon.scriptsDir ?? Directory.current.path;
    final outPath =
        '$dir${Platform.pathSeparator}${id}_export_${DateTime.now().millisecondsSinceEpoch}.json';
    try {
      await File(outPath).writeAsString(
        const JsonEncoder.withIndent('  ').convert(doc),
      );
      if (context.mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text('已导出脚本 JSON -> $outPath')),
        );
      }
    } catch (e) {
      if (context.mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text('导出失败：$e')),
        );
      }
    }
  }

  Future<void> _importScriptDialog(BuildContext context) async {
    final pathCtrl = TextEditingController();
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('导入任务脚本 JSON'),
        content: TextField(
          controller: pathCtrl,
          decoration: const InputDecoration(
            labelText: '本地 JSON 文件路径',
            hintText: r'例如 C:\Users\...\my-script.json',
            border: OutlineInputBorder(),
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('取消'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(ctx).pop(true),
            child: const Text('导入并加载'),
          ),
        ],
      ),
    );
    if (ok == true && pathCtrl.text.trim().isNotEmpty) {
      try {
        final raw = await File(pathCtrl.text.trim()).readAsString();
        final decoded = jsonDecode(raw) as Map<String, dynamic>;
        setState(() {
          _selectedScriptId = null;
          _applyDocToEditors(decoded);
        });
        await widget.daemon.validateScriptJson(decoded);
      } catch (e) {
        if (context.mounted) {
          ScaffoldMessenger.of(context).showSnackBar(
            SnackBar(content: Text('导入失败：$e')),
          );
        }
      }
    }
    pathCtrl.dispose();
  }

  Future<void> _runCurrentScript(
    BuildContext context, {
    required bool dryRun,
  }) async {
    final doc = _currentScriptDoc();
    if (doc == null) return;
    final val = await widget.daemon.validateScriptJson(doc);
    if (val == null || !val.valid) {
      if (context.mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(content: Text('脚本存在校验错误，请先修正后再运行')),
        );
      }
      return;
    }

    if (!dryRun && val.requiresWriteConfirmation && context.mounted) {
      final confirmed = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: const Text('安全二次确认：脚本包含实机写入步骤'),
          content: const Text(
            '该脚本包含实机写入动作（如按需加锁 dry_run=false）。\n'
            '系统仍会强制执行只加锁绝不解锁、卡框存在性校验、0.995/0.015 置信度门禁与前后截图留证。\n'
            '确认立即执行吗？',
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(ctx).pop(false),
              child: const Text('取消'),
            ),
            FilledButton(
              onPressed: () => Navigator.of(ctx).pop(true),
              child: const Text('确认执行'),
            ),
          ],
        ),
      );
      if (confirmed != true) return;
    }

    await widget.daemon.runScript(
      scriptJson: doc,
      dryRun: dryRun,
      deviceUri: widget.daemon.selectedDeviceUri,
    );
  }

  @override
  Widget build(BuildContext context) {
    final daemon = widget.daemon;
    final validation = daemon.lastScriptValidation;
    final runRes = daemon.lastScriptRunResult;

    return Padding(
      padding: const EdgeInsets.all(16),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          // Left pane: script list
          SizedBox(
            width: 280,
            child: Card(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Padding(
                    padding: const EdgeInsets.all(12),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          '自动化任务脚本',
                          style: Theme.of(context).textTheme.titleMedium,
                        ),
                        const SizedBox(height: 6),
                        Wrap(
                          spacing: 6,
                          runSpacing: 6,
                          children: [
                            FilledButton.tonalIcon(
                              onPressed: _createNewScript,
                              icon: const Icon(Icons.add, size: 16),
                              label: const Text('新建'),
                            ),
                            OutlinedButton.icon(
                              onPressed: () => _importScriptDialog(context),
                              icon: const Icon(Icons.file_open, size: 16),
                              label: const Text('导入'),
                            ),
                            IconButton(
                              tooltip: '刷新脚本列表',
                              icon: const Icon(Icons.refresh, size: 18),
                              onPressed: daemon.refreshScripts,
                            ),
                          ],
                        ),
                      ],
                    ),
                  ),
                  const Divider(height: 1),
                  Expanded(
                    child: ListView.separated(
                      itemCount: daemon.taskScripts.length,
                      separatorBuilder: (_, __) => const Divider(height: 1),
                      itemBuilder: (context, idx) {
                        final s = daemon.taskScripts[idx];
                        final selected = s.id == _selectedScriptId;
                        return ListTile(
                          selected: selected,
                          dense: true,
                          title: Text(
                            s.name,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                          subtitle: Text(
                            '${s.id} · ${s.stepCount} 步${s.builtin ? " · 内置" : ""}',
                            style: const TextStyle(fontSize: 11),
                          ),
                          trailing: s.builtin
                              ? const Icon(Icons.verified_outlined, size: 16)
                              : IconButton(
                                  tooltip: '删除用户脚本',
                                  icon: const Icon(Icons.delete_outline,
                                      size: 16),
                                  onPressed: () => daemon.deleteScript(s.id),
                                ),
                          onTap: () => _selectScript(s.id),
                        );
                      },
                    ),
                  ),
                  if (daemon.scriptsDir != null)
                    Padding(
                      padding: const EdgeInsets.all(8),
                      child: Text(
                        '目录：${daemon.scriptsDir}',
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(
                            fontSize: 10, color: Colors.blueGrey),
                      ),
                    ),
                ],
              ),
            ),
          ),
          const SizedBox(width: 12),
          // Right pane: editor + validation + run output
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                // Toolbar
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    SegmentedButton<bool>(
                      segments: const [
                        ButtonSegment(
                          value: false,
                          icon: Icon(Icons.view_list, size: 16),
                          label: Text('可视化步骤'),
                        ),
                        ButtonSegment(
                          value: true,
                          icon: Icon(Icons.code, size: 16),
                          label: Text('JSON 源码'),
                        ),
                      ],
                      selected: {_rawJsonMode},
                      onSelectionChanged: (s) {
                        final toRaw = s.first;
                        if (toRaw) {
                          _syncVisualToJson();
                          setState(() => _rawJsonMode = true);
                        } else {
                          final parsed = _currentScriptDoc();
                          if (parsed != null) {
                            setState(() {
                              _rawJsonMode = false;
                              _applyDocToEditors(parsed);
                            });
                          }
                        }
                      },
                    ),
                    FilledButton.tonalIcon(
                      onPressed: daemon.connected
                          ? () async {
                              final doc = _currentScriptDoc();
                              if (doc != null) {
                                await daemon.validateScriptJson(doc);
                              }
                            }
                          : null,
                      icon: const Icon(Icons.rule_folder_outlined, size: 18),
                      label: const Text('校验护栏'),
                    ),
                    FilledButton.tonalIcon(
                      onPressed: (daemon.connected && !daemon.scriptBusy)
                          ? () async {
                              final doc = _currentScriptDoc();
                              if (doc != null) {
                                final saved = await daemon.saveScriptJson(doc);
                                if (saved != null && mounted) {
                                  setState(() => _selectedScriptId = saved.id);
                                }
                              }
                            }
                          : null,
                      icon: const Icon(Icons.save_outlined, size: 18),
                      label: const Text('保存脚本'),
                    ),
                    OutlinedButton.icon(
                      onPressed: () => _exportCurrentScript(context),
                      icon: const Icon(Icons.download_outlined, size: 18),
                      label: const Text('导出 JSON'),
                    ),
                    FilledButton.tonalIcon(
                      onPressed: (daemon.connected && !daemon.scriptBusy)
                          ? () => _runCurrentScript(context, dryRun: true)
                          : null,
                      icon: const Icon(Icons.play_circle_outline, size: 18),
                      label: const Text('Dry-Run 预览'),
                    ),
                    FilledButton.icon(
                      onPressed: (daemon.connected && !daemon.scriptBusy)
                          ? () => _runCurrentScript(context, dryRun: false)
                          : null,
                      icon: const Icon(Icons.play_arrow, size: 18),
                      label: Text(daemon.scriptBusy ? '运行中...' : '执行脚本'),
                    ),
                  ],
                ),
                const SizedBox(height: 10),
                if (_parseError != null)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 8),
                    child: Text(
                      _parseError!,
                      style: TextStyle(color: Colors.red.shade700),
                    ),
                  ),
                // Main editor area
                Expanded(
                  flex: 3,
                  child: Card(
                    child: Padding(
                      padding: const EdgeInsets.all(12),
                      child: _rawJsonMode
                          ? TextField(
                              controller: _jsonCtrl,
                              maxLines: null,
                              expands: true,
                              style: const TextStyle(
                                fontFamily: 'Consolas',
                                fontSize: 12.5,
                              ),
                              decoration: const InputDecoration(
                                border: OutlineInputBorder(),
                                hintText: 'ephemeris.script.v1 JSON...',
                              ),
                            )
                          : _buildVisualEditor(context),
                    ),
                  ),
                ),
                const SizedBox(height: 8),
                // Validation + Execution outcome panel
                Expanded(
                  flex: 2,
                  child: Row(
                    children: [
                      Expanded(
                        child: Card(
                          child: Padding(
                            padding: const EdgeInsets.all(10),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(
                                  validation == null
                                      ? '语法与安全护栏校验'
                                      : '校验结果：${validation.valid ? "通过 ✓" : "未通过 ✗"} · ${validation.stepCount} 步${validation.requiresWriteConfirmation ? " · 含写操作需二次确认" : ""}',
                                  style: TextStyle(
                                    fontWeight: FontWeight.bold,
                                    color: validation == null
                                        ? null
                                        : (validation.valid
                                            ? Colors.green.shade700
                                            : Colors.red.shade700),
                                  ),
                                ),
                                const Divider(),
                                Expanded(
                                  child: validation == null ||
                                          validation.issues.isEmpty
                                      ? const Text(
                                          '所有步骤均符合 ephemeris.script.v1 规范与 Fail-Closed 安全护栏。',
                                          style: TextStyle(
                                              fontSize: 12,
                                              color: Colors.blueGrey),
                                        )
                                      : ListView.builder(
                                          itemCount: validation.issues.length,
                                          itemBuilder: (_, i) {
                                            final iss = validation.issues[i];
                                            final isErr =
                                                iss.severity == 'error';
                                            return Text(
                                              '[${iss.severity.toUpperCase()}]'
                                              '${iss.stepIndex != null ? " 步骤#${iss.stepIndex! + 1}" : ""} '
                                              '${iss.code}: ${iss.message}',
                                              style: TextStyle(
                                                fontSize: 12,
                                                color: isErr
                                                    ? Colors.red.shade700
                                                    : Colors.orange.shade800,
                                              ),
                                            );
                                          },
                                        ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Card(
                          child: Padding(
                            padding: const EdgeInsets.all(10),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(
                                  runRes == null
                                      ? '执行 / Dry-Run 步骤回放'
                                      : '${runRes.dryRun ? "Dry-Run 预览" : "实机执行"}：${runRes.succeeded ? "成功 ✓" : "中止 ✗"} (${runRes.elapsedMs}ms)',
                                  style: const TextStyle(
                                      fontWeight: FontWeight.bold),
                                ),
                                const Divider(),
                                Expanded(
                                  child: runRes == null
                                      ? const Text(
                                          '点击「Dry-Run 预览」可零触控预演全部步骤并预览本地账本统计。',
                                          style: TextStyle(
                                              fontSize: 12,
                                              color: Colors.blueGrey),
                                        )
                                      : ListView.builder(
                                          itemCount: runRes.steps.length,
                                          itemBuilder: (_, i) {
                                            final st = runRes.steps[i];
                                            return Padding(
                                              padding: const EdgeInsets.only(
                                                  bottom: 4),
                                              child: Text(
                                                '#${st.stepIndex + 1} [${st.status}] ${st.label}: ${st.detail}',
                                                style: TextStyle(
                                                  fontSize: 12,
                                                  color: st.status == 'FAILED'
                                                      ? Colors.red.shade700
                                                      : null,
                                                ),
                                              ),
                                            );
                                          },
                                        ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildVisualEditor(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            SizedBox(
              width: 220,
              child: TextField(
                controller: _idCtrl,
                decoration: const InputDecoration(
                  labelText: '脚本 ID (小写/数字/-/_)',
                  isDense: true,
                  border: OutlineInputBorder(),
                ),
              ),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: TextField(
                controller: _nameCtrl,
                decoration: const InputDecoration(
                  labelText: '脚本名称',
                  isDense: true,
                  border: OutlineInputBorder(),
                ),
              ),
            ),
          ],
        ),
        const SizedBox(height: 8),
        TextField(
          controller: _descCtrl,
          decoration: const InputDecoration(
            labelText: '脚本说明',
            isDense: true,
            border: OutlineInputBorder(),
          ),
        ),
        const SizedBox(height: 8),
        Wrap(
          spacing: 6,
          runSpacing: 6,
          children: [
            const Text('添加步骤：',
                style: TextStyle(fontWeight: FontWeight.w600)),
            ActionChip(
              label: const Text('+ 盘点'),
              onPressed: () => _addStep('scan_inventory'),
            ),
            ActionChip(
              label: const Text('+ 重复统计'),
              onPressed: () => _addStep('compute_duplicate_stats'),
            ),
            ActionChip(
              label: const Text('+ 维护计划'),
              onPressed: () => _addStep('plan_maintenance'),
            ),
            ActionChip(
              label: const Text('+ 按需加锁'),
              onPressed: () => _addStep('auto_lock'),
            ),
            ActionChip(
              label: const Text('+ MM 收菜'),
              onPressed: () => _addStep('mm_daily_harvest'),
            ),
            ActionChip(
              label: const Text('+ 礼物箱'),
              onPressed: () => _addStep('present_box_claim'),
            ),
            ActionChip(
              label: const Text('+ 友情池'),
              onPressed: () => _addStep('fp_gacha_pipeline'),
            ),
            ActionChip(
              label: const Text('+ 无限池'),
              onPressed: () => _addStep('lottery_open'),
            ),
            ActionChip(
              label: const Text('+ 3T周回'),
              onPressed: () => _addStep('battle_loop'),
            ),
            ActionChip(
              label: const Text('+ 导航'),
              onPressed: () => _addStep('navigate'),
            ),
            ActionChip(
              label: const Text('+ 等待'),
              onPressed: () => _addStep('wait'),
            ),
            ActionChip(
              label: const Text('+ 备注'),
              onPressed: () => _addStep('note'),
            ),
          ],
        ),
        const SizedBox(height: 6),
        Expanded(
          child: ListView.builder(
            itemCount: _steps.length,
            itemBuilder: (context, idx) {
              final st = _steps[idx];
              final kind = (st['kind'] as String?) ?? 'note';
              final enabled = (st['enabled'] as bool?) ?? true;
              final label = (st['label'] as String?) ?? kind;
              return Card(
                margin: const EdgeInsets.only(bottom: 6),
                child: ListTile(
                  dense: true,
                  leading: Checkbox(
                    value: enabled,
                    onChanged: (v) {
                      setState(() {
                        st['enabled'] = v ?? true;
                        _syncVisualToJson();
                      });
                    },
                  ),
                  title: Text('#${idx + 1} [$kind] $label'),
                  subtitle: Text(
                    _summarizeStep(st),
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontSize: 11),
                  ),
                  trailing: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      if (kind == 'auto_lock')
                        FilterChip(
                          label: Text(
                            (st['dry_run'] as bool? ?? true)
                                ? 'Dry-Run'
                                : '实机写入',
                            style: const TextStyle(fontSize: 10),
                          ),
                          selected: !(st['dry_run'] as bool? ?? true),
                          visualDensity: VisualDensity.compact,
                          onSelected: (live) {
                            setState(() {
                              st['dry_run'] = !live;
                              _syncVisualToJson();
                            });
                          },
                        ),
                      IconButton(
                        tooltip: '上移',
                        icon: const Icon(Icons.arrow_upward, size: 16),
                        onPressed: idx > 0
                            ? () {
                                setState(() {
                                  final item = _steps.removeAt(idx);
                                  _steps.insert(idx - 1, item);
                                  _syncVisualToJson();
                                });
                              }
                            : null,
                      ),
                      IconButton(
                        tooltip: '下移',
                        icon: const Icon(Icons.arrow_downward, size: 16),
                        onPressed: idx + 1 < _steps.length
                            ? () {
                                setState(() {
                                  final item = _steps.removeAt(idx);
                                  _steps.insert(idx + 1, item);
                                  _syncVisualToJson();
                                });
                              }
                            : null,
                      ),
                      IconButton(
                        tooltip: '删除步骤',
                        icon: const Icon(Icons.close, size: 16),
                        onPressed: () {
                          setState(() {
                            _steps.removeAt(idx);
                            _syncVisualToJson();
                          });
                        },
                      ),
                    ],
                  ),
                ),
              );
            },
          ),
        ),
      ],
    );
  }

  static String _summarizeStep(Map<String, dynamic> st) {
    final kind = st['kind'];
    switch (kind) {
      case 'scan_inventory':
        return '容器=${st['container_id']} · 分类=${st['asset_category']} · 翻页=${st['scroll']} · 筛选=${st['apply_in_game_filter']}';
      case 'navigate':
        return '目标=${st['container_id']} / ${st['asset_category']}';
      case 'compute_duplicate_stats':
        return '从者保留=${st['servant_keep_target'] ?? 5} · 礼装保留=${st['ce_keep_target'] ?? 5}';
      case 'plan_maintenance':
        return '强化=${st['include_enhancer'] ?? true} · 变还=${st['include_seller'] ?? true} · 入队高阶=${st['enqueue_high_tier'] ?? true}';
      case 'auto_lock':
        return '容器=${st['container_id']} · 分类=${st['asset_category']} · dry_run=${st['dry_run'] ?? true} · 上限=${st['max_locks_per_run'] ?? 30}';
      case 'mm_daily_harvest':
        return 'MementoMori 收菜 · dry_run=${st['dry_run'] ?? true} · 红点过滤=${st['only_when_red_dot_present'] ?? false} · 零花钻锁定';
      case 'present_box_claim':
        return '礼物箱条件领取 · dry_run=${st['dry_run'] ?? true} · 种火≤${st['max_exp_stack_size'] ?? 4} · 圣晶石保护=${st['protect_saint_quartz_and_tickets'] ?? true}';
      case 'fp_gacha_pipeline':
        return '友情池连抽 · dry_run=${st['dry_run'] ?? true} · 最多 ${st['max_ten_rolls'] ?? 50}×10连 · 满仓=${st['overflow_handler'] ?? 'ce_bomb_and_burn_then_resume'}';
      case 'lottery_open':
        return '无限池抽箱 · dry_run=${st['dry_run'] ?? true} · 起始第 ${st['current_box_index'] ?? 1} 箱 · 上限 ${st['max_boxes_per_run'] ?? 10} 箱';
      case 'battle_loop':
        return '周回战斗 · dry_run=${st['dry_run'] ?? true} · ${st['max_runs'] ?? 3} 轮 · 苹果=${st['apple_kind'] ?? 'none_natural_ap_only'} · 零圣晶石回体';
      case 'wait':
        return '等待 ${st['ms'] ?? 0} ms';
      default:
        return (st['message'] as String?) ?? '';
    }
  }
}
