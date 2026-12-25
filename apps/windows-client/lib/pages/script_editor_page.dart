import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;
import 'package:flutter/material.dart';
import '../models/ephemeris_models.dart';
import '../services/daemon_service.dart';

/// Three-pane Visual Automation Script & Auto-Crop Workbench (`FEAT-CORE-07` / `ephemeris.script.v2`):
/// - Left pane: Script list & persistent per-game Cropped Element Library (with 1-click `+ If` / `+ Action` / `+ AI 判断`).
/// - Center pane: Visual step orchestrator (`UiAction`, `IfCondition`, `PriorityLoop`, `AiDecision`, and built-in steps) + raw JSON sync + validation & Dry-Run replay.
/// - Right pane: Game-bound `1920x1080` screenshot capture, automatic UI element detection/cropping (buttons, headers, badges, price guards), and interactive marquee cropping.
class ScriptEditorPage extends StatefulWidget {
  final DaemonService daemon;
  const ScriptEditorPage({super.key, required this.daemon});

  @override
  State<ScriptEditorPage> createState() => _ScriptEditorPageState();
}

class _ScriptEditorPageState extends State<ScriptEditorPage> {
  static const List<(String, String)> _supportedGames = [
    ('game-fgo-cn', 'FGO 国服'),
    ('game-mementomori', 'MementoMori'),
    ('game-pcr-tw', '公主连结台服'),
  ];

  String? _selectedScriptId;
  int _leftTabIndex = 0; // 0 = 脚本列表, 1 = 元素素材库
  bool _rawJsonMode = false;
  bool _showWorkbench = true;
  bool _showForbiddenZones = true;
  String _candidateFilter = 'all';
  String _gameId = 'game-mementomori';
  String _schemaVersion = 'ephemeris.script.v2';

  final TextEditingController _jsonCtrl = TextEditingController();
  final TextEditingController _idCtrl = TextEditingController();
  final TextEditingController _nameCtrl = TextEditingController();
  final TextEditingController _descCtrl = TextEditingController();

  // Right-pane crop inspector state
  final TextEditingController _cropNameCtrl = TextEditingController();
  final TextEditingController _cropIdCtrl = TextEditingController();
  String _cropKind = 'button';
  String? _selectedCandidateId;
  ScriptRectModel? _activeCropRect;
  Offset? _dragStartLogical;

  List<Map<String, dynamic>> _elements = [];
  List<Map<String, dynamic>> _steps = [];
  String? _parseError;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) async {
      await widget.daemon.refreshAiConfig();
      await widget.daemon.refreshScripts();
      await widget.daemon.refreshScriptElements();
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
    _cropNameCtrl.dispose();
    _cropIdCtrl.dispose();
    super.dispose();
  }

  static String _shortGameTag(String gid) {
    switch (gid) {
      case 'game-mementomori':
        return 'MM';
      case 'game-pcr-tw':
        return 'PCR';
      default:
        return 'FGO';
    }
  }

  static String _kindLabel(String kind) {
    switch (kind) {
      case 'title_header':
        return '标题文字';
      case 'badge_indicator':
        return '红点角标';
      case 'price_guard':
        return '价格护栏';
      default:
        return '操作按钮';
    }
  }

  static Color _kindColor(String kind) {
    switch (kind) {
      case 'title_header':
        return Colors.cyanAccent;
      case 'badge_indicator':
        return Colors.orangeAccent;
      case 'price_guard':
        return Colors.purpleAccent;
      default:
        return Colors.lightGreenAccent;
    }
  }

  bool _usesV2Features() {
    if (_elements.isNotEmpty) return true;
    for (final s in _steps) {
      final k = s['kind'];
      if (k == 'ui_action' ||
          k == 'if_condition' ||
          k == 'priority_loop' ||
          k == 'ai_decision') {
        return true;
      }
    }
    return _schemaVersion == 'ephemeris.script.v2';
  }

  bool _hasExplicitAiNodes([List<dynamic>? list]) {
    final target = list ?? _steps;
    for (final raw in target) {
      if (raw is! Map<String, dynamic>) continue;
      final k = raw['kind'];
      if (k == 'ai_decision') return true;
      if (k == 'if_condition') {
        final conds = raw['conditions'] as List<dynamic>? ?? const [];
        if (conds.any((c) => c is Map && c['kind'] == 'ai_judge')) return true;
        if (_hasExplicitAiNodes(raw['then_steps'] as List<dynamic>?) ||
            _hasExplicitAiNodes(raw['else_steps'] as List<dynamic>?)) {
          return true;
        }
      } else if (k == 'priority_loop') {
        final rules = raw['rules'] as List<dynamic>? ?? const [];
        for (final r in rules) {
          if (r is! Map<String, dynamic>) continue;
          final conds = r['conditions'] as List<dynamic>? ?? const [];
          if (conds.any((c) => c is Map && c['kind'] == 'ai_judge')) {
            return true;
          }
          if (_hasExplicitAiNodes(r['steps'] as List<dynamic>?)) return true;
        }
      }
    }
    return false;
  }

  Future<void> _selectScript(String id) async {
    final doc = await widget.daemon.loadScriptJson(id);
    if (!mounted || doc == null) return;
    setState(() {
      _selectedScriptId = id;
      _applyDocToEditors(doc);
    });
    await widget.daemon.refreshScriptElements(gameId: _gameId);
    await widget.daemon.validateScriptJson(doc);
  }

  void _applyDocToEditors(Map<String, dynamic> doc) {
    _schemaVersion =
        (doc['schema_version'] as String?) ?? 'ephemeris.script.v1';
    _idCtrl.text = (doc['id'] as String?) ?? 'custom-script';
    _nameCtrl.text = (doc['name'] as String?) ?? '自定义脚本';
    _descCtrl.text = (doc['description'] as String?) ?? '';
    final gid = (doc['game_id'] as String?) ?? 'game-fgo-cn';
    _gameId = _supportedGames.any((g) => g.$1 == gid) ? gid : 'game-fgo-cn';

    final rawElements = doc['elements'] as List<dynamic>? ?? const [];
    _elements = rawElements
        .whereType<Map<String, dynamic>>()
        .map((m) => Map<String, dynamic>.from(m))
        .toList();

    final rawSteps = doc['steps'] as List<dynamic>? ?? const [];
    _steps = rawSteps
        .whereType<Map<String, dynamic>>()
        .map(_deepCopyMap)
        .toList();

    _jsonCtrl.text = const JsonEncoder.withIndent('  ').convert(doc);
    _parseError = null;
  }

  static Map<String, dynamic> _deepCopyMap(Map<String, dynamic> src) {
    return jsonDecode(jsonEncode(src)) as Map<String, dynamic>;
  }

  Map<String, dynamic> _buildVisualDoc() {
    final ver = _usesV2Features() ? 'ephemeris.script.v2' : _schemaVersion;
    return <String, dynamic>{
      'schema_version': ver,
      'id': _idCtrl.text.trim(),
      'name': _nameCtrl.text.trim(),
      'version': '1.0.0',
      'game_id': _gameId,
      'description': _descCtrl.text.trim(),
      'builtin': false,
      if (_elements.isNotEmpty) 'elements': _elements,
      'steps': _steps,
    };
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
    return _buildVisualDoc();
  }

  void _syncVisualToJson() {
    _jsonCtrl.text =
        const JsonEncoder.withIndent('  ').convert(_buildVisualDoc());
  }

  void _upsertElementInScript(ScriptElementAssetModel asset) {
    final entry = asset.toScriptElementJson();
    final idx = _elements.indexWhere((e) => e['id'] == asset.id);
    if (idx >= 0) {
      _elements[idx] = entry;
    } else {
      _elements.add(entry);
    }
  }

  void _createNewVisualScript({
    bool withPriorityTemplate = false,
    bool withAiTemplate = false,
  }) {
    final ts = DateTime.now().millisecondsSinceEpoch % 100000;
    final gameElems =
        widget.daemon.scriptElements.where((e) => e.gameId == _gameId).toList();
    final firstBtn =
        gameElems.where((e) => !e.inForbiddenZone).firstOrNull?.id ?? '';

    final List<Map<String, dynamic>> initialSteps = withAiTemplate
        ? [
            {
              'kind': 'ai_decision',
              'label': 'AI 动态判断：检测当前画面是否有可免费领取奖励或遮挡弹窗',
              'enabled': true,
              'dry_run': true,
              'mode': 'branch',
              'prompt': '当前画面是否存在可免费领取的奖励按钮或需要关闭的公告/签到弹窗？（若涉及任何钻石/圣晶石消耗请回答否）',
              if (firstBtn.isNotEmpty) 'element_id': firstBtn,
              'on_unavailable': 'abort',
              'yes_steps': <Map<String, dynamic>>[
                if (firstBtn.isNotEmpty)
                  {
                    'kind': 'ui_action',
                    'label': '点击目标按钮',
                    'enabled': true,
                    'dry_run': true,
                    'action': 'tap_element',
                    'element_id': firstBtn,
                    'wait_appear_ms': 2500,
                    'post_delay_ms': 850,
                    'optional': true,
                    'require_enabled': false,
                    'require_active_gold': false,
                    'protect_paid_currency': true,
                    'ai_fallback_on_fail': true,
                  }
                else
                  {
                    'kind': 'note',
                    'label': 'AI 命中分支',
                    'enabled': true,
                    'message': 'AI 判定条件成立（可在此添加点击元素动作）',
                  },
              ],
              'no_steps': <Map<String, dynamic>>[
                {
                  'kind': 'note',
                  'label': 'AI 未命中分支',
                  'enabled': true,
                  'message': '当前无需处理，继续后续流程',
                },
              ],
              'protect_paid_currency': true,
            },
          ]
        : withPriorityTemplate
        ? [
            {
              'kind': 'priority_loop',
              'label': '弹窗优先级处理块（示例：有可领点领取 -> 否则点关闭退出）',
              'enabled': true,
              'max_rounds': 6,
              'round_settle_ms': 600,
              'ai_fallback_when_stuck': true,
              'rules': [
                {
                  'label': '优先领取奖励（金色激活且零花钻）',
                  'match_mode': 'all',
                  'conditions': [
                    {
                      'kind': 'element_present',
                      'element_id': firstBtn,
                      'require_active_gold': true,
                      'require_enabled': false,
                      'negate': false,
                    },
                    {
                      'kind': 'no_paid_diamond',
                      if (firstBtn.isNotEmpty) 'element_id': firstBtn,
                    },
                  ],
                  'steps': [
                    {
                      'kind': 'ui_action',
                      'label': '点击领取按钮',
                      'enabled': true,
                      'dry_run': true,
                      'action': 'tap_element',
                      'element_id': firstBtn,
                      'wait_appear_ms': 2500,
                      'post_delay_ms': 850,
                      'optional': true,
                      'require_enabled': false,
                      'require_active_gold': true,
                      'protect_paid_currency': true,
                    },
                  ],
                  'break_after': false,
                },
                {
                  'label': '兜底关闭弹窗并退出循环',
                  'match_mode': 'all',
                  'conditions': [
                    {
                      'kind': 'element_present',
                      'element_id': firstBtn,
                      'require_active_gold': false,
                      'require_enabled': false,
                      'negate': false,
                    },
                  ],
                  'steps': [
                    {
                      'kind': 'ui_action',
                      'label': '点击关闭按钮',
                      'enabled': true,
                      'dry_run': true,
                      'action': 'tap_element',
                      'element_id': firstBtn,
                      'wait_appear_ms': 1500,
                      'post_delay_ms': 650,
                      'optional': true,
                      'require_enabled': false,
                      'require_active_gold': false,
                      'protect_paid_currency': true,
                    },
                  ],
                  'break_after': true,
                },
              ],
            },
          ]
        : [
            {
              'kind': 'note',
              'label': '视觉编排起点',
              'enabled': true,
              'message': '可在右侧点击「截取当前游戏」，自动裁剪按钮或判断依据后一键插入 If / Action',
            },
          ];

    final doc = <String, dynamic>{
      'schema_version': 'ephemeris.script.v2',
      'id': 'visual-flow-$ts',
      'name': withAiTemplate
          ? 'AI 辅助动态脚本 #$ts'
          : (withPriorityTemplate ? '优先级编排脚本 #$ts' : '自定义视觉脚本 #$ts'),
      'version': '1.0.0',
      'game_id': _gameId,
      'description': '基于实机截图裁剪元素的可视化 If 判断与 Action 动作编排（受禁区与零花钻护栏保护）。',
      'builtin': false,
      'elements': <Map<String, dynamic>>[],
      'steps': initialSteps,
    };
    setState(() {
      _selectedScriptId = null;
      _rawJsonMode = false;
      _applyDocToEditors(doc);
    });
  }

  Map<String, dynamic> _buildConditionFromAsset(ScriptElementAssetModel elem) {
    switch (elem.kind) {
      case 'badge_indicator':
        return {
          'kind': 'red_dot_present',
          'element_id': elem.id,
          'negate': false,
        };
      case 'price_guard':
        return {
          'kind': 'no_paid_diamond',
          'element_id': elem.id,
        };
      default:
        return {
          'kind': 'element_present',
          'element_id': elem.id,
          'require_active_gold': elem.isGoldActive,
          'require_enabled': false,
          'negate': false,
        };
    }
  }

  Map<String, dynamic> _buildTapActionFromAsset(ScriptElementAssetModel elem) {
    return {
      'kind': 'ui_action',
      'label': '点击「${elem.name}」',
      'enabled': true,
      'dry_run': true,
      'action': 'tap_element',
      'element_id': elem.id,
      'wait_appear_ms': 3000,
      'post_delay_ms': 850,
      'optional': true,
      'require_enabled': false,
      'require_active_gold': elem.isGoldActive,
      'protect_paid_currency': true,
      'ai_fallback_on_fail': true,
    };
  }

  void _insertAiDecisionStepForElement(ScriptElementAssetModel elem) {
    setState(() {
      _schemaVersion = 'ephemeris.script.v2';
      _upsertElementInScript(elem);
      _steps.add({
        'kind': 'ai_decision',
        'label': 'AI 动态判断「${elem.name}」',
        'enabled': true,
        'dry_run': true,
        'mode': 'branch',
        'prompt': '请结合聚焦区域「${elem.name}」与全屏画面判断：当前该元素是否处于可安全免费操作或需要处理的状态？',
        'element_id': elem.id,
        'on_unavailable': 'abort',
        'yes_steps': <Map<String, dynamic>>[
          if (!elem.inForbiddenZone && elem.kind == 'button')
            _buildTapActionFromAsset(elem)
          else
            {
              'kind': 'note',
              'label': 'AI 判定为是',
              'enabled': true,
              'message': 'AI 确认「${elem.name}」满足条件',
            },
        ],
        'no_steps': <Map<String, dynamic>>[],
        'protect_paid_currency': true,
      });
      _syncVisualToJson();
    });
  }

  void _insertIfStepForElement(ScriptElementAssetModel elem) {
    setState(() {
      _schemaVersion = 'ephemeris.script.v2';
      _upsertElementInScript(elem);
      _steps.add({
        'kind': 'if_condition',
        'label': '如果「${elem.name}」满足条件',
        'enabled': true,
        'match_mode': 'all',
        'conditions': [_buildConditionFromAsset(elem)],
        'then_steps': [
          if (!elem.inForbiddenZone && elem.kind == 'button')
            _buildTapActionFromAsset(elem)
          else
            {
              'kind': 'note',
              'label': '命中分支',
              'enabled': true,
              'message': '检测到 ${elem.name}',
            },
        ],
        'else_steps': <Map<String, dynamic>>[],
      });
      _syncVisualToJson();
    });
  }

  void _insertActionStepForElement(ScriptElementAssetModel elem) {
    if (elem.inForbiddenZone) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text('安全拦截：元素「${elem.name}」位于游戏禁区内，仅可用于 If 判断，不可用于点击动作'),
        ),
      );
      return;
    }
    setState(() {
      _schemaVersion = 'ephemeris.script.v2';
      _upsertElementInScript(elem);
      _steps.add(_buildTapActionFromAsset(elem));
      _syncVisualToJson();
    });
  }

  void _addStep(String kind) {
    final gameElems =
        widget.daemon.scriptElements.where((e) => e.gameId == _gameId).toList();
    final defaultElemId =
        gameElems.where((e) => !e.inForbiddenZone).firstOrNull?.id ??
            (gameElems.firstOrNull?.id ?? '');

    final Map<String, dynamic> step;
    switch (kind) {
      case 'ui_action':
        _schemaVersion = 'ephemeris.script.v2';
        step = {
          'kind': 'ui_action',
          'label': '点击裁剪元素 (默认 Dry-Run)',
          'enabled': true,
          'dry_run': true,
          'action': 'tap_element',
          'element_id': defaultElemId,
          'wait_appear_ms': 3000,
          'post_delay_ms': 850,
          'optional': true,
          'require_enabled': false,
          'require_active_gold': false,
          'protect_paid_currency': true,
          'ai_fallback_on_fail': true,
        };
        break;
      case 'ai_decision':
        _schemaVersion = 'ephemeris.script.v2';
        step = {
          'kind': 'ai_decision',
          'label': 'AI 动态视觉判断',
          'enabled': true,
          'dry_run': true,
          'mode': 'branch',
          'prompt': '当前画面是否出现了可免费领取的奖励或需要关闭的弹窗？',
          if (defaultElemId.isNotEmpty) 'element_id': defaultElemId,
          'on_unavailable': 'abort',
          'yes_steps': <Map<String, dynamic>>[
            if (defaultElemId.isNotEmpty)
              {
                'kind': 'ui_action',
                'label': 'AI 判定为是时点击元素',
                'enabled': true,
                'dry_run': true,
                'action': 'tap_element',
                'element_id': defaultElemId,
                'wait_appear_ms': 2500,
                'post_delay_ms': 850,
                'optional': true,
                'require_enabled': false,
                'require_active_gold': false,
                'protect_paid_currency': true,
                'ai_fallback_on_fail': true,
              },
          ],
          'no_steps': <Map<String, dynamic>>[],
          'protect_paid_currency': true,
        };
        break;
      case 'if_condition':
        _schemaVersion = 'ephemeris.script.v2';
        step = {
          'kind': 'if_condition',
          'label': '视觉条件判断 (If / Else)',
          'enabled': true,
          'match_mode': 'all',
          'conditions': [
            {
              'kind': 'element_present',
              'element_id': defaultElemId,
              'require_active_gold': false,
              'require_enabled': false,
              'negate': false,
            },
          ],
          'then_steps': [
            {
              'kind': 'ui_action',
              'label': '满足时点击元素',
              'enabled': true,
              'dry_run': true,
              'action': 'tap_element',
              'element_id': defaultElemId,
              'wait_appear_ms': 2500,
              'post_delay_ms': 850,
              'optional': true,
              'require_enabled': false,
              'require_active_gold': false,
              'protect_paid_currency': true,
            },
          ],
          'else_steps': <Map<String, dynamic>>[],
        };
        break;
      case 'priority_loop':
        _schemaVersion = 'ephemeris.script.v2';
        step = {
          'kind': 'priority_loop',
          'label': '优先级循环块（有界轮数防死循环）',
          'enabled': true,
          'max_rounds': 6,
          'round_settle_ms': 600,
          'ai_fallback_when_stuck': true,
          'rules': [
            {
              'label': '优先级 #1',
              'match_mode': 'all',
              'conditions': [
                {
                  'kind': 'element_present',
                  'element_id': defaultElemId,
                  'require_active_gold': false,
                  'require_enabled': false,
                  'negate': false,
                },
              ],
              'steps': [
                {
                  'kind': 'ui_action',
                  'label': '点击目标元素',
                  'enabled': true,
                  'dry_run': true,
                  'action': 'tap_element',
                  'element_id': defaultElemId,
                  'wait_appear_ms': 2000,
                  'post_delay_ms': 800,
                  'optional': true,
                  'require_enabled': false,
                  'require_active_gold': false,
                  'protect_paid_currency': true,
                },
              ],
              'break_after': false,
            },
          ],
        };
        break;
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

  Future<void> _exportBundleDialog(BuildContext context) async {
    final doc = _currentScriptDoc();
    if (doc == null) return;
    final id = (doc['id'] as String?) ?? 'script';
    final dir = widget.daemon.scriptsDir ?? Directory.current.path;
    final defaultOut =
        '$dir${Platform.pathSeparator}${id}_bundle_${DateTime.now().millisecondsSinceEpoch}.ephscript.json';
    final ctrl = TextEditingController(text: defaultOut);

    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('导出单文件分享包 (.ephscript.json)'),
        content: SizedBox(
          width: 520,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const Text(
                '将自动收集脚本中引用的所有裁剪按钮与判断小图，内嵌为单文件 JSON，方便跨设备导入或分享。',
                style: TextStyle(fontSize: 12, color: Colors.blueGrey),
              ),
              const SizedBox(height: 12),
              TextField(
                controller: ctrl,
                decoration: const InputDecoration(
                  labelText: '导出文件路径',
                  border: OutlineInputBorder(),
                ),
              ),
            ],
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('取消'),
          ),
          FilledButton.icon(
            onPressed: () => Navigator.of(ctx).pop(true),
            icon: const Icon(Icons.ios_share, size: 16),
            label: const Text('导出单文件包'),
          ),
        ],
      ),
    );
    if (ok == true && ctrl.text.trim().isNotEmpty) {
      final res = await widget.daemon.exportScriptBundle(
        scriptJson: doc,
        outputPath: ctrl.text.trim(),
      );
      if (res != null && context.mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(
              '已导出分享包（内嵌 ${res.embeddedElementCount} 个元素小图）-> ${res.outputPath}',
            ),
          ),
        );
      }
    }
    ctrl.dispose();
  }

  Future<void> _importBundleDialog(BuildContext context) async {
    final pathCtrl = TextEditingController();
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('导入任务脚本 / 单文件分享包'),
        content: SizedBox(
          width: 520,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const Text(
                '支持导入普通脚本 JSON 或内嵌裁剪元素小图的 .ephscript.json 分享包（自动解包素材入库并校验禁区护栏）。',
                style: TextStyle(fontSize: 12, color: Colors.blueGrey),
              ),
              const SizedBox(height: 12),
              TextField(
                controller: pathCtrl,
                decoration: const InputDecoration(
                  labelText: '本地脚本包路径',
                  hintText: r'例如 C:\Users\...\my-flow.ephscript.json',
                  border: OutlineInputBorder(),
                ),
              ),
            ],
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
      final imported = await widget.daemon.importScriptBundle(
        inputPath: pathCtrl.text.trim(),
        saveScript: true,
      );
      if (imported != null && mounted) {
        setState(() {
          _selectedScriptId = imported.savedSummary?.id;
          _applyDocToEditors(imported.scriptJson);
        });
        await widget.daemon.validateScriptJson(imported.scriptJson);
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
          title: const Text('安全二次确认：脚本包含实机点击/写入步骤'),
          content: const Text(
            '该脚本包含实机触控动作（如元素点击或按需加锁 dry_run=false）。\n'
            '系统将强制执行游戏禁区拦截、零花钻/零付费货币护栏，并支持随时按 F12 全局急停。\n'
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

  Future<void> _captureLiveGameScreen() async {
    final res = await widget.daemon.captureAndExtractScriptElements(
      gameId: _gameId,
      deviceUri: widget.daemon.selectedDeviceUri,
    );
    if (res != null && mounted) {
      setState(() {
        if (res.candidates.isNotEmpty) {
          _selectCandidate(res.candidates.first);
        } else {
          _selectedCandidateId = null;
          _activeCropRect = null;
        }
      });
    }
  }

  Future<void> _loadLocalScreenshotDialog(BuildContext context) async {
    final recent = widget.daemon.scriptRecentCaptures
        .where((c) => c.gameId == _gameId)
        .toList();
    final pathCtrl = TextEditingController();
    final chosenPath = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('加载截图并自动裁剪元素 (${_shortGameTag(_gameId)})'),
        content: SizedBox(
          width: 540,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              TextField(
                controller: pathCtrl,
                decoration: const InputDecoration(
                  labelText: '本地 PNG 截图路径（自动归一化至 1920x1080）',
                  hintText: r'例如 C:\Users\...\screen.png',
                  border: OutlineInputBorder(),
                ),
              ),
              if (recent.isNotEmpty) ...[
                const SizedBox(height: 12),
                const Text(
                  '或直接选择最近保存的该游戏截图：',
                  style: TextStyle(fontSize: 12, fontWeight: FontWeight.w600),
                ),
                const SizedBox(height: 6),
                SizedBox(
                  height: 180,
                  child: ListView.separated(
                    itemCount: recent.length,
                    separatorBuilder: (_, __) => const Divider(height: 1),
                    itemBuilder: (_, i) {
                      final r = recent[i];
                      return ListTile(
                        dense: true,
                        leading: const Icon(Icons.image_outlined, size: 18),
                        title: Text(r.fileName,
                            style: const TextStyle(fontSize: 12)),
                        subtitle: Text(
                          r.imagePath,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(fontSize: 10),
                        ),
                        onTap: () => Navigator.of(ctx).pop(r.imagePath),
                      );
                    },
                  ),
                ),
              ],
            ],
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(),
            child: const Text('取消'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(ctx).pop(pathCtrl.text.trim()),
            child: const Text('加载并提取元素'),
          ),
        ],
      ),
    );
    pathCtrl.dispose();
    if (chosenPath != null && chosenPath.isNotEmpty) {
      final res = await widget.daemon.captureAndExtractScriptElements(
        gameId: _gameId,
        sourceImagePath: chosenPath,
      );
      if (res != null && mounted) {
        setState(() {
          if (res.candidates.isNotEmpty) {
            _selectCandidate(res.candidates.first);
          } else {
            _selectedCandidateId = null;
            _activeCropRect = null;
          }
        });
      }
    }
  }

  void _selectCandidate(ExtractedElementCandidateModel c) {
    _selectedCandidateId = c.candidateId;
    _activeCropRect = c.rect;
    _cropKind = c.kind;
    _cropNameCtrl.text = c.suggestedLabel;
    _cropIdCtrl.text = '';
  }

  Future<ScriptElementAssetModel?> _saveActiveCrop() async {
    final cap = widget.daemon.lastScriptCaptureExtract;
    final rect = _activeCropRect;
    if (cap == null || rect == null) return null;
    final name = _cropNameCtrl.text.trim().isEmpty
        ? '${_kindLabel(_cropKind)} (${rect.x.round()},${rect.y.round()})'
        : _cropNameCtrl.text.trim();
    final saved = await widget.daemon.cropAndSaveScriptElement(
      gameId: _gameId,
      imagePath: cap.imagePath,
      elementId: _cropIdCtrl.text.trim().isEmpty ? null : _cropIdCtrl.text,
      name: name,
      kind: _cropKind,
      rect: rect,
    );
    if (saved != null && mounted) {
      setState(() {
        _upsertElementInScript(saved);
        _syncVisualToJson();
      });
    }
    return saved;
  }

  @override
  Widget build(BuildContext context) {
    final daemon = widget.daemon;
    final validation = daemon.lastScriptValidation;
    final runRes = daemon.lastScriptRunResult;

    return Padding(
      padding: const EdgeInsets.all(12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _buildTopToolbar(context, daemon),
          const SizedBox(height: 8),
          if (_parseError != null)
            Padding(
              padding: const EdgeInsets.only(bottom: 6),
              child: Text(
                _parseError!,
                style: TextStyle(color: Colors.red.shade700, fontSize: 12),
              ),
            ),
          Expanded(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                // Left Pane: Scripts & Cropped Element Library
                SizedBox(
                  width: 276,
                  child: _buildLeftLibraryPane(context, daemon),
                ),
                const SizedBox(width: 10),
                // Center Pane: Visual If/Action Orchestrator + Validation/Output
                Expanded(
                  flex: 5,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Expanded(
                        flex: 4,
                        child: Card(
                          margin: EdgeInsets.zero,
                          child: Padding(
                            padding: const EdgeInsets.all(10),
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
                                      hintText: 'ephemeris.script.v2 JSON...',
                                    ),
                                  )
                                : _buildVisualEditor(context, daemon),
                          ),
                        ),
                      ),
                      const SizedBox(height: 8),
                      SizedBox(
                        height: 150,
                        child: _buildValidationAndReplayBar(validation, runRes),
                      ),
                    ],
                  ),
                ),
                if (_showWorkbench) ...[
                  const SizedBox(width: 10),
                  // Right Pane: Game Screenshot & Auto-Element Crop Workbench
                  Expanded(
                    flex: 5,
                    child: _buildRightCaptureWorkbench(context, daemon),
                  ),
                ],
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildTopToolbar(BuildContext context, DaemonService daemon) {
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        Container(
          padding: const EdgeInsets.symmetric(horizontal: 10),
          decoration: BoxDecoration(
            border: Border.all(color: Theme.of(context).dividerColor),
            borderRadius: BorderRadius.circular(8),
          ),
          child: DropdownButtonHideUnderline(
            child: DropdownButton<String>(
              value: _gameId,
              isDense: true,
              items: _supportedGames
                  .map(
                    (g) => DropdownMenuItem<String>(
                      value: g.$1,
                      child: Text(
                        '游戏：${g.$2}',
                        style: const TextStyle(
                          fontSize: 12.5,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                  )
                  .toList(),
              onChanged: (val) {
                if (val == null) return;
                setState(() {
                  _gameId = val;
                  _syncVisualToJson();
                });
                daemon.refreshScriptElements(gameId: val);
              },
            ),
          ),
        ),
        SegmentedButton<bool>(
          segments: const [
            ButtonSegment(
              value: false,
              icon: Icon(Icons.account_tree_outlined, size: 16),
              label: Text('可视化编排'),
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
          icon: const Icon(Icons.verified_user_outlined, size: 17),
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
          icon: const Icon(Icons.save_outlined, size: 17),
          label: const Text('保存'),
        ),
        OutlinedButton.icon(
          onPressed:
              daemon.connected ? () => _exportBundleDialog(context) : null,
          icon: const Icon(Icons.ios_share, size: 17),
          label: const Text('导出分享包'),
        ),
        OutlinedButton.icon(
          onPressed:
              daemon.connected ? () => _importBundleDialog(context) : null,
          icon: const Icon(Icons.file_open_outlined, size: 17),
          label: const Text('导入'),
        ),
        FilledButton.tonalIcon(
          onPressed: (daemon.connected && !daemon.scriptBusy)
              ? () => _runCurrentScript(context, dryRun: true)
              : null,
          icon: const Icon(Icons.play_circle_outline, size: 17),
          label: const Text('Dry-Run 预览'),
        ),
        FilledButton.icon(
          onPressed: (daemon.connected && !daemon.scriptBusy)
              ? () => _runCurrentScript(context, dryRun: false)
              : null,
          icon: const Icon(Icons.play_arrow, size: 17),
          label: Text(daemon.scriptBusy ? '运行中...' : '执行脚本'),
        ),
        FilterChip(
          avatar: const Icon(Icons.crop_free, size: 15),
          label: const Text('截图裁剪台'),
          selected: _showWorkbench,
          onSelected: (v) => setState(() => _showWorkbench = v),
        ),
      ],
    );
  }

  Widget _buildLeftLibraryPane(BuildContext context, DaemonService daemon) {
    final gameElements =
        daemon.scriptElements.where((e) => e.gameId == _gameId).toList();

    return Card(
      margin: EdgeInsets.zero,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.all(10),
            child: SegmentedButton<int>(
              segments: [
                ButtonSegment(
                  value: 0,
                  label: Text('脚本 (${daemon.taskScripts.length})'),
                ),
                ButtonSegment(
                  value: 1,
                  label: Text('素材库 (${gameElements.length})'),
                ),
              ],
              selected: {_leftTabIndex},
              onSelectionChanged: (s) =>
                  setState(() => _leftTabIndex = s.first),
            ),
          ),
          const Divider(height: 1),
          if (_leftTabIndex == 0) ...[
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
              child: Wrap(
                spacing: 6,
                runSpacing: 6,
                children: [
                  FilledButton.tonalIcon(
                    onPressed: () => _createNewVisualScript(),
                    icon: const Icon(Icons.add, size: 15),
                    label: const Text('新建'),
                  ),
                  OutlinedButton.icon(
                    onPressed: () =>
                        _createNewVisualScript(withPriorityTemplate: true),
                    icon: const Icon(Icons.repeat, size: 15),
                    label: const Text('优先级模板'),
                  ),
                  OutlinedButton.icon(
                    onPressed: () =>
                        _createNewVisualScript(withAiTemplate: true),
                    icon: const Icon(Icons.auto_awesome, size: 15),
                    label: const Text('AI 判断模板'),
                  ),
                  IconButton(
                    tooltip: '刷新列表',
                    icon: const Icon(Icons.refresh, size: 17),
                    onPressed: daemon.refreshScripts,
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
                      '[${_shortGameTag(s.gameId)}] ${s.id} · ${s.stepCount}步${s.builtin ? " · 内置" : ""}',
                      style: const TextStyle(fontSize: 10.5),
                    ),
                    trailing: s.builtin
                        ? const Icon(Icons.verified_outlined, size: 15)
                        : IconButton(
                            tooltip: '删除用户脚本',
                            icon: const Icon(Icons.delete_outline, size: 15),
                            onPressed: () => daemon.deleteScript(s.id),
                          ),
                    onTap: () => _selectScript(s.id),
                  );
                },
              ),
            ),
          ] else ...[
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
              child: Row(
                children: [
                  Expanded(
                    child: Text(
                      '${_shortGameTag(_gameId)} 已裁剪素材（点按钮直接插入步骤）',
                      style: const TextStyle(
                        fontSize: 11,
                        color: Colors.blueGrey,
                      ),
                    ),
                  ),
                  IconButton(
                    tooltip: '刷新素材库',
                    visualDensity: VisualDensity.compact,
                    icon: const Icon(Icons.refresh, size: 16),
                    onPressed: () =>
                        daemon.refreshScriptElements(gameId: _gameId),
                  ),
                ],
              ),
            ),
            const Divider(height: 1),
            Expanded(
              child: gameElements.isEmpty
                  ? const Center(
                      child: Padding(
                        padding: EdgeInsets.all(16),
                        child: Text(
                          '当前游戏暂无已保存元素。\n请在右侧点击「截取当前游戏」，点击任意自动识别的元素或手绘框选保存。',
                          textAlign: TextAlign.center,
                          style:
                              TextStyle(fontSize: 11.5, color: Colors.blueGrey),
                        ),
                      ),
                    )
                  : ListView.separated(
                      padding: const EdgeInsets.all(6),
                      itemCount: gameElements.length,
                      separatorBuilder: (_, __) => const SizedBox(height: 6),
                      itemBuilder: (context, idx) {
                        final elem = gameElements[idx];
                        return Container(
                          padding: const EdgeInsets.all(6),
                          decoration: BoxDecoration(
                            border: Border.all(
                              color: elem.inForbiddenZone
                                  ? Colors.red.shade400
                                  : Theme.of(context).dividerColor,
                            ),
                            borderRadius: BorderRadius.circular(8),
                          ),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Row(
                                children: [
                                  _buildPngThumb(
                                    elem.pngPath,
                                    elem.updatedAtMs,
                                    width: 56,
                                    height: 36,
                                  ),
                                  const SizedBox(width: 8),
                                  Expanded(
                                    child: Column(
                                      crossAxisAlignment:
                                          CrossAxisAlignment.start,
                                      children: [
                                        Text(
                                          elem.name,
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: const TextStyle(
                                            fontSize: 12,
                                            fontWeight: FontWeight.w600,
                                          ),
                                        ),
                                        Text(
                                          '${_kindLabel(elem.kind)} · ${elem.id}',
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: const TextStyle(
                                            fontSize: 10,
                                            color: Colors.blueGrey,
                                          ),
                                        ),
                                      ],
                                    ),
                                  ),
                                  IconButton(
                                    tooltip: '删除该素材',
                                    visualDensity: VisualDensity.compact,
                                    icon: const Icon(Icons.close, size: 15),
                                    onPressed: () => daemon.deleteScriptElement(
                                      gameId: elem.gameId,
                                      elementId: elem.id,
                                    ),
                                  ),
                                ],
                              ),
                              const SizedBox(height: 4),
                              Wrap(
                                spacing: 4,
                                runSpacing: 4,
                                children: [
                                  ActionChip(
                                    visualDensity: VisualDensity.compact,
                                    avatar: const Icon(Icons.call_split,
                                        size: 13),
                                    label: const Text('+ 插入 If',
                                        style: TextStyle(fontSize: 10.5)),
                                    onPressed: () =>
                                        _insertIfStepForElement(elem),
                                  ),
                                  ActionChip(
                                    visualDensity: VisualDensity.compact,
                                    avatar: Icon(
                                      elem.inForbiddenZone
                                          ? Icons.block
                                          : Icons.touch_app,
                                      size: 13,
                                    ),
                                    label: Text(
                                      elem.inForbiddenZone
                                          ? '禁区不可点'
                                          : '+ 插入 Action',
                                      style: const TextStyle(fontSize: 10.5),
                                    ),
                                    onPressed: elem.inForbiddenZone
                                        ? null
                                        : () =>
                                            _insertActionStepForElement(elem),
                                  ),
                                  ActionChip(
                                    visualDensity: VisualDensity.compact,
                                    avatar: const Icon(Icons.auto_awesome,
                                        size: 13),
                                    label: const Text('+ AI 判断',
                                        style: TextStyle(fontSize: 10.5)),
                                    onPressed: () =>
                                        _insertAiDecisionStepForElement(elem),
                                  ),
                                ],
                              ),
                            ],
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

  Widget _buildPngThumb(
    String path,
    int cacheBust, {
    double width = 64,
    double height = 40,
  }) {
    final file = File(path);
    return Container(
      width: width,
      height: height,
      decoration: BoxDecoration(
        color: Colors.black87,
        borderRadius: BorderRadius.circular(4),
        border: Border.all(color: Colors.white24),
      ),
      clipBehavior: Clip.antiAlias,
      child: path.isNotEmpty && file.existsSync()
          ? Image.file(
              file,
              key: ValueKey('$path#$cacheBust'),
              fit: BoxFit.contain,
              errorBuilder: (_, __, ___) =>
                  const Icon(Icons.broken_image, size: 16, color: Colors.grey),
            )
          : const Icon(Icons.image_not_supported_outlined,
              size: 16, color: Colors.grey),
    );
  }

  Widget _buildVisualEditor(BuildContext context, DaemonService daemon) {
    final gameElements =
        daemon.scriptElements.where((e) => e.gameId == _gameId).toList();

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            SizedBox(
              width: 170,
              child: TextField(
                controller: _idCtrl,
                onChanged: (_) => _syncVisualToJson(),
                decoration: const InputDecoration(
                  labelText: '脚本 ID',
                  isDense: true,
                  border: OutlineInputBorder(),
                ),
              ),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: TextField(
                controller: _nameCtrl,
                onChanged: (_) => _syncVisualToJson(),
                decoration: const InputDecoration(
                  labelText: '脚本名称',
                  isDense: true,
                  border: OutlineInputBorder(),
                ),
              ),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: TextField(
                controller: _descCtrl,
                onChanged: (_) => _syncVisualToJson(),
                decoration: const InputDecoration(
                  labelText: '脚本说明',
                  isDense: true,
                  border: OutlineInputBorder(),
                ),
              ),
            ),
          ],
        ),
        const SizedBox(height: 8),
        Wrap(
          spacing: 5,
          runSpacing: 5,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            const Text('视觉编排：',
                style: TextStyle(fontSize: 12, fontWeight: FontWeight.w700)),
            ActionChip(
              avatar: const Icon(Icons.touch_app, size: 15),
              label: const Text('+ 元素动作 (Action)'),
              onPressed: () => _addStep('ui_action'),
            ),
            ActionChip(
              avatar: const Icon(Icons.call_split, size: 15),
              label: const Text('+ 条件判断 (If/Else)'),
              onPressed: () => _addStep('if_condition'),
            ),
            ActionChip(
              avatar: const Icon(Icons.repeat, size: 15),
              label: const Text('+ 优先级循环块'),
              onPressed: () => _addStep('priority_loop'),
            ),
            ActionChip(
              avatar: const Icon(Icons.auto_awesome, size: 15),
              label: const Text('+ AI 动态判断'),
              onPressed: () => _addStep('ai_decision'),
            ),
            const SizedBox(width: 4),
            PopupMenuButton<String>(
              tooltip: '添加内置高阶任务步骤',
              onSelected: _addStep,
              itemBuilder: (_) => const [
                PopupMenuItem(value: 'wait', child: Text('+ 等待延时 (wait)')),
                PopupMenuItem(value: 'note', child: Text('+ 日志备注 (note)')),
                PopupMenuDivider(),
                PopupMenuItem(
                    value: 'mm_daily_harvest',
                    child: Text('+ MementoMori 全套收菜')),
                PopupMenuItem(
                    value: 'scan_inventory', child: Text('+ FGO 只读盘点')),
                PopupMenuItem(
                    value: 'compute_duplicate_stats',
                    child: Text('+ FGO 重复统计')),
                PopupMenuItem(
                    value: 'plan_maintenance', child: Text('+ FGO 维护计划')),
                PopupMenuItem(value: 'auto_lock', child: Text('+ FGO 按需加锁')),
                PopupMenuItem(
                    value: 'present_box_claim', child: Text('+ FGO 礼物箱领取')),
                PopupMenuItem(
                    value: 'fp_gacha_pipeline', child: Text('+ FGO 友情池流水线')),
                PopupMenuItem(value: 'lottery_open', child: Text('+ FGO 无限池')),
                PopupMenuItem(value: 'battle_loop', child: Text('+ FGO 3T周回')),
                PopupMenuItem(value: 'navigate', child: Text('+ FGO 仓库导航')),
              ],
              child: const Chip(
                avatar: Icon(Icons.playlist_add, size: 16),
                label: Text('更多内置步骤 ▾', style: TextStyle(fontSize: 12)),
              ),
            ),
          ],
        ),
        const SizedBox(height: 6),
        _buildAiStatusBanner(context, daemon),
        Expanded(
          child: ListView.builder(
            itemCount: _steps.length,
            itemBuilder: (context, idx) =>
                _buildStepCard(context, idx, _steps[idx], gameElements),
          ),
        ),
      ],
    );
  }

  Widget _buildStepCard(
    BuildContext context,
    int idx,
    Map<String, dynamic> st,
    List<ScriptElementAssetModel> gameElements,
  ) {
    final kind = (st['kind'] as String?) ?? 'note';
    final enabled = (st['enabled'] as bool?) ?? true;
    final label = (st['label'] as String?) ?? kind;

    return Card(
      margin: const EdgeInsets.only(bottom: 8),
      elevation: 0,
      shape: RoundedRectangleBorder(
        side: BorderSide(color: Theme.of(context).dividerColor),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Padding(
        padding: const EdgeInsets.all(8),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Checkbox(
                  visualDensity: VisualDensity.compact,
                  value: enabled,
                  onChanged: (v) {
                    setState(() {
                      st['enabled'] = v ?? true;
                      _syncVisualToJson();
                    });
                  },
                ),
                Expanded(
                  child: Text(
                    '#${idx + 1} [$kind] $label',
                    style: const TextStyle(
                      fontWeight: FontWeight.w600,
                      fontSize: 13,
                    ),
                  ),
                ),
                if (kind == 'auto_lock' ||
                    kind == 'ui_action' ||
                    (kind == 'ai_decision' &&
                        (st['mode'] as String? ?? 'branch') == 'assist_action'))
                  FilterChip(
                    label: Text(
                      (st['dry_run'] as bool? ?? true) ? 'Dry-Run' : '实机触控',
                      style: const TextStyle(fontSize: 10.5),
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
                  visualDensity: VisualDensity.compact,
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
                  visualDensity: VisualDensity.compact,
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
                  visualDensity: VisualDensity.compact,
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
            if (kind == 'ui_action')
              _buildUiActionBody(st, gameElements)
            else if (kind == 'if_condition')
              _buildIfConditionBody(st, gameElements)
            else if (kind == 'priority_loop')
              _buildPriorityLoopBody(st, gameElements)
            else if (kind == 'ai_decision')
              _buildAiDecisionBody(st, gameElements)
            else
              Padding(
                padding: const EdgeInsets.only(left: 36, bottom: 2),
                child: Text(
                  _summarizeStep(st),
                  style: const TextStyle(fontSize: 11.5, color: Colors.blueGrey),
                ),
              ),
          ],
        ),
      ),
    );
  }

  Widget _buildUiActionBody(
    Map<String, dynamic> st,
    List<ScriptElementAssetModel> gameElements, {
    bool compact = false,
  }) {
    final action = (st['action'] as String?) ?? 'tap_element';
    final elemId = (st['element_id'] as String?) ?? '';
    final matchedElem = gameElements.where((e) => e.id == elemId).firstOrNull;

    return Padding(
      padding: EdgeInsets.only(left: compact ? 4 : 32, top: 4),
      child: Wrap(
        spacing: 8,
        runSpacing: 6,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          if (matchedElem != null)
            _buildPngThumb(
              matchedElem.pngPath,
              matchedElem.updatedAtMs,
              width: 48,
              height: 30,
            ),
          DropdownButton<String>(
            value: const {
              'tap_element',
              'tap_element_center',
              'wait_element',
              'tap_outside_dismiss',
            }.contains(action)
                ? action
                : 'tap_element',
            isDense: true,
            items: const [
              DropdownMenuItem(
                  value: 'tap_element',
                  child: Text('模板匹配点击', style: TextStyle(fontSize: 12))),
              DropdownMenuItem(
                  value: 'tap_element_center',
                  child: Text('按裁剪框中心点击', style: TextStyle(fontSize: 12))),
              DropdownMenuItem(
                  value: 'wait_element',
                  child: Text('仅等待元素出现', style: TextStyle(fontSize: 12))),
              DropdownMenuItem(
                  value: 'tap_outside_dismiss',
                  child: Text('点击外侧安全空白', style: TextStyle(fontSize: 12))),
            ],
            onChanged: (val) {
              if (val == null) return;
              setState(() {
                st['action'] = val;
                _syncVisualToJson();
              });
            },
          ),
          if (action != 'tap_outside_dismiss')
            _buildElementPicker(
              currentId: elemId,
              elements: gameElements,
              forTapAction: action != 'wait_element',
              onSelected: (asset) {
                setState(() {
                  st['element_id'] = asset.id;
                  st['label'] = '点击「${asset.name}」';
                  _upsertElementInScript(asset);
                  _syncVisualToJson();
                });
              },
            ),
          FilterChip(
            visualDensity: VisualDensity.compact,
            label: const Text('需金色激活', style: TextStyle(fontSize: 10.5)),
            selected: (st['require_active_gold'] as bool?) ?? false,
            onSelected: (v) {
              setState(() {
                st['require_active_gold'] = v;
                _syncVisualToJson();
              });
            },
          ),
          FilterChip(
            visualDensity: VisualDensity.compact,
            label: const Text('找不到跳过', style: TextStyle(fontSize: 10.5)),
            selected: (st['optional'] as bool?) ?? true,
            onSelected: (v) {
              setState(() {
                st['optional'] = v;
                _syncVisualToJson();
              });
            },
          ),
          FilterChip(
            visualDensity: VisualDensity.compact,
            avatar: const Icon(Icons.auto_awesome, size: 13),
            label: const Text('失败时请求AI', style: TextStyle(fontSize: 10.5)),
            tooltip: '若已配置开启 AI 辅助与异常恢复，模板未匹配时自动请求 AI 诊断弹窗遮挡或安全跳过',
            selected: (st['ai_fallback_on_fail'] as bool?) ?? true,
            onSelected: (v) {
              setState(() {
                st['ai_fallback_on_fail'] = v;
                _syncVisualToJson();
              });
            },
          ),
          if (compact)
            FilterChip(
              visualDensity: VisualDensity.compact,
              label: Text(
                (st['dry_run'] as bool? ?? true) ? 'Dry-Run' : '实机点',
                style: const TextStyle(fontSize: 10.5),
              ),
              selected: !(st['dry_run'] as bool? ?? true),
              onSelected: (live) {
                setState(() {
                  st['dry_run'] = !live;
                  _syncVisualToJson();
                });
              },
            ),
        ],
      ),
    );
  }

  Widget _buildElementPicker({
    required String currentId,
    required List<ScriptElementAssetModel> elements,
    required bool forTapAction,
    required ValueChanged<ScriptElementAssetModel> onSelected,
    bool allowEmptyForFullScreen = false,
    VoidCallback? onCleared,
  }) {
    final allowed = forTapAction
        ? elements.where((e) => !e.inForbiddenZone).toList()
        : elements;
    if (allowed.isEmpty) {
      return Text(
        allowEmptyForFullScreen && currentId.isEmpty
            ? '聚焦: 全屏画面'
            : (currentId.isEmpty ? '（请先在右侧截图裁剪元素）' : '元素: $currentId'),
        style: TextStyle(
          fontSize: 11.5,
          color: allowEmptyForFullScreen && currentId.isEmpty
              ? Colors.blueGrey
              : Colors.orange.shade800,
        ),
      );
    }
    final exists = allowed.any((e) => e.id == currentId);
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        DropdownButton<String>(
          value: exists ? currentId : null,
          hint: Text(
            allowEmptyForFullScreen && currentId.isEmpty
                ? '聚焦: 全屏(可选局部元素)'
                : (currentId.isEmpty ? '选择裁剪元素...' : '元素: $currentId'),
            style: const TextStyle(fontSize: 12),
          ),
          isDense: true,
          items: allowed
              .map(
                (e) => DropdownMenuItem<String>(
                  value: e.id,
                  child: Text(
                    '[${_kindLabel(e.kind)}] ${e.name}',
                    style: const TextStyle(fontSize: 12),
                  ),
                ),
              )
              .toList(),
          onChanged: (id) {
            if (id == null) return;
            final found = allowed.firstWhere((e) => e.id == id);
            onSelected(found);
          },
        ),
        if (allowEmptyForFullScreen && currentId.isNotEmpty && onCleared != null)
          IconButton(
            tooltip: '取消局部聚焦，改为仅分析全屏画面',
            visualDensity: VisualDensity.compact,
            icon: const Icon(Icons.fullscreen, size: 15),
            onPressed: onCleared,
          ),
      ],
    );
  }

  Widget _buildConditionListEditor(
    List<dynamic> rawConditions,
    List<ScriptElementAssetModel> gameElements,
    VoidCallback onAddCondition,
  ) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        for (int ci = 0; ci < rawConditions.length; ci++)
          if (rawConditions[ci] is Map<String, dynamic>)
            Padding(
              padding: const EdgeInsets.only(bottom: 4),
              child: _buildSingleConditionRow(
                rawConditions[ci] as Map<String, dynamic>,
                gameElements,
                onRemove: rawConditions.length > 1
                    ? () {
                        setState(() {
                          rawConditions.removeAt(ci);
                          _syncVisualToJson();
                        });
                      }
                    : null,
              ),
            ),
        TextButton.icon(
          onPressed: rawConditions.length < 8 ? onAddCondition : null,
          icon: const Icon(Icons.add_circle_outline, size: 15),
          label: const Text('添加判断条件', style: TextStyle(fontSize: 11.5)),
        ),
      ],
    );
  }

  Widget _buildSingleConditionRow(
    Map<String, dynamic> cond,
    List<ScriptElementAssetModel> gameElements, {
    VoidCallback? onRemove,
  }) {
    final ckind = (cond['kind'] as String?) ?? 'element_present';
    final elemId = (cond['element_id'] as String?) ?? '';
    final matchedElem = gameElements.where((e) => e.id == elemId).firstOrNull;

    return Wrap(
      spacing: 6,
      runSpacing: 4,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        const Icon(Icons.visibility_outlined, size: 15, color: Colors.blueGrey),
        if (matchedElem != null)
          _buildPngThumb(
            matchedElem.pngPath,
            matchedElem.updatedAtMs,
            width: 40,
            height: 24,
          ),
        DropdownButton<String>(
          value: const {
            'element_present',
            'red_dot_present',
            'no_paid_diamond',
            'region_active',
            'ai_judge',
          }.contains(ckind)
              ? ckind
              : 'element_present',
          isDense: true,
          items: const [
            DropdownMenuItem(
                value: 'element_present',
                child: Text('模板出现', style: TextStyle(fontSize: 12))),
            DropdownMenuItem(
                value: 'red_dot_present',
                child: Text('红点存在', style: TextStyle(fontSize: 12))),
            DropdownMenuItem(
                value: 'no_paid_diamond',
                child: Text('无钻石消耗', style: TextStyle(fontSize: 12))),
            DropdownMenuItem(
                value: 'region_active',
                child: Text('区域颜色激活', style: TextStyle(fontSize: 12))),
            DropdownMenuItem(
                value: 'ai_judge',
                child: Text('AI 视觉判断', style: TextStyle(fontSize: 12))),
          ],
          onChanged: (v) {
            if (v == null) return;
            setState(() {
              cond['kind'] = v;
              if (v == 'region_active') {
                cond['mode'] ??= 'gold';
              } else if (v == 'ai_judge') {
                cond['prompt'] ??= '当前画面是否满足条件？';
              }
              _syncVisualToJson();
            });
          },
        ),
        if (ckind == 'ai_judge')
          SizedBox(
            width: 220,
            child: TextFormField(
              key: ValueKey('cond_ai_${identityHashCode(cond)}'),
              initialValue: (cond['prompt'] as String?) ?? '',
              style: const TextStyle(fontSize: 11.5),
              decoration: const InputDecoration(
                hintText: '输入是非判断问题...',
                isDense: true,
                contentPadding:
                    EdgeInsets.symmetric(horizontal: 8, vertical: 6),
                border: OutlineInputBorder(),
              ),
              onChanged: (val) {
                cond['prompt'] = val;
                _syncVisualToJson();
              },
            ),
          ),
        _buildElementPicker(
          currentId: elemId,
          elements: gameElements,
          forTapAction: false,
          allowEmptyForFullScreen: ckind == 'ai_judge',
          onCleared: ckind == 'ai_judge'
              ? () {
                  setState(() {
                    cond.remove('element_id');
                    _syncVisualToJson();
                  });
                }
              : null,
          onSelected: (asset) {
            setState(() {
              cond['element_id'] = asset.id;
              _upsertElementInScript(asset);
              _syncVisualToJson();
            });
          },
        ),
        if (ckind == 'element_present')
          FilterChip(
            visualDensity: VisualDensity.compact,
            label: const Text('金色激活', style: TextStyle(fontSize: 10)),
            selected: (cond['require_active_gold'] as bool?) ?? false,
            onSelected: (v) {
              setState(() {
                cond['require_active_gold'] = v;
                _syncVisualToJson();
              });
            },
          ),
        if (ckind != 'no_paid_diamond')
          FilterChip(
            visualDensity: VisualDensity.compact,
            label: const Text('取反(NOT)', style: TextStyle(fontSize: 10)),
            selected: (cond['negate'] as bool?) ?? false,
            onSelected: (v) {
              setState(() {
                cond['negate'] = v;
                _syncVisualToJson();
              });
            },
          ),
        if (onRemove != null)
          IconButton(
            tooltip: '移除条件',
            visualDensity: VisualDensity.compact,
            icon: const Icon(Icons.remove_circle_outline, size: 15),
            onPressed: onRemove,
          ),
      ],
    );
  }

  Widget _buildSubStepListEditor(
    String title,
    List<dynamic> subSteps,
    List<ScriptElementAssetModel> gameElements,
  ) {
    final defaultId =
        gameElements.where((e) => !e.inForbiddenZone).firstOrNull?.id ?? '';

    return Container(
      margin: const EdgeInsets.only(top: 6),
      padding: const EdgeInsets.all(8),
      decoration: BoxDecoration(
        color: Theme.of(context).colorScheme.surfaceContainerLowest,
        borderRadius: BorderRadius.circular(6),
        border: Border.all(color: Theme.of(context).dividerColor),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Text(
                title,
                style: const TextStyle(
                  fontSize: 11.5,
                  fontWeight: FontWeight.w700,
                ),
              ),
              const Spacer(),
              TextButton.icon(
                onPressed: () {
                  setState(() {
                    subSteps.add(<String, dynamic>{
                      'kind': 'ui_action',
                      'label': '点击元素',
                      'enabled': true,
                      'dry_run': true,
                      'action': 'tap_element',
                      'element_id': defaultId,
                      'wait_appear_ms': 2500,
                      'post_delay_ms': 800,
                      'optional': true,
                      'require_enabled': false,
                      'require_active_gold': false,
                      'protect_paid_currency': true,
                    });
                    _syncVisualToJson();
                  });
                },
                icon: const Icon(Icons.add, size: 14),
                label: const Text('添加点击动作', style: TextStyle(fontSize: 11)),
              ),
            ],
          ),
          for (int si = 0; si < subSteps.length; si++)
            if (subSteps[si] is Map<String, dynamic>)
              Row(
                children: [
                  Expanded(
                    child: (subSteps[si] as Map<String, dynamic>)['kind'] ==
                            'ui_action'
                        ? _buildUiActionBody(
                            subSteps[si] as Map<String, dynamic>,
                            gameElements,
                            compact: true,
                          )
                        : Text(
                            _summarizeStep(
                                subSteps[si] as Map<String, dynamic>),
                            style: const TextStyle(fontSize: 11.5),
                          ),
                  ),
                  IconButton(
                    visualDensity: VisualDensity.compact,
                    icon: const Icon(Icons.close, size: 14),
                    onPressed: () {
                      setState(() {
                        subSteps.removeAt(si);
                        _syncVisualToJson();
                      });
                    },
                  ),
                ],
              ),
        ],
      ),
    );
  }

  Widget _buildIfConditionBody(
    Map<String, dynamic> st,
    List<ScriptElementAssetModel> gameElements,
  ) {
    final matchMode = (st['match_mode'] as String?) ?? 'all';
    final conditions =
        (st['conditions'] as List<dynamic>?) ?? <Map<String, dynamic>>[];
    st['conditions'] = conditions;
    final thenSteps =
        (st['then_steps'] as List<dynamic>?) ?? <Map<String, dynamic>>[];
    st['then_steps'] = thenSteps;
    final elseSteps =
        (st['else_steps'] as List<dynamic>?) ?? <Map<String, dynamic>>[];
    st['else_steps'] = elseSteps;
    final defaultElemId = gameElements.firstOrNull?.id ?? '';

    return Padding(
      padding: const EdgeInsets.only(left: 28, top: 4),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              const Text('条件组合：', style: TextStyle(fontSize: 11.5)),
              ChoiceChip(
                visualDensity: VisualDensity.compact,
                label: const Text('全部满足 (AND)', style: TextStyle(fontSize: 11)),
                selected: matchMode == 'all',
                onSelected: (_) {
                  setState(() {
                    st['match_mode'] = 'all';
                    _syncVisualToJson();
                  });
                },
              ),
              const SizedBox(width: 6),
              ChoiceChip(
                visualDensity: VisualDensity.compact,
                label: const Text('任一满足 (OR)', style: TextStyle(fontSize: 11)),
                selected: matchMode == 'any',
                onSelected: (_) {
                  setState(() {
                    st['match_mode'] = 'any';
                    _syncVisualToJson();
                  });
                },
              ),
            ],
          ),
          const SizedBox(height: 6),
          _buildConditionListEditor(conditions, gameElements, () {
            setState(() {
              conditions.add(<String, dynamic>{
                'kind': 'element_present',
                'element_id': defaultElemId,
                'require_active_gold': false,
                'require_enabled': false,
                'negate': false,
              });
              _syncVisualToJson();
            });
          }),
          _buildSubStepListEditor('满足条件时执行 (Then)', thenSteps, gameElements),
          _buildSubStepListEditor('否则执行 (Else，可选)', elseSteps, gameElements),
        ],
      ),
    );
  }

  Widget _buildAiStatusBanner(BuildContext context, DaemonService daemon) {
    final cfg = daemon.aiConfig;
    final aiReady = cfg != null && cfg.enabled && cfg.model.trim().isNotEmpty;
    final hasExplicit = _hasExplicitAiNodes();
    if (!aiReady && !hasExplicit) {
      return const SizedBox.shrink();
    }
    if (aiReady) {
      return Padding(
        padding: const EdgeInsets.only(bottom: 6),
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
          decoration: BoxDecoration(
            color: Colors.teal.withAlpha(0x16),
            borderRadius: BorderRadius.circular(6),
            border: Border.all(color: Colors.teal.withAlpha(0x55)),
          ),
          child: Row(
            children: [
              const Icon(Icons.auto_awesome, size: 15, color: Colors.teal),
              const SizedBox(width: 6),
              Expanded(
                child: Text(
                  'AI 辅助已启用 (${cfg.model} · 异常自动回退：${cfg.enableErrorRecovery ? "开启，上限 ${cfg.maxRecoveryAttempts} 次/轮" : "关闭"} · 全程受禁区与零付费货币护栏约束)',
                  style: const TextStyle(fontSize: 11.5),
                ),
              ),
            ],
          ),
        ),
      );
    }
    return Padding(
      padding: const EdgeInsets.only(bottom: 6),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
        decoration: BoxDecoration(
          color: Colors.amber.withAlpha(0x1F),
          borderRadius: BorderRadius.circular(6),
          border: Border.all(color: Colors.amber.shade700),
        ),
        child: Row(
          children: [
            Icon(Icons.info_outline, size: 16, color: Colors.amber.shade900),
            const SizedBox(width: 6),
            const Expanded(
              child: Text(
                '当前脚本包含 AI 动态判断节点，但「AI 辅助」尚未开启。请前往左侧导航「AI 辅助」页配置模型，或为节点设置未启用时的降级策略（走 NO 分支 / 安全跳过）。',
                style: TextStyle(fontSize: 11.5),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildAiDecisionBody(
    Map<String, dynamic> st,
    List<ScriptElementAssetModel> gameElements,
  ) {
    final mode = (st['mode'] as String?) ?? 'branch';
    final onUnavailable = (st['on_unavailable'] as String?) ?? 'abort';
    final elemId = (st['element_id'] as String?) ?? '';
    final matchedElem = gameElements.where((e) => e.id == elemId).firstOrNull;
    final yesSteps =
        (st['yes_steps'] as List<dynamic>?) ?? <Map<String, dynamic>>[];
    st['yes_steps'] = yesSteps;
    final noSteps =
        (st['no_steps'] as List<dynamic>?) ?? <Map<String, dynamic>>[];
    st['no_steps'] = noSteps;

    return Padding(
      padding: const EdgeInsets.only(left: 28, top: 4),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Wrap(
            spacing: 8,
            runSpacing: 6,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              const Text('节点模式：', style: TextStyle(fontSize: 11.5)),
              ChoiceChip(
                visualDensity: VisualDensity.compact,
                label: const Text('条件分支 (YES / NO)',
                    style: TextStyle(fontSize: 11)),
                selected: mode == 'branch',
                onSelected: (_) {
                  setState(() {
                    st['mode'] = 'branch';
                    _syncVisualToJson();
                  });
                },
              ),
              ChoiceChip(
                visualDensity: VisualDensity.compact,
                label: const Text('AI 辅助单步动作',
                    style: TextStyle(fontSize: 11)),
                selected: mode == 'assist_action',
                onSelected: (_) {
                  setState(() {
                    st['mode'] = 'assist_action';
                    _syncVisualToJson();
                  });
                },
              ),
              const SizedBox(width: 6),
              const Text('AI 未启用/失败时：', style: TextStyle(fontSize: 11.5)),
              DropdownButton<String>(
                value: const {'abort', 'no_branch', 'skip'}
                        .contains(onUnavailable)
                    ? onUnavailable
                    : 'abort',
                isDense: true,
                items: const [
                  DropdownMenuItem(
                    value: 'abort',
                    child: Text('安全中止 (Fail-Closed)',
                        style: TextStyle(fontSize: 11.5)),
                  ),
                  DropdownMenuItem(
                    value: 'no_branch',
                    child:
                        Text('走 NO 分支', style: TextStyle(fontSize: 11.5)),
                  ),
                  DropdownMenuItem(
                    value: 'skip',
                    child:
                        Text('安全跳过该节点', style: TextStyle(fontSize: 11.5)),
                  ),
                ],
                onChanged: (v) {
                  if (v == null) return;
                  setState(() {
                    st['on_unavailable'] = v;
                    _syncVisualToJson();
                  });
                },
              ),
            ],
          ),
          const SizedBox(height: 6),
          Wrap(
            spacing: 8,
            runSpacing: 6,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              const Icon(Icons.center_focus_strong_outlined,
                  size: 15, color: Colors.blueGrey),
              if (matchedElem != null)
                _buildPngThumb(
                  matchedElem.pngPath,
                  matchedElem.updatedAtMs,
                  width: 44,
                  height: 28,
                ),
              _buildElementPicker(
                currentId: elemId,
                elements: gameElements,
                forTapAction: false,
                allowEmptyForFullScreen: true,
                onCleared: () {
                  setState(() {
                    st.remove('element_id');
                    _syncVisualToJson();
                  });
                },
                onSelected: (asset) {
                  setState(() {
                    st['element_id'] = asset.id;
                    _upsertElementInScript(asset);
                    _syncVisualToJson();
                  });
                },
              ),
            ],
          ),
          const SizedBox(height: 6),
          TextFormField(
            key: ValueKey('ai_step_prompt_${identityHashCode(st)}'),
            initialValue: (st['prompt'] as String?) ?? '',
            maxLines: 2,
            style: const TextStyle(fontSize: 12),
            decoration: InputDecoration(
              labelText: mode == 'branch'
                  ? 'AI 判断问题（回答「是」走 YES 分支，回答「否」走 NO 分支）'
                  : 'AI 单步动作目标描述（建议点击位置将强制通过禁区与零花钻护栏校验）',
              hintText: mode == 'branch'
                  ? '例如：当前弹窗是否为免费活动签到且存在尚未领取的奖励？'
                  : '例如：若当前有遮挡大厅的公告或签到结算弹窗，请点击其关闭按钮；若已在大厅则跳过。',
              isDense: true,
              border: const OutlineInputBorder(),
            ),
            onChanged: (val) {
              st['prompt'] = val;
              _syncVisualToJson();
            },
          ),
          if (mode == 'branch') ...[
            _buildSubStepListEditor(
                'AI 判定为「是 (YES)」时执行', yesSteps, gameElements),
            _buildSubStepListEditor(
                'AI 判定为「否 (NO)」时执行（可选）', noSteps, gameElements),
          ] else
            const Padding(
              padding: EdgeInsets.only(top: 6),
              child: Text(
                '安全护栏：AI 仅可建议单步点击 / 等待 / 跳过；所有坐标均经宿主机 Rust 层禁区红框、抽卡/购买关键词与零付费货币颜色校验拦截。',
                style: TextStyle(fontSize: 11, color: Colors.blueGrey),
              ),
            ),
        ],
      ),
    );
  }

  Widget _buildPriorityLoopBody(
    Map<String, dynamic> st,
    List<ScriptElementAssetModel> gameElements,
  ) {
    final maxRounds = (st['max_rounds'] as num?)?.toInt() ?? 6;
    final rules = (st['rules'] as List<dynamic>?) ?? <Map<String, dynamic>>[];
    st['rules'] = rules;
    final defaultElemId =
        gameElements.where((e) => !e.inForbiddenZone).firstOrNull?.id ?? '';

    return Padding(
      padding: const EdgeInsets.only(left: 28, top: 4),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Wrap(
            spacing: 10,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              const Text('最大循环轮数（防死循环护栏）：', style: TextStyle(fontSize: 11.5)),
              DropdownButton<int>(
                value: const {3, 5, 6, 8, 10, 15, 20}.contains(maxRounds)
                    ? maxRounds
                    : 6,
                isDense: true,
                items: const [3, 5, 6, 8, 10, 15, 20]
                    .map(
                      (n) => DropdownMenuItem<int>(
                        value: n,
                        child: Text('$n 轮', style: const TextStyle(fontSize: 12)),
                      ),
                    )
                    .toList(),
                onChanged: (v) {
                  if (v == null) return;
                  setState(() {
                    st['max_rounds'] = v;
                    _syncVisualToJson();
                  });
                },
              ),
              OutlinedButton.icon(
                onPressed: rules.length < 8
                    ? () {
                        setState(() {
                          rules.add(<String, dynamic>{
                            'label': '优先级 #${rules.length + 1}',
                            'match_mode': 'all',
                            'conditions': [
                              <String, dynamic>{
                                'kind': 'element_present',
                                'element_id': defaultElemId,
                                'require_active_gold': false,
                                'require_enabled': false,
                                'negate': false,
                              },
                            ],
                            'steps': [
                              <String, dynamic>{
                                'kind': 'ui_action',
                                'label': '点击元素',
                                'enabled': true,
                                'dry_run': true,
                                'action': 'tap_element',
                                'element_id': defaultElemId,
                                'wait_appear_ms': 2000,
                                'post_delay_ms': 800,
                                'optional': true,
                                'require_enabled': false,
                                'require_active_gold': false,
                                'protect_paid_currency': true,
                                'ai_fallback_on_fail': true,
                              },
                            ],
                            'break_after': false,
                          });
                          _syncVisualToJson();
                        });
                      }
                    : null,
                icon: const Icon(Icons.add, size: 15),
                label:
                    const Text('新增优先级分支', style: TextStyle(fontSize: 11.5)),
              ),
              FilterChip(
                visualDensity: VisualDensity.compact,
                avatar: const Icon(Icons.auto_awesome, size: 13),
                label: const Text('卡住时请求AI解困',
                    style: TextStyle(fontSize: 10.5)),
                tooltip: '当整轮所有本地规则均未命中且已启用 AI 异常恢复时，请求 AI 判断已完成退出或关闭意外弹窗',
                selected: (st['ai_fallback_when_stuck'] as bool?) ?? true,
                onSelected: (v) {
                  setState(() {
                    st['ai_fallback_when_stuck'] = v;
                    _syncVisualToJson();
                  });
                },
              ),
            ],
          ),
          for (int ri = 0; ri < rules.length; ri++)
            if (rules[ri] is Map<String, dynamic>)
              _buildPriorityRuleCard(
                ri,
                rules,
                rules[ri] as Map<String, dynamic>,
                gameElements,
              ),
        ],
      ),
    );
  }

  Widget _buildPriorityRuleCard(
    int ri,
    List<dynamic> rules,
    Map<String, dynamic> rule,
    List<ScriptElementAssetModel> gameElements,
  ) {
    final conds =
        (rule['conditions'] as List<dynamic>?) ?? <Map<String, dynamic>>[];
    rule['conditions'] = conds;
    final steps = (rule['steps'] as List<dynamic>?) ?? <Map<String, dynamic>>[];
    rule['steps'] = steps;
    final breakAfter = (rule['break_after'] as bool?) ?? false;
    final defaultElemId = gameElements.firstOrNull?.id ?? '';

    return Container(
      margin: const EdgeInsets.only(top: 6),
      padding: const EdgeInsets.all(8),
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(8),
        border: Border.all(color: Theme.of(context).colorScheme.outlineVariant),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Text(
                '优先级 #${ri + 1}：${rule['label'] ?? ''}',
                style: const TextStyle(
                  fontSize: 12,
                  fontWeight: FontWeight.w700,
                ),
              ),
              const Spacer(),
              FilterChip(
                visualDensity: VisualDensity.compact,
                label: const Text('执行后退出循环', style: TextStyle(fontSize: 10.5)),
                selected: breakAfter,
                onSelected: (v) {
                  setState(() {
                    rule['break_after'] = v;
                    _syncVisualToJson();
                  });
                },
              ),
              if (rules.length > 1)
                IconButton(
                  visualDensity: VisualDensity.compact,
                  icon: const Icon(Icons.delete_outline, size: 15),
                  onPressed: () {
                    setState(() {
                      rules.removeAt(ri);
                      _syncVisualToJson();
                    });
                  },
                ),
            ],
          ),
          _buildConditionListEditor(conds, gameElements, () {
            setState(() {
              conds.add(<String, dynamic>{
                'kind': 'element_present',
                'element_id': defaultElemId,
                'require_active_gold': false,
                'require_enabled': false,
                'negate': false,
              });
              _syncVisualToJson();
            });
          }),
          _buildSubStepListEditor('命中后执行动作', steps, gameElements),
        ],
      ),
    );
  }

  Widget _buildValidationAndReplayBar(
    ScriptValidateResultModel? validation,
    ScriptRunResultModel? runRes,
  ) {
    return Row(
      children: [
        Expanded(
          child: Card(
            margin: EdgeInsets.zero,
            child: Padding(
              padding: const EdgeInsets.all(8),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    validation == null
                        ? '语法与安全护栏校验'
                        : '校验：${validation.valid ? "通过 ✓" : "未通过 ✗"} · ${validation.stepCount}步${validation.requiresWriteConfirmation ? " · 实机点击需确认" : ""}',
                    style: TextStyle(
                      fontSize: 12,
                      fontWeight: FontWeight.bold,
                      color: validation == null
                          ? null
                          : (validation.valid
                              ? Colors.green.shade700
                              : Colors.red.shade700),
                    ),
                  ),
                  const Divider(height: 8),
                  Expanded(
                    child: validation == null || validation.issues.isEmpty
                        ? const Text(
                            '符合脚本规范、禁区拦截与零付费货币护栏。',
                            style: TextStyle(
                                fontSize: 11.5, color: Colors.blueGrey),
                          )
                        : ListView.builder(
                            itemCount: validation.issues.length,
                            itemBuilder: (_, i) {
                              final iss = validation.issues[i];
                              final isErr = iss.severity == 'error';
                              return Text(
                                '[${iss.severity.toUpperCase()}]'
                                '${iss.stepIndex != null ? " #${iss.stepIndex! + 1}" : ""} '
                                '${iss.code}: ${iss.message}',
                                style: TextStyle(
                                  fontSize: 11.5,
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
            margin: EdgeInsets.zero,
            child: Padding(
              padding: const EdgeInsets.all(8),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    runRes == null
                        ? 'Dry-Run 实画面核验 / 执行回放'
                        : '${runRes.dryRun ? "Dry-Run" : "实机"}：${runRes.succeeded ? "成功 ✓" : "中止 ✗"} (${runRes.elapsedMs}ms)',
                    style: const TextStyle(
                        fontSize: 12, fontWeight: FontWeight.bold),
                  ),
                  const Divider(height: 8),
                  Expanded(
                    child: runRes == null
                        ? const Text(
                            '连接模拟器后点「Dry-Run 预览」可零触控实测当前画面条件判定与元素匹配分。',
                            style: TextStyle(
                                fontSize: 11.5, color: Colors.blueGrey),
                          )
                        : ListView.builder(
                            itemCount: runRes.steps.length,
                            itemBuilder: (_, i) {
                              final st = runRes.steps[i];
                              return Text(
                                '#${st.stepIndex + 1} [${st.status}] ${st.label}: ${st.detail}',
                                style: TextStyle(
                                  fontSize: 11.5,
                                  color: st.status == 'FAILED'
                                      ? Colors.red.shade700
                                      : null,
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
    );
  }

  Widget _buildRightCaptureWorkbench(
      BuildContext context, DaemonService daemon) {
    final cap = daemon.lastScriptCaptureExtract;
    final filteredCandidates = cap == null
        ? const <ExtractedElementCandidateModel>[]
        : cap.candidates
            .where((c) => _candidateFilter == 'all' || c.kind == _candidateFilter)
            .toList();

    final rect = _activeCropRect;
    final hitsForbidden = rect != null &&
        cap != null &&
        cap.forbiddenZones.any((z) => z.rect.containsPoint(
              rect.x + rect.width * 0.5,
              rect.y + rect.height * 0.5,
            ));

    return Card(
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.all(10),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            // Workbench Header
            Wrap(
              spacing: 6,
              runSpacing: 6,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                FilledButton.icon(
                  onPressed:
                      (daemon.connected && !daemon.scriptCaptureBusy)
                          ? _captureLiveGameScreen
                          : null,
                  icon: const Icon(Icons.camera_alt_outlined, size: 17),
                  label: Text(
                    daemon.scriptCaptureBusy
                        ? '截取分析中...'
                        : '截取 ${_shortGameTag(_gameId)} 画面并自动裁剪',
                  ),
                ),
                OutlinedButton.icon(
                  onPressed: (daemon.connected && !daemon.scriptCaptureBusy)
                      ? () => _loadLocalScreenshotDialog(context)
                      : null,
                  icon: const Icon(Icons.image_search, size: 17),
                  label: const Text('加载截图'),
                ),
                FilterChip(
                  visualDensity: VisualDensity.compact,
                  label: const Text('禁区叠层', style: TextStyle(fontSize: 11)),
                  selected: _showForbiddenZones,
                  onSelected: (v) => setState(() => _showForbiddenZones = v),
                ),
              ],
            ),
            const SizedBox(height: 6),
            // Candidate filter chips
            SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: [
                  for (final (fKey, fTitle) in const [
                    ('all', '全部候选'),
                    ('button', '按钮 (Action)'),
                    ('title_header', '标题文字 (If)'),
                    ('badge_indicator', '红点角标 (If)'),
                    ('price_guard', '价格护栏 (If)'),
                  ])
                    Padding(
                      padding: const EdgeInsets.only(right: 6),
                      child: ChoiceChip(
                        visualDensity: VisualDensity.compact,
                        label: Text(fTitle,
                            style: const TextStyle(fontSize: 11)),
                        selected: _candidateFilter == fKey,
                        onSelected: (_) =>
                            setState(() => _candidateFilter = fKey),
                      ),
                    ),
                ],
              ),
            ),
            const SizedBox(height: 6),
            // Interactive 1920x1080 Screenshot Canvas (click box or drag custom marquee)
            Expanded(
              child: Container(
                decoration: BoxDecoration(
                  color: const Color(0xFF0F172A),
                  borderRadius: BorderRadius.circular(8),
                  border: Border.all(color: Colors.blueGrey.shade700),
                ),
                alignment: Alignment.center,
                child: cap == null || !File(cap.imagePath).existsSync()
                    ? const Padding(
                        padding: EdgeInsets.all(20),
                        child: Text(
                          '点击上方「截取画面并自动裁剪」（自动定位对应游戏虚拟屏并保存 1920×1080 PNG），\n'
                          '系统会自动框出按钮、标题文字、红点角标与钻石价格区域；\n'
                          '也可直接在画布上按住鼠标拖拽手绘任意判断区域或按钮框。',
                          textAlign: TextAlign.center,
                          style:
                              TextStyle(color: Colors.white70, fontSize: 12),
                        ),
                      )
                    : AspectRatio(
                        aspectRatio: 16 / 9,
                        child: LayoutBuilder(
                          builder: (context, constraints) {
                            final cw = constraints.maxWidth;
                            final ch = constraints.maxHeight;
                            return GestureDetector(
                              behavior: HitTestBehavior.opaque,
                              onTapUp: (details) {
                                final lx =
                                    (details.localPosition.dx / cw) * 1920.0;
                                final ly =
                                    (details.localPosition.dy / ch) * 1080.0;
                                ExtractedElementCandidateModel? best;
                                double bestArea = double.infinity;
                                for (final c in filteredCandidates) {
                                  if (c.rect.containsPoint(lx, ly)) {
                                    final area = c.rect.width * c.rect.height;
                                    if (area < bestArea) {
                                      bestArea = area;
                                      best = c;
                                    }
                                  }
                                }
                                if (best != null) {
                                  setState(() => _selectCandidate(best!));
                                }
                              },
                              onPanStart: (details) {
                                final lx = ((details.localPosition.dx / cw) *
                                        1920.0)
                                    .clamp(0.0, 1920.0);
                                final ly = ((details.localPosition.dy / ch) *
                                        1080.0)
                                    .clamp(0.0, 1080.0);
                                setState(() {
                                  _dragStartLogical = Offset(lx, ly);
                                  _selectedCandidateId = null;
                                });
                              },
                              onPanUpdate: (details) {
                                final start = _dragStartLogical;
                                if (start == null) return;
                                final lx = ((details.localPosition.dx / cw) *
                                        1920.0)
                                    .clamp(0.0, 1920.0);
                                final ly = ((details.localPosition.dy / ch) *
                                        1080.0)
                                    .clamp(0.0, 1080.0);
                                final x0 = math.min(start.dx, lx);
                                final y0 = math.min(start.dy, ly);
                                final w = math.max(16.0, (lx - start.dx).abs());
                                final h = math.max(16.0, (ly - start.dy).abs());
                                setState(() {
                                  _activeCropRect = ScriptRectModel(
                                    x: x0.roundToDouble(),
                                    y: y0.roundToDouble(),
                                    width:
                                        w.clamp(16.0, 1920.0 - x0).roundToDouble(),
                                    height:
                                        h.clamp(16.0, 1080.0 - y0).roundToDouble(),
                                  );
                                });
                              },
                              onPanEnd: (_) {
                                _dragStartLogical = null;
                                final r = _activeCropRect;
                                if (r != null &&
                                    _cropNameCtrl.text.trim().isEmpty) {
                                  setState(() {
                                    _cropNameCtrl.text =
                                        '手绘${_kindLabel(_cropKind)} (${(r.x + r.width / 2).round()},${(r.y + r.height / 2).round()})';
                                  });
                                }
                              },
                              child: Stack(
                                fit: StackFit.expand,
                                children: [
                                  Image.file(
                                    File(cap.imagePath),
                                    key: ValueKey(
                                        '${cap.imagePath}#${cap.captureId}'),
                                    fit: BoxFit.fill,
                                  ),
                                  CustomPaint(
                                    painter: _CaptureWorkbenchPainter(
                                      candidates: filteredCandidates,
                                      selectedCandidateId: _selectedCandidateId,
                                      activeCropRect: _activeCropRect,
                                      forbiddenZones: _showForbiddenZones
                                          ? cap.forbiddenZones
                                          : const [],
                                    ),
                                  ),
                                ],
                              ),
                            );
                          },
                        ),
                      ),
              ),
            ),
            if (cap != null) ...[
              const SizedBox(height: 6),
              // Horizontal strip of auto-cropped thumbnails
              SizedBox(
                height: 68,
                child: filteredCandidates.isEmpty
                    ? const Center(
                        child: Text(
                          '当前分类未检出候选框，可直接在上方画面按住鼠标拖拽框选任意按钮或文字区。',
                          style:
                              TextStyle(fontSize: 11.5, color: Colors.blueGrey),
                        ),
                      )
                    : ListView.separated(
                        scrollDirection: Axis.horizontal,
                        itemCount: filteredCandidates.length,
                        separatorBuilder: (_, __) => const SizedBox(width: 6),
                        itemBuilder: (_, i) {
                          final c = filteredCandidates[i];
                          final selected =
                              c.candidateId == _selectedCandidateId;
                          return InkWell(
                            onTap: () => setState(() => _selectCandidate(c)),
                            borderRadius: BorderRadius.circular(6),
                            child: Container(
                              width: 158,
                              padding: const EdgeInsets.all(5),
                              decoration: BoxDecoration(
                                color: selected
                                    ? Theme.of(context)
                                        .colorScheme
                                        .primaryContainer
                                    : null,
                                borderRadius: BorderRadius.circular(6),
                                border: Border.all(
                                  color: c.forbiddenZoneId != null
                                      ? Colors.red
                                      : (selected
                                          ? Theme.of(context)
                                              .colorScheme
                                              .primary
                                          : Theme.of(context).dividerColor),
                                  width: selected ? 2 : 1,
                                ),
                              ),
                              child: Row(
                                children: [
                                  _buildPngThumb(
                                    c.cropPngPath,
                                    cap.captureId.hashCode,
                                    width: 52,
                                    height: 44,
                                  ),
                                  const SizedBox(width: 6),
                                  Expanded(
                                    child: Column(
                                      crossAxisAlignment:
                                          CrossAxisAlignment.start,
                                      mainAxisAlignment:
                                          MainAxisAlignment.center,
                                      children: [
                                        Text(
                                          c.suggestedLabel,
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: const TextStyle(
                                            fontSize: 11,
                                            fontWeight: FontWeight.w600,
                                          ),
                                        ),
                                        Text(
                                          '${_kindLabel(c.kind)}'
                                          '${c.isGoldActive ? "·金" : ""}'
                                          '${c.hasRedDot ? "·红点" : ""}'
                                          '${c.hasDiamondIcon ? "·钻" : ""}'
                                          '${c.forbiddenZoneId != null ? "·禁区" : ""}',
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: TextStyle(
                                            fontSize: 10,
                                            color: c.forbiddenZoneId != null
                                                ? Colors.red.shade700
                                                : Colors.blueGrey,
                                          ),
                                        ),
                                      ],
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          );
                        },
                      ),
              ),
              const SizedBox(height: 6),
              // Active Crop Save & 1-Click Insert Inspector
              Container(
                padding: const EdgeInsets.all(8),
                decoration: BoxDecoration(
                  color: Theme.of(context).colorScheme.surfaceContainerLowest,
                  borderRadius: BorderRadius.circular(8),
                  border: Border.all(color: Theme.of(context).dividerColor),
                ),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Expanded(
                          flex: 3,
                          child: TextField(
                            controller: _cropNameCtrl,
                            decoration: const InputDecoration(
                              labelText: '元素名称（如：活动签到领取 / 标题判定）',
                              isDense: true,
                              border: OutlineInputBorder(),
                            ),
                          ),
                        ),
                        const SizedBox(width: 6),
                        Expanded(
                          flex: 2,
                          child: TextField(
                            controller: _cropIdCtrl,
                            decoration: const InputDecoration(
                              labelText: '自定义 ID (可留空自动生成)',
                              isDense: true,
                              border: OutlineInputBorder(),
                            ),
                          ),
                        ),
                        const SizedBox(width: 6),
                        DropdownButton<String>(
                          value: const {
                            'button',
                            'title_header',
                            'badge_indicator',
                            'price_guard',
                          }.contains(_cropKind)
                              ? _cropKind
                              : 'button',
                          isDense: true,
                          items: const [
                            DropdownMenuItem(
                                value: 'button',
                                child: Text('按钮',
                                    style: TextStyle(fontSize: 12))),
                            DropdownMenuItem(
                                value: 'title_header',
                                child: Text('标题文字',
                                    style: TextStyle(fontSize: 12))),
                            DropdownMenuItem(
                                value: 'badge_indicator',
                                child: Text('红点角标',
                                    style: TextStyle(fontSize: 12))),
                            DropdownMenuItem(
                                value: 'price_guard',
                                child: Text('价格护栏',
                                    style: TextStyle(fontSize: 12))),
                          ],
                          onChanged: (v) {
                            if (v != null) setState(() => _cropKind = v);
                          },
                        ),
                      ],
                    ),
                    const SizedBox(height: 6),
                    Wrap(
                      spacing: 6,
                      runSpacing: 6,
                      crossAxisAlignment: WrapCrossAlignment.center,
                      children: [
                        Text(
                          rect == null
                              ? '未选择裁剪框（点击候选框或在画面拖拽框选）'
                              : '坐标: (${rect.x.round()}, ${rect.y.round()}, ${rect.width.round()}×${rect.height.round()})${hitsForbidden ? " · 位于禁区(仅限If)" : ""}',
                          style: TextStyle(
                            fontSize: 11,
                            color: hitsForbidden
                                ? Colors.red.shade700
                                : Colors.blueGrey,
                          ),
                        ),
                        FilledButton.tonalIcon(
                          onPressed: rect == null ? null : _saveActiveCrop,
                          icon: const Icon(Icons.crop, size: 15),
                          label: const Text('裁剪入库'),
                        ),
                        FilledButton.tonalIcon(
                          onPressed: rect == null
                              ? null
                              : () async {
                                  final saved = await _saveActiveCrop();
                                  if (saved != null) {
                                    _insertIfStepForElement(saved);
                                  }
                                },
                          icon: const Icon(Icons.call_split, size: 15),
                          label: const Text('裁剪并 +If'),
                        ),
                        FilledButton.icon(
                          onPressed: (rect == null || hitsForbidden)
                              ? null
                              : () async {
                                  final saved = await _saveActiveCrop();
                                  if (saved != null) {
                                    _insertActionStepForElement(saved);
                                  }
                                },
                          icon: const Icon(Icons.touch_app, size: 15),
                          label: const Text('裁剪并 +Action'),
                        ),
                        FilledButton.tonalIcon(
                          onPressed: rect == null
                              ? null
                              : () async {
                                  final saved = await _saveActiveCrop();
                                  if (saved != null) {
                                    _insertAiDecisionStepForElement(saved);
                                  }
                                },
                          icon: const Icon(Icons.auto_awesome, size: 15),
                          label: const Text('裁剪并 +AI判断'),
                        ),
                      ],
                    ),
                  ],
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }

  static String _summarizeStep(Map<String, dynamic> st) {
    final kind = st['kind'];
    switch (kind) {
      case 'ui_action':
        return '动作=${st['action']} · 元素=${st['element_id'] ?? "-"} · dry_run=${st['dry_run'] ?? true}';
      case 'if_condition':
        final conds = (st['conditions'] as List<dynamic>? ?? const []).length;
        final thenN = (st['then_steps'] as List<dynamic>? ?? const []).length;
        final elseN = (st['else_steps'] as List<dynamic>? ?? const []).length;
        return '条件数=$conds (${st['match_mode'] ?? 'all'}) · Then=$thenN 步 · Else=$elseN 步';
      case 'priority_loop':
        final rules = (st['rules'] as List<dynamic>? ?? const []).length;
        return '优先级规则=$rules 条 · 上限=${st['max_rounds'] ?? 6} 轮 · AI解困=${st['ai_fallback_when_stuck'] ?? true}';
      case 'ai_decision':
        final mode = st['mode'] ?? 'branch';
        final yesN = (st['yes_steps'] as List<dynamic>? ?? const []).length;
        final noN = (st['no_steps'] as List<dynamic>? ?? const []).length;
        return 'AI动态节点($mode) · 降级=${st['on_unavailable'] ?? 'abort'} · YES=$yesN 步 / NO=$noN 步';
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

class _CaptureWorkbenchPainter extends CustomPainter {
  final List<ExtractedElementCandidateModel> candidates;
  final String? selectedCandidateId;
  final ScriptRectModel? activeCropRect;
  final List<ScriptForbiddenZoneModel> forbiddenZones;

  _CaptureWorkbenchPainter({
    required this.candidates,
    required this.selectedCandidateId,
    required this.activeCropRect,
    required this.forbiddenZones,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final sx = size.width / 1920.0;
    final sy = size.height / 1080.0;

    // 1. Forbidden zones (faint crimson tint)
    for (final z in forbiddenZones) {
      final rect = Rect.fromLTWH(
        z.rect.x * sx,
        z.rect.y * sy,
        z.rect.width * sx,
        z.rect.height * sy,
      );
      canvas.drawRect(rect, Paint()..color = Colors.red.withAlpha(0x38));
      canvas.drawRect(
        rect,
        Paint()
          ..color = Colors.redAccent
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.2,
      );
    }

    // 2. Auto-detected candidate boxes
    for (final c in candidates) {
      final rect = Rect.fromLTWH(
        c.rect.x * sx,
        c.rect.y * sy,
        c.rect.width * sx,
        c.rect.height * sy,
      );
      final isSel = c.candidateId == selectedCandidateId;
      final baseColor = c.forbiddenZoneId != null
          ? Colors.redAccent
          : _ScriptEditorPageState._kindColor(c.kind);
      if (isSel) {
        canvas.drawRect(rect, Paint()..color = baseColor.withAlpha(0x32));
      }
      canvas.drawRect(
        rect,
        Paint()
          ..color = baseColor
          ..style = PaintingStyle.stroke
          ..strokeWidth = isSel ? 2.6 : 1.4,
      );
    }

    // 3. Active manual or selected crop rectangle
    final active = activeCropRect;
    if (active != null && selectedCandidateId == null) {
      final rect = Rect.fromLTWH(
        active.x * sx,
        active.y * sy,
        active.width * sx,
        active.height * sy,
      );
      canvas.drawRect(
        rect,
        Paint()..color = Colors.yellowAccent.withAlpha(0x2A),
      );
      canvas.drawRect(
        rect,
        Paint()
          ..color = Colors.yellowAccent
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2.4,
      );
    }
  }

  @override
  bool shouldRepaint(covariant _CaptureWorkbenchPainter oldDelegate) =>
      oldDelegate.candidates != candidates ||
      oldDelegate.selectedCandidateId != selectedCandidateId ||
      oldDelegate.activeCropRect != activeCropRect ||
      oldDelegate.forbiddenZones != forbiddenZones;
}
