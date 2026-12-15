import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../models/ephemeris_models.dart';
import '../services/daemon_service.dart';

/// Optional Multimodal LLM / VLM AI Assistant page (strictly advisory & read-only).
class AiAssistantPage extends StatefulWidget {
  final DaemonService daemon;
  const AiAssistantPage({super.key, required this.daemon});

  @override
  State<AiAssistantPage> createState() => _AiAssistantPageState();
}

class _AiAssistantPageState extends State<AiAssistantPage> {
  final _providerCtrl = TextEditingController();
  final _baseUrlCtrl = TextEditingController();
  final _modelCtrl = TextEditingController();
  final _apiKeyCtrl = TextEditingController();
  final _extraPromptCtrl = TextEditingController();
  final _screenPromptCtrl = TextEditingController(
    text: '请识别当前 FGO 画面所处界面，并标注所有关键操作按钮（如灵基一览、灵基保管室、页签、筛选、滚动条、确认按钮）的 1920x1080 坐标。',
  );
  final _boxQuestionCtrl = TextEditingController(
    text: '请根据我当前的仓库扫描数据，给出保守安全的清理建议：哪些重复低星礼装适合搓丸子，哪些重复从者可合宝具或保留，高星/活动卡请保持保护。',
  );

  bool _enabled = true;
  bool _enableErrorRecovery = true;
  int _maxRecoveryAttempts = 3;
  bool _obscureApiKey = true;
  bool _hydratedFromDaemon = false;
  bool _showRawJson = false;

  String _cleanAnswerText(String raw) {
    if (_showRawJson) return raw;
    final fenceIdx = raw.indexOf('```json');
    if (fenceIdx >= 0) {
      final before = raw.substring(0, fenceIdx).trim();
      if (before.isNotEmpty) return before;
    }
    return raw;
  }

  static const _presets = <Map<String, String>>[
    {
      'label': '阿里百炼 Qwen-VL',
      'provider': '阿里百炼 DashScope (Qwen-VL)',
      'baseUrl': 'https://dashscope.aliyuncs.com/compatible-mode/v1',
      'model': 'qwen-vl-max',
    },
    {
      'label': 'Gemini (OpenAI 兼容)',
      'provider': 'Google Gemini (OpenAI 兼容)',
      'baseUrl': 'https://generativelanguage.googleapis.com/v1beta/openai',
      'model': 'gemini-2.5-flash',
    },
    {
      'label': 'OpenAI GPT-4o',
      'provider': 'OpenAI',
      'baseUrl': 'https://api.openai.com/v1',
      'model': 'gpt-4o-mini',
    },
    {
      'label': 'SiliconFlow 硅基流动',
      'provider': 'SiliconFlow',
      'baseUrl': 'https://api.siliconflow.cn/v1',
      'model': 'Qwen/Qwen2.5-VL-72B-Instruct',
    },
    {
      'label': '本地 Ollama (离线)',
      'provider': '本地 Ollama',
      'baseUrl': 'http://127.0.0.1:11434/v1',
      'model': 'qwen2.5vl:7b',
    },
  ];

  @override
  void initState() {
    super.initState();
    _syncFieldsFromConfig(widget.daemon.aiConfig);
    if (widget.daemon.connected && widget.daemon.aiConfig == null) {
      widget.daemon.refreshAiConfig();
    }
  }

  @override
  void dispose() {
    _providerCtrl.dispose();
    _baseUrlCtrl.dispose();
    _modelCtrl.dispose();
    _apiKeyCtrl.dispose();
    _extraPromptCtrl.dispose();
    _screenPromptCtrl.dispose();
    _boxQuestionCtrl.dispose();
    super.dispose();
  }

  void _syncFieldsFromConfig(AiConfigModel? cfg) {
    if (cfg == null) return;
    _enabled = cfg.enabled;
    _enableErrorRecovery = cfg.enableErrorRecovery;
    _maxRecoveryAttempts = cfg.maxRecoveryAttempts.clamp(1, 5);
    _providerCtrl.text = cfg.providerName;
    _baseUrlCtrl.text = cfg.baseUrl;
    _modelCtrl.text = cfg.model;
    _apiKeyCtrl.text = cfg.apiKey;
    _extraPromptCtrl.text = cfg.systemPromptExtra;
    _hydratedFromDaemon = true;
  }

  void _applyPreset(Map<String, String> preset) {
    setState(() {
      _enabled = true;
      _providerCtrl.text = preset['provider']!;
      _baseUrlCtrl.text = preset['baseUrl']!;
      _modelCtrl.text = preset['model']!;
    });
  }

  Future<void> _saveConfig() async {
    final existingHasKey = widget.daemon.aiConfig?.hasApiKey ?? false;
    final keyText = _apiKeyCtrl.text.trim();
    final ok = await widget.daemon.saveAiConfig(
      AiConfigModel(
        enabled: _enabled,
        providerName: _providerCtrl.text.trim(),
        baseUrl: _baseUrlCtrl.text.trim(),
        model: _modelCtrl.text.trim(),
        apiKey: keyText,
        hasApiKey: keyText.isNotEmpty || (existingHasKey && keyText.contains('****')),
        systemPromptExtra: _extraPromptCtrl.text.trim(),
        enableErrorRecovery: _enableErrorRecovery,
        maxRecoveryAttempts: _maxRecoveryAttempts,
      ),
    );
    if (ok && mounted) {
      _syncFieldsFromConfig(widget.daemon.aiConfig);
      final savedPath = widget.daemon.aiConfig?.configPath ?? '~/.ephemeris/ai_config.json';
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('AI 配置已持久保存至 $savedPath（更新版本不丢失）')),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final daemon = widget.daemon;
    if (!_hydratedFromDaemon && daemon.aiConfig != null) {
      _syncFieldsFromConfig(daemon.aiConfig);
    }

    final selectedUri = daemon.selectedDeviceUri;
    final screenRes = daemon.lastAiScreenResult;
    final boxRes = daemon.lastAiBoxResult;

    return Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Text('AI 多模态辅助（可选）', style: Theme.of(context).textTheme.headlineSmall),
              const SizedBox(width: 12),
              Chip(
                avatar: const Icon(Icons.shield_outlined, size: 16),
                label: const Text('安全护栏纠偏 · 绝不越界执行销毁/解锁', style: TextStyle(fontSize: 12)),
              ),
              const Spacer(),
              if (daemon.aiBusy)
                const Row(
                  children: [
                    SizedBox(
                      width: 16,
                      height: 16,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    ),
                    SizedBox(width: 8),
                    Text('AI 分析中...', style: TextStyle(fontSize: 12)),
                  ],
                ),
            ],
          ),
          const SizedBox(height: 10),
          Expanded(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                // Left column: Provider & API configuration
                SizedBox(
                  width: 380,
                  child: Card(
                    child: SingleChildScrollView(
                      padding: const EdgeInsets.all(14),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Row(
                            children: [
                              const Icon(Icons.settings_suggest_outlined, size: 18),
                              const SizedBox(width: 6),
                              const Text(
                                'OpenAI 兼容接口配置',
                                style: TextStyle(fontWeight: FontWeight.w600),
                              ),
                              const Spacer(),
                              Switch(
                                value: _enabled,
                                onChanged: (v) => setState(() => _enabled = v),
                              ),
                            ],
                          ),
                          const SizedBox(height: 6),
                          Text(
                            '持久化路径：${daemon.aiConfig?.configPath ?? "~/.ephemeris/ai_config.json"}（存于用户主目录，更新版本配置与账本不丢失）。',
                            style: const TextStyle(fontSize: 11, color: Colors.blueGrey),
                          ),
                          const SizedBox(height: 10),
                          Wrap(
                            spacing: 6,
                            runSpacing: 6,
                            children: [
                              for (final preset in _presets)
                                ActionChip(
                                  label: Text(
                                    preset['label']!,
                                    style: const TextStyle(fontSize: 11),
                                  ),
                                  visualDensity: VisualDensity.compact,
                                  onPressed: () => _applyPreset(preset),
                                ),
                            ],
                          ),
                          const SizedBox(height: 12),
                          TextField(
                            controller: _providerCtrl,
                            decoration: const InputDecoration(
                              labelText: '服务商名称',
                              isDense: true,
                              border: OutlineInputBorder(),
                            ),
                          ),
                          const SizedBox(height: 10),
                          TextField(
                            controller: _baseUrlCtrl,
                            decoration: const InputDecoration(
                              labelText: 'API Base URL',
                              hintText: 'https://.../v1',
                              isDense: true,
                              border: OutlineInputBorder(),
                            ),
                          ),
                          const SizedBox(height: 10),
                          TextField(
                            controller: _modelCtrl,
                            decoration: const InputDecoration(
                              labelText: '多模态模型名 (Model)',
                              hintText: 'qwen-vl-max / gemini-2.5-flash / gpt-4o-mini',
                              isDense: true,
                              border: OutlineInputBorder(),
                            ),
                          ),
                          const SizedBox(height: 10),
                          TextField(
                            controller: _apiKeyCtrl,
                            obscureText: _obscureApiKey,
                            decoration: InputDecoration(
                              labelText: 'API Key（本地 Ollama 可留空）',
                              isDense: true,
                              border: const OutlineInputBorder(),
                              suffixIcon: IconButton(
                                icon: Icon(
                                  _obscureApiKey ? Icons.visibility : Icons.visibility_off,
                                  size: 18,
                                ),
                                onPressed: () => setState(() => _obscureApiKey = !_obscureApiKey),
                              ),
                            ),
                          ),
                          const SizedBox(height: 10),
                          TextField(
                            controller: _extraPromptCtrl,
                            maxLines: 2,
                            decoration: const InputDecoration(
                              labelText: '附加系统提示词（可选）',
                              hintText: '例如：优先关注活动加成礼装与国服翻译名',
                              isDense: true,
                              border: OutlineInputBorder(),
                            ),
                          ),
                          const SizedBox(height: 10),
                          SwitchListTile(
                            contentPadding: EdgeInsets.zero,
                            dense: true,
                            title: const Text(
                              '启用 AI 错误动作纠偏顾问',
                              style: TextStyle(fontSize: 13, fontWeight: FontWeight.w500),
                            ),
                            subtitle: const Text(
                              '仅当导航/筛选失败卡住时介入；硬编码安全护栏禁止锁区/变还/保管室提交/越界坐标',
                              style: TextStyle(fontSize: 11),
                            ),
                            value: _enableErrorRecovery,
                            onChanged: (v) => setState(() => _enableErrorRecovery = v),
                          ),
                          if (_enableErrorRecovery)
                            Row(
                              children: [
                                const Text('单次任务最大纠偏次数：', style: TextStyle(fontSize: 12)),
                                const SizedBox(width: 8),
                                DropdownButton<int>(
                                  value: _maxRecoveryAttempts,
                                  isDense: true,
                                  items: const [
                                    DropdownMenuItem(value: 1, child: Text('1 次')),
                                    DropdownMenuItem(value: 2, child: Text('2 次')),
                                    DropdownMenuItem(value: 3, child: Text('3 次 (推荐)')),
                                    DropdownMenuItem(value: 4, child: Text('4 次')),
                                    DropdownMenuItem(value: 5, child: Text('5 次')),
                                  ],
                                  onChanged: (v) {
                                    if (v != null) setState(() => _maxRecoveryAttempts = v);
                                  },
                                ),
                              ],
                            ),
                          const SizedBox(height: 12),
                          SizedBox(
                            width: double.infinity,
                            child: FilledButton.icon(
                              onPressed: daemon.connected && !daemon.aiBusy ? _saveConfig : null,
                              icon: const Icon(Icons.save_outlined),
                              label: const Text('保存 AI 配置'),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 12),

                // Right column: Live Vision Diagnosis & Local Box Advisor
                Expanded(
                  child: Column(
                    children: [
                      // 1. Live Screen VLM Analysis
                      Expanded(
                        flex: 55,
                        child: Card(
                          child: Padding(
                            padding: const EdgeInsets.all(14),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Wrap(
                                  crossAxisAlignment: WrapCrossAlignment.center,
                                  spacing: 8,
                                  runSpacing: 6,
                                  children: [
                                    Row(
                                      mainAxisSize: MainAxisSize.min,
                                      children: [
                                        const Icon(Icons.visibility_outlined, size: 18),
                                        const SizedBox(width: 6),
                                        Text(
                                          '实机画面 AI 识屏与坐标标定 (${selectedUri ?? "未选择设备"})',
                                          style: const TextStyle(fontWeight: FontWeight.w600),
                                        ),
                                      ],
                                    ),
                                    ActionChip(
                                      label: const Text('标定界面坐标', style: TextStyle(fontSize: 11)),
                                      visualDensity: VisualDensity.compact,
                                      onPressed: () => setState(() {
                                        _screenPromptCtrl.text =
                                            '请识别当前 FGO 画面所处界面，并标注所有关键操作按钮（如灵基一览、灵基保管室、页签、筛选、滚动条、确认按钮）的 1920x1080 坐标。';
                                      }),
                                    ),
                                    ActionChip(
                                      label: const Text('鉴定未知卡', style: TextStyle(fontSize: 11)),
                                      visualDensity: VisualDensity.compact,
                                      onPressed: () => setState(() {
                                        _screenPromptCtrl.text =
                                            '请逐行逐列识别当前网格中的从者/概念礼装中文名、星级和锁定状态，特别指出可能因特效遮挡导致 Fail-Closed 未知的卡片。';
                                      }),
                                    ),
                                    ActionChip(
                                      label: const Text('诊断筛选弹窗', style: TextStyle(fontSize: 11)),
                                      visualDensity: VisualDensity.compact,
                                      onPressed: () => setState(() {
                                        _screenPromptCtrl.text =
                                            '请判断当前筛选弹窗有哪些选项处于选中（白色）状态，并给出「仅勾选从者并点击决定」需要点击的 1920x1080 坐标。';
                                      }),
                                    ),
                                  ],
                                ),
                                const SizedBox(height: 8),
                                Row(
                                  children: [
                                    Expanded(
                                      child: TextField(
                                        controller: _screenPromptCtrl,
                                        minLines: 1,
                                        maxLines: 2,
                                        decoration: const InputDecoration(
                                          hintText: '输入你希望多模态大模型分析的问题...',
                                          isDense: true,
                                          border: OutlineInputBorder(),
                                        ),
                                      ),
                                    ),
                                    const SizedBox(width: 8),
                                    FilledButton.icon(
                                      onPressed: (daemon.connected &&
                                              selectedUri != null &&
                                              !daemon.aiBusy)
                                          ? () => daemon.analyzeLiveScreenWithAi(
                                                selectedUri,
                                                _screenPromptCtrl.text,
                                              )
                                          : null,
                                      icon: const Icon(Icons.auto_awesome),
                                      label: const Text('截屏并 AI 分析'),
                                    ),
                                  ],
                                ),
                                const SizedBox(height: 8),
                                Expanded(
                                  child: screenRes == null
                                      ? const Center(
                                          child: Text(
                                            '点击「截屏并 AI 分析」会将当前模拟器实时画面压缩为 960×540 JPEG 发送至你配置的大模型，返回中文诊断及 1920×1080 坐标建议。',
                                            style: TextStyle(color: Colors.blueGrey),
                                          ),
                                        )
                                      : SingleChildScrollView(
                                          child: Column(
                                            crossAxisAlignment: CrossAxisAlignment.start,
                                            children: [
                                              Wrap(
                                                spacing: 8,
                                                runSpacing: 6,
                                                children: [
                                                  Chip(
                                                    label: Text(
                                                      '界面: ${screenRes.detectedScreen}',
                                                      style: const TextStyle(fontSize: 11),
                                                    ),
                                                    visualDensity: VisualDensity.compact,
                                                  ),
                                                  Chip(
                                                    label: Text(
                                                      '${screenRes.model} · ${screenRes.elapsedMs}ms',
                                                      style: const TextStyle(fontSize: 11),
                                                    ),
                                                    visualDensity: VisualDensity.compact,
                                                  ),
                                                  FilterChip(
                                                    label: const Text(
                                                      '显示原始 JSON',
                                                      style: TextStyle(fontSize: 11),
                                                    ),
                                                    selected: _showRawJson,
                                                    visualDensity: VisualDensity.compact,
                                                    onSelected: (v) =>
                                                        setState(() => _showRawJson = v),
                                                  ),
                                                  for (final pt in screenRes.suggestedPoints)
                                                    ActionChip(
                                                      avatar: const Icon(Icons.my_location, size: 14),
                                                      label: Text(
                                                        '${pt.label} (${pt.x.round()}, ${pt.y.round()})',
                                                        style: const TextStyle(fontSize: 11),
                                                      ),
                                                      tooltip: pt.note.isEmpty
                                                          ? '点击复制坐标'
                                                          : '${pt.note}（点击复制）',
                                                      visualDensity: VisualDensity.compact,
                                                      onPressed: () {
                                                        final txt =
                                                            '${pt.label}: (${pt.x.round()}, ${pt.y.round()})';
                                                        Clipboard.setData(ClipboardData(text: txt));
                                                        ScaffoldMessenger.of(context).showSnackBar(
                                                          SnackBar(content: Text('已复制坐标：$txt')),
                                                        );
                                                      },
                                                    ),
                                                ],
                                              ),
                                              const SizedBox(height: 8),
                                              SelectableText(
                                                _cleanAnswerText(screenRes.answer),
                                                style: const TextStyle(fontSize: 13, height: 1.45),
                                              ),
                                            ],
                                          ),
                                        ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(height: 10),

                      // 2. Local SQLite Box Advisor
                      Expanded(
                        flex: 45,
                        child: Card(
                          child: Padding(
                            padding: const EdgeInsets.all(14),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Row(
                                  children: [
                                    const Icon(Icons.inventory_2_outlined, size: 18),
                                    const SizedBox(width: 6),
                                    Text(
                                      '本地仓库 AI 策略顾问（所持 ${daemon.totalInventoryScanned} · 保管室 ${daemon.totalSecondArchiveScanned}）',
                                      style: const TextStyle(fontWeight: FontWeight.w600),
                                    ),
                                  ],
                                ),
                                const SizedBox(height: 8),
                                Row(
                                  children: [
                                    Expanded(
                                      child: TextField(
                                        controller: _boxQuestionCtrl,
                                        minLines: 1,
                                        maxLines: 2,
                                        decoration: const InputDecoration(
                                          hintText: '询问仓库整理、搓丸子、保管室收纳等建议...',
                                          isDense: true,
                                          border: OutlineInputBorder(),
                                        ),
                                      ),
                                    ),
                                    const SizedBox(width: 8),
                                    FilledButton.tonalIcon(
                                      onPressed: (daemon.connected && !daemon.aiBusy)
                                          ? () => daemon.adviseBoxWithAi(_boxQuestionCtrl.text)
                                          : null,
                                      icon: const Icon(Icons.psychology_outlined),
                                      label: const Text('生成仓库建议'),
                                    ),
                                  ],
                                ),
                                const SizedBox(height: 8),
                                Expanded(
                                  child: boxRes == null
                                      ? const Center(
                                          child: Text(
                                            '基于本地 SQLite 已盘点的真实资产摘要生成只读整理建议（仅发送卡名与数量统计，不涉及任何账号凭证）。',
                                            style: TextStyle(color: Colors.blueGrey),
                                          ),
                                        )
                                      : SingleChildScrollView(
                                          child: Column(
                                            crossAxisAlignment: CrossAxisAlignment.start,
                                            children: [
                                              Text(
                                                '${boxRes.model} · 统计所持 ${boxRes.inventoryCount} 条 / 保管室 ${boxRes.secondArchiveCount} 条 · ${boxRes.elapsedMs}ms',
                                                style: const TextStyle(
                                                  fontSize: 11,
                                                  color: Colors.blueGrey,
                                                ),
                                              ),
                                              const SizedBox(height: 6),
                                              SelectableText(
                                                boxRes.answer,
                                                style: const TextStyle(fontSize: 13, height: 1.45),
                                              ),
                                            ],
                                          ),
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
}
